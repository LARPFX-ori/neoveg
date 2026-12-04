//! Áudio decodificado guardado num arquivo temporário em vez da memória
//! (§3.6: "mídia é lida em streaming, nunca carregada inteira").
//!
//! O decodificador escreve o estéreo f32 no arquivo enquanto decodifica
//! (`StereoSink`); depois o áudio é lido em pedaços de `CHUNK_FRAMES` quadros,
//! com um cache pequeno por arquivo e leitura antecipada numa thread à parte,
//! para a mixagem (que roda no callback de áudio) raramente esperar o disco.
//!
//! No disco, cada amostra ocupa 16 bits com 6 dB de folga acima de 0 dBFS
//! (`DISK_SCALE`): metade do espaço do f32, com ruído de quantização perto de
//! −90 dBFS, abaixo do que AAC e MP3 entregam. A mixagem continua em f32.
//!
//! O arquivo some sozinho quando o processo fecha, mesmo num travamento: no
//! Windows é aberto com `FILE_FLAG_DELETE_ON_CLOSE`; no Unix é apagado logo
//! depois de criado e vive só enquanto está aberto.

use super::audio::{reserve_samples, PEAK_BLOCK};
use std::cell::Cell;
use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

/// Quadros estéreo por pedaço lido do disco (256 KiB em 16 bits).
pub(crate) const CHUNK_FRAMES: usize = 1 << 16;
/// Pedaços guardados por arquivo (~12 MiB em f32 na memória).
const CACHE_CHUNKS: usize = 24;
/// Pedaços pedidos à frente da leitura atual.
const PREFETCH_AHEAD: usize = 2;
/// Amostras (L e R) acumuladas antes de cada escrita no disco (4 MiB).
const WRITE_SAMPLES: usize = 1 << 20;
/// Acima disto (~5,8 min estéreo a 48 kHz, 128 MiB) o áudio vai para o disco.
pub(crate) const SPILL_SAMPLES: usize = 32 << 20;
/// Amostra no disco = `round(v * DISK_SCALE)` em i16: cobre ±2,0 (+6 dBFS).
const DISK_SCALE: f32 = 16384.0;
/// Bytes por quadro estéreo no disco.
const DISK_FRAME_BYTES: usize = 4;
/// No disco, o áudio pode durar o mesmo que a timeline (48 h, `MAX_SECONDS`);
/// na memória o limite é o `cap` do sink (2 h).
const DISK_MAX_SECONDS: usize = crate::model::MAX_SECONDS as usize;

fn to_disk(v: f32) -> [u8; 2] {
    let q = (v * DISK_SCALE)
        .round()
        .clamp(i16::MIN as f32, i16::MAX as f32);
    // NaN vira 0 (`as` satura e leva NaN a 0)
    (q as i16).to_le_bytes()
}

fn from_disk(b: [u8; 2]) -> f32 {
    f32::from(i16::from_le_bytes(b)) / DISK_SCALE
}

/// Picos (mistura e L/R) por bloco, como em `AudioData`.
pub(crate) type Peaks = (Vec<(f32, f32)>, Vec<[(f32, f32); 2]>);
/// Pedido de leitura antecipada: arquivo e pedaço.
type Prefetch = (Weak<DiskPcm>, usize);

thread_local! {
    /// Esta thread toca áudio em tempo real e nunca espera o disco.
    static REALTIME: Cell<bool> = const { Cell::new(false) };
}

/// Marca a thread atual como a do callback de áudio: um pedaço fora do cache
/// vira silêncio e é pedido em segundo plano, em vez de esperar o disco.
/// Renderização e análise rodam em outras threads e sempre leem tudo.
pub(crate) fn mark_realtime_thread() {
    REALTIME.with(|r| r.set(true));
}

/// Como as amostras estão no arquivo.
enum Layout {
    /// Arquivo temporário nosso: estéreo i16 com folga (`to_disk`).
    Spill16,
    /// PCM do próprio WAVE/AIFF, lido direto do original (sem cópia).
    Source(super::wav::Located),
}

/// Áudio estéreo num arquivo (temporário ou o original), lido sob demanda.
pub(crate) struct DiskPcm {
    file: File,
    layout: Layout,
    /// Bytes por quadro no arquivo.
    frame_bytes: usize,
    frames: usize,
    cache: Mutex<VecDeque<(usize, Arc<[f32]>)>>,
    /// Último pedaço lido: a leitura antecipada só é pedida ao mudar de pedaço.
    last: AtomicUsize,
    /// Tamanho e data do arquivo original ao abrir (`Layout::Source`): se ele
    /// mudar com o projeto aberto, o áudio vira silêncio em vez de ruído.
    stamp: Option<FileStampNow>,
    /// O aviso de arquivo alterado já foi registrado.
    changed: AtomicBool,
    me: Weak<DiskPcm>,
}

type FileStampNow = (u64, Option<std::time::SystemTime>);

fn stamp_of(file: &File) -> Option<FileStampNow> {
    let m = file.metadata().ok()?;
    Some((m.len(), m.modified().ok()))
}

impl DiskPcm {
    pub(crate) fn frames(&self) -> usize {
        self.frames
    }

    /// Pedaço `k` (do cache ou do disco); `None` se o disco falhar.
    fn chunk(&self, k: usize) -> Option<Arc<[f32]>> {
        let changed = self.last.swap(k, Ordering::Relaxed) != k;
        let c = match self.cached(k) {
            Some(c) => c,
            None if REALTIME.with(Cell::get) => {
                if changed {
                    self.request(k);
                    self.prefetch(k);
                }
                return None;
            }
            None => self.load(k)?,
        };
        if changed {
            self.prefetch(k);
        }
        Some(c)
    }

    /// Lê agora os pedaços em volta do quadro `f`, fora do callback de áudio
    /// (antes de começar a tocar), para o primeiro bloco não sair em silêncio.
    pub(crate) fn warm(&self, f: usize) {
        let k = f / CHUNK_FRAMES;
        for c in [k, k + 1] {
            if c * CHUNK_FRAMES < self.frames && self.cached(c).is_none() {
                self.load(c);
            }
        }
    }

    /// Pede o pedaço `k` à thread de leitura antecipada, sem esperar.
    fn request(&self, k: usize) {
        if let Some(tx) = prefetcher() {
            // fila cheia: o pedaço é pedido de novo quando a leitura voltar a ele
            let _ = tx.try_send((self.me.clone(), k));
        }
    }

    fn cached(&self, k: usize) -> Option<Arc<[f32]>> {
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        let i = cache.iter().position(|(idx, _)| *idx == k)?;
        let hit = cache.remove(i)?;
        let data = hit.1.clone();
        cache.push_front(hit);
        Some(data)
    }

    /// Pedaço `k` lido e convertido para estéreo f32, sem passar pelo cache.
    fn read_chunk(&self, k: usize) -> Option<Arc<[f32]>> {
        if self.stamp.is_some() && stamp_of(&self.file) != self.stamp {
            if !self.changed.swap(true, Ordering::Relaxed) {
                crate::util::log_warn(
                    "um arquivo de áudio foi alterado com o projeto aberto; reabra o projeto para ouvir a versão nova",
                );
            }
            return None;
        }
        let start = k.checked_mul(CHUNK_FRAMES)?;
        let n = self.frames.checked_sub(start)?.min(CHUNK_FRAMES);
        if n == 0 {
            return None;
        }
        let mut bytes = vec![0u8; n * self.frame_bytes];
        let base = match self.layout {
            Layout::Spill16 => 0,
            Layout::Source(l) => l.offset,
        };
        let off = (start as u64)
            .checked_mul(self.frame_bytes as u64)?
            .checked_add(base)?;
        read_at(&self.file, &mut bytes, off).ok()?;
        match self.layout {
            Layout::Spill16 => Some(
                bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|b| from_disk(*b))
                    .collect(),
            ),
            Layout::Source(l) => {
                let pcm =
                    super::wav::build(l.fmt, l.channels, l.sample_rate, &bytes, usize::MAX).ok()?;
                let ch = usize::from(l.channels.max(1));
                Some(
                    pcm.samples
                        .chunks_exact(ch)
                        .flat_map(|f| {
                            let l = f.first().copied().unwrap_or(0.0);
                            [l, f.get(1).copied().unwrap_or(l)]
                        })
                        .collect(),
                )
            }
        }
    }

    /// Lê o pedaço `k` do disco (sem segurar o cache) e o guarda.
    fn load(&self, k: usize) -> Option<Arc<[f32]>> {
        let data = self.read_chunk(k)?;
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        if !cache.iter().any(|(idx, _)| *idx == k) {
            cache.push_front((k, data.clone()));
            cache.truncate(CACHE_CHUNKS);
        }
        Some(data)
    }

    /// Pede os pedaços vizinhos (os próximos e o anterior, para tocar de
    /// trás para a frente) à thread de leitura antecipada, sem esperar.
    fn prefetch(&self, k: usize) {
        let Some(tx) = prefetcher() else {
            return;
        };
        let last = self.frames.saturating_sub(1) / CHUNK_FRAMES;
        let around = (k + 1..=k + PREFETCH_AHEAD).chain(k.checked_sub(1));
        for next in around.filter(|n| *n <= last) {
            let present = self
                .cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .any(|(idx, _)| *idx == next);
            if !present {
                // fila cheia: a leitura acontece quando o pedaço for usado
                let _ = tx.try_send((self.me.clone(), next));
            }
        }
    }

    pub(crate) fn frame(&self, f: usize) -> (f32, f32) {
        if f >= self.frames {
            return (0.0, 0.0);
        }
        let Some(c) = self.chunk(f / CHUNK_FRAMES) else {
            return (0.0, 0.0);
        };
        let i = (f % CHUNK_FRAMES) * 2;
        match c.get(i..i + 2) {
            Some(&[l, r]) => (l, r),
            _ => (0.0, 0.0),
        }
    }

    /// Mesmo contrato de `AudioData::read_frames`; o que o disco não der
    /// fica em zero.
    pub(crate) fn read_frames(&self, start: usize, out: &mut [f32]) -> usize {
        out.fill(0.0);
        let want = (out.len() / 2).min(self.frames.saturating_sub(start));
        let mut done = 0;
        while done < want {
            let f = start + done;
            let (k, off) = (f / CHUNK_FRAMES, f % CHUNK_FRAMES);
            let n = (CHUNK_FRAMES - off).min(want - done);
            if let Some(c) = self.chunk(k) {
                if let (Some(dst), Some(src)) = (
                    out.get_mut(done * 2..(done + n) * 2),
                    c.get(off * 2..(off + n) * 2),
                ) {
                    dst.copy_from_slice(src);
                }
            }
            done += n;
        }
        want
    }
}

/// Uma thread só para todos os arquivos; sem ela, tudo segue lendo na hora.
fn prefetcher() -> Option<&'static SyncSender<Prefetch>> {
    static TX: OnceLock<Option<SyncSender<Prefetch>>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = sync_channel::<Prefetch>(64);
        std::thread::Builder::new()
            .name("neoveg-audio-prefetch".into())
            .spawn(move || {
                for (w, k) in rx {
                    let _ = crate::util::catch_isolated(|| {
                        if let Some(d) = w.upgrade() {
                            if d.cached(k).is_none() {
                                d.load(k);
                            }
                        }
                    });
                }
            })
            .ok()
            .map(|_| tx)
    })
    .as_ref()
}

#[cfg(unix)]
fn read_at(file: &File, buf: &mut [u8], off: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, buf, off)
}

#[cfg(windows)]
fn read_at(file: &File, mut buf: &mut [u8], mut off: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        match file.seek_read(buf, off) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => {
                buf = std::mem::take(&mut buf).get_mut(n..).unwrap_or_default();
                off += n as u64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Arquivo temporário que o sistema apaga ao fechar (ver o topo do módulo).
fn create_spill_file() -> io::Result<File> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join("neoveg-audio");
    std::fs::create_dir_all(&dir)?;
    let path: PathBuf = dir.join(format!(
        "{}-{}.pcm",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let mut opts = OpenOptions::new();
    opts.read(true).write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_DELETE_ON_CLOSE; compartilhar leitura/escrita/remoção
        opts.custom_flags(0x0400_0000).share_mode(0x7);
    }
    let file = opts.open(&path)?;
    #[cfg(unix)]
    std::fs::remove_file(&path)?;
    Ok(file)
}

/// Picos por bloco de `PEAK_BLOCK` quadros, calculados enquanto o áudio chega
/// (mesmo resultado de `AudioData::compute_peaks`).
#[derive(Default)]
struct PeakAcc {
    peaks: Vec<(f32, f32)>,
    peaks_lr: Vec<[(f32, f32); 2]>,
    n: usize,
    mix: (f32, f32),
    lr: [(f32, f32); 2],
}

impl PeakAcc {
    fn push(&mut self, l: f32, r: f32) {
        let v = (l + r) * 0.5;
        self.mix = (self.mix.0.min(v), self.mix.1.max(v));
        self.lr[0] = (self.lr[0].0.min(l), self.lr[0].1.max(l));
        self.lr[1] = (self.lr[1].0.min(r), self.lr[1].1.max(r));
        self.n += 1;
        if self.n == PEAK_BLOCK {
            self.close();
        }
    }

    fn close(&mut self) {
        if self.n > 0 {
            self.peaks.push(self.mix);
            self.peaks_lr.push(self.lr);
        }
        self.n = 0;
        self.mix = (0.0, 0.0);
        self.lr = [(0.0, 0.0); 2];
    }

    fn finish(mut self) -> Peaks {
        self.close();
        (self.peaks, self.peaks_lr)
    }
}

/// Áudio já no disco.
struct Spill {
    file: File,
    /// Bytes reaproveitados a cada escrita (até `WRITE_SAMPLES` amostras).
    bytes: Vec<u8>,
    /// Amostras esperando a próxima escrita.
    pending: Vec<f32>,
    /// Quadros que chegaram ao arquivo com sucesso.
    on_disk: usize,
    peaks: PeakAcc,
}

impl Spill {
    /// Grava amostras estéreo no fim do arquivo, em partes de até
    /// `WRITE_SAMPLES`; `false` se o disco falhar.
    fn write(&mut self, samples: &[f32]) -> bool {
        for part in samples.chunks(WRITE_SAMPLES) {
            self.bytes.clear();
            self.bytes.extend(part.iter().flat_map(|v| to_disk(*v)));
            if self.file.write_all(&self.bytes).is_err() {
                return false;
            }
            self.on_disk += part.len() / 2;
        }
        true
    }

    fn write_pending(&mut self) -> bool {
        let pending = std::mem::take(&mut self.pending);
        let ok = self.write(&pending);
        self.pending = pending;
        self.pending.clear();
        ok
    }
}

/// Recebe o áudio decodificado (intercalado, `channels` canais) e o guarda em
/// estéreo: na memória enquanto é curto, no disco quando passa de `spill_at`
/// amostras. Sem memória, sem disco ou no limite `cap` (amostras estéreo),
/// para de aceitar e o áudio sai cortado, sem abortar (§0).
pub(crate) struct StereoSink {
    sample_rate: u32,
    channels: usize,
    cap: usize,
    spill_at: usize,
    mem: Vec<f32>,
    spill: Option<Spill>,
    pos: usize,
    cur: (f32, f32),
    frames: usize,
    truncated: bool,
}

impl StereoSink {
    pub(crate) fn new(sample_rate: u32, channels: usize, cap: usize, spill_at: usize) -> Self {
        StereoSink {
            sample_rate: sample_rate.max(1),
            channels: channels.max(1),
            cap,
            spill_at: spill_at.max(2),
            mem: Vec::new(),
            spill: None,
            pos: 0,
            cur: (0.0, 0.0),
            frames: 0,
            truncated: false,
        }
    }

    /// Acrescenta amostras intercaladas; `false` quando o áudio foi cortado
    /// e não aceita mais nada.
    pub(crate) fn push(&mut self, samples: &[f32]) -> bool {
        for &v in samples {
            if self.truncated {
                return false;
            }
            match self.pos {
                0 => self.cur = (v, v),
                1 => self.cur.1 = v,
                _ => {}
            }
            self.pos += 1;
            if self.pos == self.channels {
                self.pos = 0;
                let (l, r) = self.cur;
                self.emit(l, r);
            }
        }
        !self.truncated
    }

    fn emit(&mut self, l: f32, r: f32) {
        let cap = if self.spill.is_some() {
            (self.sample_rate as usize)
                .saturating_mul(DISK_MAX_SECONDS)
                .saturating_mul(2)
        } else {
            self.cap
        };
        if self.frames.saturating_mul(2) >= cap {
            self.truncated = true;
            return;
        }
        if let Some(sp) = &mut self.spill {
            sp.peaks.push(l, r);
            sp.pending.extend([l, r]);
            if sp.pending.len() >= WRITE_SAMPLES && !sp.write_pending() {
                crate::util::log_warn("áudio cortado: falha ao gravar o áudio temporário no disco");
                self.truncated = true;
            }
        } else {
            if !reserve_samples(&mut self.mem, 2) {
                crate::util::log_warn(
                    "áudio cortado: memória insuficiente para decodificar o arquivo inteiro",
                );
                self.truncated = true;
                return;
            }
            self.mem.extend([l, r]);
            if self.mem.len() >= self.spill_at {
                self.start_spill();
            }
        }
        if !self.truncated {
            self.frames += 1;
        }
    }

    /// Passa o que está na memória para o disco. Sem disco, segue na memória.
    fn start_spill(&mut self) {
        let Ok(file) = create_spill_file() else {
            crate::util::log_warn("sem arquivo temporário para o áudio; ele fica na memória");
            self.spill_at = usize::MAX;
            return;
        };
        let mut peaks = PeakAcc::default();
        for &[l, r] in self.mem.as_chunks::<2>().0 {
            peaks.push(l, r);
        }
        let mut sp = Spill {
            file,
            bytes: Vec::new(),
            pending: Vec::new(),
            on_disk: 0,
            peaks,
        };
        if sp.write(&self.mem) {
            self.mem = Vec::new();
            self.spill = Some(sp);
        } else {
            crate::util::log_warn("sem espaço para o áudio temporário; ele fica na memória");
            self.spill_at = usize::MAX;
        }
    }

    /// Mantém só os primeiros `frames` quadros (preenchimento do codificador).
    pub(crate) fn trim_to(&mut self, frames: usize) {
        if frames < self.frames {
            self.frames = frames;
            self.mem.truncate(frames.saturating_mul(2));
        }
    }

    pub(crate) fn frames(&self) -> usize {
        self.frames
    }

    /// O áudio montado e se ele foi cortado; `None` se nada chegou.
    pub(crate) fn finish(self) -> Option<(super::AudioData, bool)> {
        let mono = self.channels == 1;
        let mut truncated = self.truncated;
        let data = match self.spill {
            None => super::AudioData::from_stereo(self.sample_rate, self.mem),
            Some(mut sp) => {
                if !sp.pending.is_empty() && !sp.write_pending() {
                    crate::util::log_warn(
                        "áudio cortado: falha ao gravar o áudio temporário no disco",
                    );
                    truncated = true;
                }
                let frames = sp.on_disk.min(self.frames);
                let (mut peaks, mut peaks_lr) = sp.peaks.finish();
                let blocks = frames.div_ceil(PEAK_BLOCK);
                peaks.truncate(blocks);
                peaks_lr.truncate(blocks);
                let disk = Arc::new_cyclic(|me| DiskPcm {
                    file: sp.file,
                    layout: Layout::Spill16,
                    frame_bytes: DISK_FRAME_BYTES,
                    frames,
                    cache: Mutex::new(VecDeque::new()),
                    last: AtomicUsize::new(usize::MAX),
                    stamp: None,
                    changed: AtomicBool::new(false),
                    me: me.clone(),
                });
                super::AudioData::from_disk(self.sample_rate, disk, (peaks, peaks_lr))
            }
        };
        if data.frames() == 0 {
            return None;
        }
        let mut data = data;
        data.mono_source = mono;
        Some((data, truncated))
    }
}

/// WAVE/RF64/AIFF com PCM, com mais de `min_samples` amostras estéreo, lido
/// direto do arquivo original (§3.6): nada é copiado para a memória nem para
/// o disco. `None` quando é curto ou em blocos (ADPCM): o chamador decodifica
/// como antes. Os picos saem de uma leitura do arquivo inteiro.
pub(crate) fn open_source(
    path: &std::path::Path,
    min_samples: usize,
) -> anyhow::Result<Option<super::AudioData>> {
    let file = File::open(path)?;
    let file_len = file.metadata()?.len();
    let loc = super::wav::locate(file_len, |off, buf| read_at(&file, buf, off).is_ok())?;
    let Some(sb) = super::wav::sample_bytes(loc.fmt) else {
        return Ok(None);
    };
    if loc.channels == 0 || loc.channels > 64 || loc.sample_rate == 0 || loc.sample_rate > 1_000_000
    {
        anyhow::bail!("WAVE/AIFF com canais ou taxa inválidos");
    }
    let frame_bytes = sb * usize::from(loc.channels);
    let max_frames = (loc.sample_rate as usize).saturating_mul(DISK_MAX_SECONDS);
    let frames = usize::try_from(loc.len / frame_bytes as u64)
        .unwrap_or(usize::MAX)
        .min(max_frames);
    if frames.saturating_mul(2) < min_samples {
        return Ok(None);
    }
    let stamp = stamp_of(&file);
    let disk = Arc::new_cyclic(|me| DiskPcm {
        file,
        layout: Layout::Source(loc),
        frame_bytes,
        frames,
        cache: Mutex::new(VecDeque::new()),
        last: AtomicUsize::new(usize::MAX),
        stamp,
        changed: AtomicBool::new(false),
        me: me.clone(),
    });
    let mut peaks = PeakAcc::default();
    for k in 0..frames.div_ceil(CHUNK_FRAMES) {
        let Some(c) = disk.read_chunk(k) else {
            anyhow::bail!("falha ao ler o áudio de {}", path.display());
        };
        for &[l, r] in c.as_chunks::<2>().0 {
            peaks.push(l, r);
        }
    }
    let mut a = super::AudioData::from_disk(loc.sample_rate, disk, peaks.finish());
    a.mono_source = loc.channels == 1;
    Ok(Some(a))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::AudioData;

    /// Valor do quadro `i`, exato em 16 bits no disco.
    fn val(i: usize) -> f32 {
        (i % 30_000) as f32 / DISK_SCALE
    }

    fn ramp(frames: usize) -> Vec<f32> {
        (0..frames).flat_map(|i| [val(i), -val(i)]).collect()
    }

    fn sink_to_disk(frames: usize) -> AudioData {
        let mut s = StereoSink::new(48_000, 2, usize::MAX, 64);
        assert!(s.push(&ramp(frames)));
        let (a, cut) = s.finish().expect("áudio");
        assert!(!cut);
        assert!(a.is_on_disk(), "passou do limite: vai para o disco");
        a
    }

    #[test]
    fn audio_no_disco_le_igual_a_memoria() {
        let n = CHUNK_FRAMES * 2 + 123;
        let disk = sink_to_disk(n);
        let mem = AudioData::from_stereo(48_000, ramp(n));
        assert_eq!(disk.frames(), n);
        assert_eq!(disk.peaks, mem.peaks);
        assert_eq!(disk.peaks_lr, mem.peaks_lr);
        // quadros soltos, nas bordas dos pedaços e depois do fim
        for f in [0, 1, CHUNK_FRAMES - 1, CHUNK_FRAMES, n - 1, n, n + 5] {
            assert_eq!(disk.frame(f), mem.frame(f), "quadro {f}");
        }
        // trecho que atravessa dois pedaços e passa do fim
        for start in [CHUNK_FRAMES - 10, n - 3] {
            let (mut a, mut b) = (vec![9.0; 40], vec![9.0; 40]);
            assert_eq!(
                disk.read_frames(start, &mut a),
                mem.read_frames(start, &mut b)
            );
            assert_eq!(a, b, "início {start}");
        }
        let d: Vec<f32> = disk.blocks(5, n, 1000).flat_map(|b| b.to_vec()).collect();
        let m: Vec<f32> = mem.blocks(5, n, 1000).flat_map(|b| b.to_vec()).collect();
        assert_eq!(d, m);
    }

    #[test]
    fn sink_converte_canais_corta_no_limite_e_apara() {
        // mono vira L = R e marca a fonte como mono
        let mut s = StereoSink::new(8_000, 1, usize::MAX, usize::MAX);
        assert!(s.push(&[0.5, 0.25]));
        let (a, _) = s.finish().expect("áudio");
        assert!(a.mono_source);
        assert_eq!((a.frame(0), a.frame(1)), ((0.5, 0.5), (0.25, 0.25)));
        // 5.1: fica com L e R; um pacote pode terminar no meio do quadro
        let mut s = StereoSink::new(48_000, 6, usize::MAX, usize::MAX);
        assert!(s.push(&[1.0, 2.0, 3.0]));
        assert!(s.push(&[4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0]));
        let (a, _) = s.finish().expect("áudio");
        assert_eq!(
            (a.frames(), a.frame(0), a.frame(1)),
            (2, (1.0, 2.0), (7.0, 8.0))
        );
        // limite de amostras na memória: corta e para de aceitar
        let mut s = StereoSink::new(48_000, 2, 10, usize::MAX);
        assert!(!s.push(&ramp(100)));
        let (a, cut) = s.finish().expect("áudio");
        assert!(cut);
        assert_eq!(a.frames(), 5);
        // aparar o preenchimento final, também no disco
        let mut s = StereoSink::new(48_000, 2, usize::MAX, 64);
        assert!(s.push(&ramp(1000)));
        s.trim_to(990);
        let (a, _) = s.finish().expect("áudio");
        assert_eq!(
            (a.frames(), a.frame(989), a.frame(990)),
            (990, (val(989), -val(989)), (0.0, 0.0))
        );
        assert_eq!(a.peaks.len(), 990usize.div_ceil(PEAK_BLOCK));
        // nada chegou
        assert!(StereoSink::new(48_000, 2, usize::MAX, 64)
            .finish()
            .is_none());
    }

    /// No callback de áudio, um pedaço fora do cache vira silêncio na hora e
    /// chega em segundo plano; fora dele (renderização), a leitura é completa.
    #[test]
    fn callback_de_audio_nunca_espera_o_disco() {
        let a = Arc::new(sink_to_disk(CHUNK_FRAMES * 4));
        let f = CHUNK_FRAMES * 3 + 7;
        let rt = a.clone();
        let first = std::thread::spawn(move || {
            mark_realtime_thread();
            let first = rt.frame(f);
            // a thread de leitura antecipada traz o pedaço logo depois
            let mut later = (0.0, 0.0);
            for _ in 0..400 {
                later = rt.frame(f);
                if later != (0.0, 0.0) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            (first, later)
        })
        .join()
        .expect("thread");
        assert_eq!(first.0, (0.0, 0.0), "fora do cache: silêncio, sem esperar");
        assert_eq!(first.1, (val(f), -val(f)), "chega em segundo plano");
        // fora do callback, um pedaço novo é lido na hora
        let g = CHUNK_FRAMES + 3;
        assert_eq!(a.frame(g), (val(g), -val(g)));
        // aquecer antes de tocar: o callback já encontra o pedaço
        let b = Arc::new(sink_to_disk(CHUNK_FRAMES * 4));
        b.warm(CHUNK_FRAMES * 2 + 1);
        let rt = b.clone();
        let v = std::thread::spawn(move || {
            mark_realtime_thread();
            rt.frame(CHUNK_FRAMES * 2 + 1)
        })
        .join()
        .expect("thread");
        let w = val(CHUNK_FRAMES * 2 + 1);
        assert_eq!(v, (w, -w));
    }

    /// 16 bits com +6 dB de folga: o que cabe volta exato ou a menos de meio
    /// passo; acima de +6 dBFS satura, NaN vira silêncio.
    #[test]
    fn disco_guarda_16_bits_com_folga_e_limite_de_48_h() {
        for v in [0.0, 0.5, -1.0, 1.0, 1.5, -1.999, 1e-4, -3e-5] {
            assert!((from_disk(to_disk(v)) - v).abs() <= 0.5 / DISK_SCALE, "{v}");
        }
        assert_eq!(from_disk(to_disk(10.0)), f32::from(i16::MAX) / DISK_SCALE);
        assert_eq!(from_disk(to_disk(-10.0)), -2.0);
        assert_eq!(from_disk(to_disk(f32::NAN)), 0.0);
        // na memória vale o limite do sink; no disco, 48 h
        let mut s = StereoSink::new(10, 2, 20, 8);
        assert!(
            s.push(&ramp(50)),
            "no disco o limite de 20 amostras não vale"
        );
        let (a, cut) = s.finish().expect("áudio");
        assert!(!cut && a.is_on_disk());
        assert_eq!(a.frames(), 50);
    }

    /// WAVE 16 bits estéreo, WAVE 24 bits mono e AIFF float com blocos antes
    /// das amostras: lidos direto do arquivo dão o mesmo que decodificar tudo.
    #[test]
    fn wav_e_aiff_longos_lidos_direto_do_arquivo() {
        fn chunk(id: &[u8], body: &[u8], be: bool) -> Vec<u8> {
            let n = body.len() as u32;
            let mut c = id.to_vec();
            c.extend(if be { n.to_be_bytes() } else { n.to_le_bytes() });
            c.extend(body);
            if body.len() % 2 == 1 {
                c.push(0);
            }
            c
        }
        fn wave(ch: u16, bits: u16, tag: u16, data: &[u8]) -> Vec<u8> {
            let align = ch * bits / 8;
            let mut fmt = Vec::new();
            fmt.extend(tag.to_le_bytes());
            fmt.extend(ch.to_le_bytes());
            fmt.extend(48_000u32.to_le_bytes());
            fmt.extend((48_000 * u32::from(align)).to_le_bytes());
            fmt.extend(align.to_le_bytes());
            fmt.extend(bits.to_le_bytes());
            let mut body = b"WAVE".to_vec();
            body.extend(chunk(b"LIST", b"INFOabc", false));
            body.extend(chunk(b"fmt ", &fmt, false));
            body.extend(chunk(b"data", data, false));
            chunk(b"RIFF", &body, false)
        }
        fn aiff_f32(ch: u16, data: &[u8]) -> Vec<u8> {
            let frames = (data.len() / (4 * usize::from(ch))) as u32;
            let mut comm = Vec::new();
            comm.extend(ch.to_be_bytes());
            comm.extend(frames.to_be_bytes());
            comm.extend(32u16.to_be_bytes());
            // 48000 em 80 bits estendido
            comm.extend([0x40, 0x0E, 0xBB, 0x80, 0, 0, 0, 0, 0, 0]);
            comm.extend(b"fl32");
            comm.extend(b"\x00\x00");
            let mut ssnd = vec![0u8; 8];
            ssnd.extend(data);
            let mut body = b"AIFC".to_vec();
            body.extend(chunk(b"COMM", &comm, true));
            body.extend(chunk(b"SSND", &ssnd, true));
            chunk(b"FORM", &body, true)
        }
        let n = CHUNK_FRAMES + 777;
        let s16: Vec<u8> = (0..n * 2)
            .flat_map(|i| ((i as i32 * 37 % 60_000 - 30_000) as i16).to_le_bytes())
            .collect();
        let s24: Vec<u8> = (0..n)
            .flat_map(|i| {
                let v = (i as i32 * 5_003) % 8_000_000 - 4_000_000;
                let b = v.to_le_bytes();
                [b[0], b[1], b[2]]
            })
            .collect();
        let f32be: Vec<u8> = (0..n * 2)
            .flat_map(|i| (((i % 1000) as f32 / 500.0) - 1.0).to_be_bytes())
            .collect();
        let files = [
            ("e16.wav", wave(2, 16, 1, &s16)),
            ("m24.wav", wave(1, 24, 1, &s24)),
            ("f32.aif", aiff_f32(2, &f32be)),
        ];
        let dir = std::env::temp_dir().join(format!("neoveg-wav-direto-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("pasta");
        for (name, bytes) in files {
            let p = dir.join(name);
            std::fs::write(&p, &bytes).expect("grava");
            let direct = open_source(&p, 0).expect("abre").expect("direto");
            let pcm = crate::media::wav::decode(&bytes, usize::MAX).expect("decodifica");
            let mem =
                AudioData::from_interleaved(pcm.sample_rate, pcm.channels.into(), pcm.samples);
            assert!(direct.is_on_disk(), "{name}");
            assert_eq!(direct.mono_source, mem.mono_source, "{name}");
            assert_eq!((direct.sample_rate, direct.frames()), (48_000, n), "{name}");
            assert_eq!(direct.peaks, mem.peaks, "{name}");
            for f in [0, 1, CHUNK_FRAMES - 1, CHUNK_FRAMES, n - 1, n] {
                assert_eq!(direct.frame(f), mem.frame(f), "{name} quadro {f}");
            }
            // curto demais para o limite: fica para a decodificação de sempre
            assert!(open_source(&p, usize::MAX).expect("abre").is_none());
        }
        // cabeçalho quebrado: erro, sem pânico
        let bad = dir.join("ruim.wav");
        std::fs::write(&bad, b"RIFF\x10\x00\x00\x00WAVEfmt ").expect("grava");
        assert!(open_source(&bad, 0).is_err());
        // alterado com o projeto aberto: silêncio, não ruído do arquivo novo
        let p = dir.join("muda.wav");
        std::fs::write(&p, wave(2, 16, 1, &s16)).expect("grava");
        // nada lido ainda além dos picos (que não passam pelo cache)
        let a = open_source(&p, 0).expect("abre").expect("direto");
        let mut outro = wave(2, 16, 1, &s16);
        outro.extend([0u8; 64]);
        std::fs::write(&p, outro).expect("regrava");
        assert_eq!(a.frame(5), (0.0, 0.0));
        assert_eq!(a.frame(CHUNK_FRAMES + 5), (0.0, 0.0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mixagem_le_do_disco_por_varias_threads() {
        let a = Arc::new(sink_to_disk(CHUNK_FRAMES * (CACHE_CHUNKS + 3)));
        let hs: Vec<_> = (0..4)
            .map(|t| {
                let a = a.clone();
                std::thread::spawn(move || {
                    for f in (t..a.frames()).step_by(7919) {
                        assert_eq!(a.frame(f), (val(f), -val(f)));
                    }
                })
            })
            .collect();
        for h in hs {
            h.join().expect("thread");
        }
    }
}
