//! Reprodução em tempo real: saída de áudio (cpal/WASAPI) que também serve de
//! relógio mestre, e um worker de prévia de vídeo em segundo plano.

use crate::engine::audio::{Meters, Mixer, TransportVarispeed};
use crate::engine::loudness::{LoudnessAnalyzer, LoudnessSnapshot};
use crate::engine::video::{render_event_still, render_frame_with_opts, VideoRenderOpts};
use crate::engine::Frame;
use crate::media::{AudioData, MediaCache};
use crate::model::{FrameRate, Id, Project, Ticks};
use crate::render::{WavBits, WavWriter};
use crate::scopes;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};

pub struct Shared {
    pub project: Arc<Project>,
    pub audio: HashMap<Id, Arc<AudioData>>,
    pub playing: bool,
    /// Posição em amostras na taxa do dispositivo.
    pub pos: i64,
    pub loop_range: Option<(i64, i64)>,
    pub mixer: Mixer,
    pub varispeed: TransportVarispeed,
    pub meters: Meters,
    pub loudness: LoudnessAnalyzer,
    pub loudness_snapshot: LoudnessSnapshot,
    /// Velocidade de reprodução (`Playback Rate` contínuo / shuttle J-K-L).
    pub speed: f64,
    pub frac: f64,
    pub dim: bool,
    pub mono_downmix: bool,
    /// Silencia apenas a monitoração de áudio da prévia sem afetar as trilhas/render.
    pub preview_muted: bool,
    /// Ganho linear do barramento Preview (audição no Trimmer/Explorer, Master Bus p. 50).
    pub preview_bus_gain: f32,
    /// Erro ocorrido na thread de áudio, exibido pela interface.
    pub error: Option<String>,
    /// Áudio sendo reproduzido no painel Trimmer (se ativo).
    pub trimmer_audio: Option<TrimmerAudioPlayback>,
    /// Efeito sonoro curto da interface (ex.: conclusão de renderização) mixado na saída.
    pub ui_chime: Option<(Vec<[f32; 2]>, usize)>,
}

/// Estado de reprodução de áudio na janela Trimmer.
#[derive(Clone, Debug, Default)]
pub struct TrimmerAudioPlayback {
    pub media_id: Id,
    /// Posição do cursor em amostras na taxa de amostragem do dispositivo/mixer.
    pub pos: i64,
    /// Faixa de seleção em loop em amostras (in, out).
    pub loop_range: Option<(i64, i64)>,
    pub playing: bool,
    /// Velocidade de reprodução/shuttle (`1.0` normal, negativos para reverso; `0.0` equivale a `1.0`).
    pub speed: f64,
}

impl TrimmerAudioPlayback {
    pub fn effective_speed(&self) -> f64 {
        if self.speed.is_finite() && self.speed.abs() >= 0.05 {
            self.speed.clamp(-8.0, 8.0)
        } else {
            1.0
        }
    }
}

impl Shared {
    pub fn reset_dsp(&mut self) {
        self.mixer.reset();
        self.varispeed.reset();
        if let Some(ref mut trim) = self.trimmer_audio {
            trim.playing = false;
        }
    }
}

pub struct AudioOut {
    _stream: Option<cpal::Stream>,
    /// Thread que mixa à frente do callback (#240); para no `Drop`.
    mixer_thread: Option<MixerThread>,
    pub shared: Arc<Mutex<Shared>>,
    pub sr: u32,
    pub device_name: String,
    pub error: Option<String>,
}

/// Mantém viva a thread que fez a primeira consulta de dispositivos de áudio.
///
/// Por quê: no Windows o `cpal` (WASAPI) cria o enumerador de dispositivos COM
/// uma única vez, num `static`, na primeira thread que consulta dispositivos, e
/// cada thread desinicializa o COM ao terminar. Se essa primeira thread morre
/// (um teste, um worker), o enumerador fica sem apartamento e a próxima
/// consulta derruba o processo com `STATUS_ACCESS_VIOLATION` — visto no runner
/// da CI, que não tem placa de som (com placa, a thread do stream mantém o COM
/// vivo e esconde o problema). Esta thread faz a primeira consulta e nunca
/// termina. Não remova sem resolver o enumerador do `cpal` de outro jeito.
#[cfg(windows)]
pub(crate) fn ensure_audio_com_keeper() {
    use std::sync::OnceLock;
    use std::time::Duration;
    static KEEPER: OnceLock<()> = OnceLock::new();
    KEEPER.get_or_init(|| {
        let (tx, rx) = channel::<()>();
        let spawned = std::thread::Builder::new()
            .name("audio-com".into())
            .spawn(move || {
                let _ = cpal::default_host().default_output_device();
                let _ = tx.send(());
                loop {
                    std::thread::park();
                }
            });
        if spawned.is_ok() {
            let _ = rx.recv_timeout(Duration::from_secs(10));
        }
    });
}

#[cfg(not(windows))]
pub(crate) fn ensure_audio_com_keeper() {}

/// Nomes das saídas e das entradas de áudio do sistema.
///
/// Nunca bloqueia a thread chamadora (UI): devolve imediatamente o último
/// snapshot em cache e, quando o TTL de 15 s expira (ou na primeira chamada),
/// dispara a enumeração `cpal`/WASAPI em thread isolada (§0.6).
pub fn audio_device_names() -> (Vec<String>, Vec<String>) {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::OnceLock;
    use std::time::{Duration, Instant};
    type Cached = Option<(Instant, Vec<String>, Vec<String>)>;
    static CACHE: OnceLock<Mutex<Cached>> = OnceLock::new();
    static REFRESHING: AtomicBool = AtomicBool::new(false);
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    let (snapshot, needs_refresh) = {
        let c = crate::util::lock(cache);
        match c.as_ref() {
            Some((t, outs, ins)) => (
                (outs.clone(), ins.clone()),
                t.elapsed() >= Duration::from_secs(15),
            ),
            None => ((Vec::new(), Vec::new()), true),
        }
    };
    if needs_refresh && !REFRESHING.swap(true, Ordering::AcqRel) {
        let spawned = crate::util::spawn("neoveg-audio-enum", move || {
            let _ = crate::util::guard("audio_device_enum", || {
                ensure_audio_com_keeper();
                let host = cpal::default_host();
                let outs = device_list(host.output_devices())
                    .iter()
                    .filter_map(|d| d.name().ok())
                    .collect::<Vec<_>>();
                let ins = device_list(host.input_devices())
                    .iter()
                    .filter_map(|d| d.name().ok())
                    .collect::<Vec<_>>();
                let mut c = crate::util::lock(cache);
                *c = Some((Instant::now(), outs, ins));
            });
            REFRESHING.store(false, Ordering::Release);
        });
        if spawned.is_err() {
            REFRESHING.store(false, Ordering::Release);
        }
    }
    snapshot
}

/// O dispositivo de nome `preferred`, ou o padrão do sistema (nome vazio ou
/// dispositivo que sumiu, ex.: fone desconectado); `true` quando caiu no padrão
/// por não achar o preferido.
fn device_list<I: Iterator<Item = cpal::Device>, E>(it: Result<I, E>) -> Vec<cpal::Device> {
    it.map(Iterator::collect).unwrap_or_default()
}

fn pick_device(
    devices: Vec<cpal::Device>,
    default: Option<cpal::Device>,
    preferred: &str,
) -> (Option<cpal::Device>, bool) {
    let preferred = preferred.trim();
    if preferred.is_empty() {
        return (default, false);
    }
    let found = devices
        .into_iter()
        .find(|x| x.name().is_ok_and(|n| n == preferred));
    match found {
        Some(d) => (Some(d), false),
        None => (default, true),
    }
}

impl AudioOut {
    pub fn new(project: Arc<Project>) -> Self {
        Self::with_device(project, "")
    }

    /// Abre a saída de nome `preferred` (vazio = padrão do sistema).
    pub fn with_device(project: Arc<Project>, preferred: &str) -> Self {
        ensure_audio_com_keeper();
        let mut sr = 48000;
        let mut device_name = "(sem dispositivo)".to_string();
        let mut error = None;
        let host = cpal::default_host();
        let (device, missing) = pick_device(
            device_list(host.output_devices()),
            host.default_output_device(),
            preferred,
        );
        if missing {
            error = Some(format!(
                "saída de áudio \"{preferred}\" não encontrada; usando a padrão do sistema"
            ));
        }
        let config = device.as_ref().and_then(|d| d.default_output_config().ok());
        if let Some(c) = &config {
            let raw_sr = c.sample_rate().0;
            sr = if raw_sr == 0 {
                48_000
            } else {
                raw_sr.clamp(8_000, 192_000)
            };
        }
        let shared = Arc::new(Mutex::new(Shared {
            project,
            audio: HashMap::new(),
            playing: false,
            pos: 0,
            loop_range: None,
            mixer: Mixer::new(sr),
            varispeed: TransportVarispeed::new(),
            meters: Meters::default(),
            loudness: LoudnessAnalyzer::new(sr),
            loudness_snapshot: LoudnessSnapshot::default(),
            speed: 1.0,
            frac: 0.0,
            dim: false,
            mono_downmix: false,
            preview_muted: false,
            preview_bus_gain: 1.0,
            error: None,
            trimmer_audio: None,
            ui_chime: None,
        }));
        let mut stream = None;
        let mut mixer_thread = None;
        if let (Some(dev), Some(cfg)) = (device, config) {
            device_name = dev.name().unwrap_or_default();
            let ring = Arc::new(AudioRing::new(RING_FRAMES * 2));
            match MixerThread::spawn(shared.clone(), ring.clone()) {
                Err(e) => error = Some(format!("falha ao iniciar a mixagem de áudio: {e}")),
                Ok(mt) => match build_stream(&dev, cfg, shared.clone(), ring, mt.wake()) {
                    Ok(s) => {
                        if let Err(e) = s.play() {
                            error = Some(format!("falha ao iniciar áudio: {e}"));
                        }
                        stream = Some(s);
                        mixer_thread = Some(mt);
                    }
                    Err(e) => error = Some(format!("falha ao abrir dispositivo de áudio: {e}")),
                },
            }
        } else {
            error = Some("nenhum dispositivo de saída de áudio".into());
        }
        AudioOut {
            _stream: stream,
            mixer_thread,
            shared,
            sr,
            device_name,
            error,
        }
    }

    pub fn has_device(&self) -> bool {
        self._stream.is_some()
    }

    /// Troca a saída sem perder o projeto, o áudio carregado nem os ajustes de
    /// monitoração (escurecer, mono, prévia). Para a reprodução.
    pub fn reopen(&mut self, preferred: &str) {
        let old = {
            let s = crate::util::lock(&self.shared);
            (
                s.project.clone(),
                s.audio.clone(),
                s.dim,
                s.mono_downmix,
                s.preview_muted,
                s.preview_bus_gain,
                s.mixer.bypass_fx,
                s.pos,
            )
        };
        // fecha a saída antiga antes de abrir a nova (alguns drivers só deixam uma)
        self._stream = None;
        self.mixer_thread = None;
        let fresh = Self::with_device(old.0, preferred);
        {
            let mut s = crate::util::lock(&fresh.shared);
            s.audio = old.1;
            s.dim = old.2;
            s.mono_downmix = old.3;
            s.preview_muted = old.4;
            s.preview_bus_gain = old.5;
            s.mixer.bypass_fx = old.6;
            s.pos = old.7;
        }
        *self = fresh;
    }

    /// Posição que está sendo ouvida agora: a mixagem anda à frente do que o
    /// dispositivo já tocou pelo que está na fila; o relógio da interface usa
    /// esta, não `Shared::pos`.
    pub fn heard_pos(&self, s: &Shared) -> i64 {
        let queued = self.mixer_thread.as_ref().map_or(0, |m| m.ring.len() / 2) as f64;
        let speed = if s.playing && s.speed.is_finite() {
            s.speed
        } else {
            0.0
        };
        s.pos.saturating_sub((queued * speed).round() as i64)
    }

    pub fn loudness_snapshot(&self) -> LoudnessSnapshot {
        crate::util::lock(&self.shared).loudness_snapshot.clone()
    }

    pub fn reset_loudness(&self) {
        let mut s = crate::util::lock(&self.shared);
        s.loudness.reset();
        s.loudness_snapshot = s.loudness.snapshot();
    }

    /// Ignora ou reativa todos os efeitos de áudio (eventos, trilhas, barramentos e master).
    pub fn set_bypass_audio_fx(&self, bypass: bool) {
        let mut s = crate::util::lock(&self.shared);
        s.mixer.bypass_fx = bypass;
    }

    /// Toca um efeito sonoro sintetizado em Rust puro ao concluir uma renderização
    /// (`success = true` toca um arpejo harmônico ascendente; `false` toca um alerta suave descendente).
    pub fn play_render_chime(&self, success: bool) {
        let samples = synthesize_render_chime(self.sr, success);
        if samples.is_empty() {
            return;
        }
        {
            let mut s = crate::util::lock(&self.shared);
            s.ui_chime = Some((samples, 0));
        }
        if let Some(m) = &self.mixer_thread {
            m.wake().unpark();
        }
    }

    /// Avança o relógio quando não há dispositivo de áudio.
    pub fn tick_without_device(&self, dt: f64) {
        if self.has_device() || !dt.is_finite() || dt < 0.0 {
            return;
        }
        let dt = dt.min(10.0);
        let mut s = crate::util::lock(&self.shared);
        if s.playing {
            let speed = if s.speed.is_finite() { s.speed } else { 1.0 };
            let frac = if s.frac.is_finite() { s.frac } else { 0.0 };
            let adv = dt * self.sr as f64 * speed + frac;
            if adv.is_finite() {
                s.pos = s.pos.saturating_add(adv.trunc() as i64);
                s.frac = adv.fract();
            } else {
                s.frac = 0.0;
            }
            if let Some((a, b)) = s.loop_range {
                if b > a && s.pos >= b {
                    s.pos = a;
                }
            }
            if s.pos < 0 {
                s.pos = 0;
                s.playing = false;
            }
        } else if let Some(ref mut trim) = s.trimmer_audio {
            if trim.playing {
                let spd = trim.effective_speed();
                let adv = if spd.is_finite() {
                    dt * self.sr as f64 * spd
                } else {
                    0.0
                };
                if adv.is_finite() {
                    trim.pos = trim.pos.saturating_add(adv.trunc() as i64);
                }
                if let Some((a, b)) = trim.loop_range {
                    if b > a && (trim.pos >= b || trim.pos < a) {
                        trim.pos = wrap_loop_pos(trim.pos, a, b);
                    }
                } else if trim.pos < 0 {
                    trim.pos = 0;
                    trim.playing = false;
                }
            }
        }
    }
}

#[inline]
fn wrap_loop_pos(pos: i64, start: i64, end: i64) -> i64 {
    if end <= start {
        return pos;
    }
    let span = i128::from(end) - i128::from(start);
    let wrapped = i128::from(start) + (i128::from(pos) - i128::from(start)).rem_euclid(span);
    wrapped.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
}

#[inline]
fn sanitize_audio_sample(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

fn build_stream(
    dev: &cpal::Device,
    cfg: cpal::SupportedStreamConfig,
    shared: Arc<Mutex<Shared>>,
    ring: Arc<AudioRing>,
    wake: std::thread::Thread,
) -> anyhow::Result<cpal::Stream> {
    let fmt = cfg.sample_format();
    let config: cpal::StreamConfig = cfg.into();
    let channels = config.channels as usize;
    let err_shared = shared.clone();
    // §0.2 / §0.6: nunca usar `eprintln!` em callback de áudio (pode entrar em
    // pânico com stderr fechado no Windows GUI). Registra no estado compartilhado.
    let err_fn = move |e: cpal::StreamError| {
        let _ = crate::util::catch_isolated(|| {
            let msg = format!("erro no fluxo de áudio: {e}");
            crate::util::log_warn(&msg);
            if let Ok(mut s) = err_shared.try_lock() {
                s.error = Some(msg);
            }
        });
    };
    let mut out = RingReader::new(ring, wake);
    let stream = match fmt {
        cpal::SampleFormat::F32 => dev.build_output_stream(
            &config,
            move |data: &mut [f32], _| out.fill(data, channels, sanitize_audio_sample),
            err_fn,
            None,
        )?,
        cpal::SampleFormat::I16 => dev.build_output_stream(
            &config,
            move |data: &mut [i16], _| {
                out.fill(data, channels, |v| {
                    (sanitize_audio_sample(v) * 32767.0) as i16
                })
            },
            err_fn,
            None,
        )?,
        cpal::SampleFormat::U16 => dev.build_output_stream(
            &config,
            move |data: &mut [u16], _| {
                out.fill(data, channels, |v| {
                    ((sanitize_audio_sample(v) * 0.5 + 0.5) * 65535.0) as u16
                })
            },
            err_fn,
            None,
        )?,
        other => anyhow::bail!("formato de amostra não suportado: {other:?}"),
    };
    Ok(stream)
}

/// Áudio em disco sob o cursor `t`, com o quadro de cada um, para aquecer o
/// cache antes de tocar (`AudioData::warm`) sem segurar o estado compartilhado
/// enquanto lê o disco.
// sequências aninhadas não precisam: o áudio delas é mixado antes, na memória
pub fn audio_to_warm(
    project: &Project,
    audio: &HashMap<Id, Arc<AudioData>>,
    t: Ticks,
) -> Vec<(Arc<AudioData>, usize)> {
    let mut out = Vec::new();
    for e in project.tracks.iter().flat_map(|tr| &tr.events) {
        if !e.contains(t) {
            continue;
        }
        let Some(a) = audio.get(&e.media_id).filter(|a| a.is_on_disk()) else {
            continue;
        };
        if let Some(mt) = e.media_time(t, Some(a.duration())) {
            let f = mt.to_samples_floor(a.sample_rate).max(0) as usize;
            out.push((a.clone(), f));
        }
    }
    out
}

/// Quadros que a thread de mixagem mantém prontos à frente do dispositivo
/// (~21 ms a 48 kHz): é a latência que a fila acrescenta.
const TARGET_FRAMES: usize = 1024;
/// Quadros mixados de cada vez.
const BLOCK_FRAMES: usize = 256;
/// Capacidade da fila (folga para o dispositivo pedir blocos grandes).
const RING_FRAMES: usize = 8192;

/// Fila de amostras estéreo entre a thread de mixagem (produtor) e o callback
/// do dispositivo (consumidor): um produtor, um consumidor, sem trava, sem
/// alocação e sem `unsafe` (as amostras ficam em `AtomicU32`).
pub(crate) struct AudioRing {
    buf: Box<[AtomicU32]>,
    /// Amostras escritas desde o início (só o produtor escreve).
    head: AtomicU64,
    /// Amostras lidas desde o início (só o consumidor escreve).
    tail: AtomicU64,
    /// Descarte pedido pelo produtor: tudo antes de `flush_at` sai sem tocar.
    epoch: AtomicU64,
    flush_at: AtomicU64,
}

impl AudioRing {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            buf: (0..capacity.max(2)).map(|_| AtomicU32::new(0)).collect(),
            head: AtomicU64::new(0),
            tail: AtomicU64::new(0),
            epoch: AtomicU64::new(0),
            flush_at: AtomicU64::new(0),
        }
    }

    /// Amostras na fila (pode estar um pouco atrasado, nunca negativo).
    pub(crate) fn len(&self) -> usize {
        let h = self.head.load(Ordering::Acquire);
        let t = self.tail.load(Ordering::Acquire);
        h.saturating_sub(t.max(self.flush_at.load(Ordering::Acquire))) as usize
    }

    /// Produtor: põe o que couber de `data`; devolve quantas amostras entraram.
    pub(crate) fn push(&self, data: &[f32]) -> usize {
        let cap = self.buf.len() as u64;
        let h = self.head.load(Ordering::Relaxed);
        let t = self.tail.load(Ordering::Acquire);
        let free = cap.saturating_sub(h.saturating_sub(t)) as usize;
        let n = data.len().min(free);
        for (i, v) in data.iter().take(n).enumerate() {
            if let Some(slot) = self.buf.get(((h + i as u64) % cap) as usize) {
                slot.store(v.to_bits(), Ordering::Relaxed);
            }
        }
        self.head.store(h + n as u64, Ordering::Release);
        n
    }

    /// Produtor: o que já está na fila não toca mais (parou, saltou).
    pub(crate) fn flush(&self) {
        self.flush_at
            .store(self.head.load(Ordering::Relaxed), Ordering::Release);
        self.epoch.fetch_add(1, Ordering::Release);
    }

    /// Consumidor: tira até `out.len()` amostras; devolve quantas saíram.
    pub(crate) fn pop(&self, out: &mut [f32], seen_epoch: &mut u64) -> usize {
        let cap = self.buf.len() as u64;
        let mut t = self.tail.load(Ordering::Relaxed);
        let e = self.epoch.load(Ordering::Acquire);
        if e != *seen_epoch {
            *seen_epoch = e;
            t = t.max(self.flush_at.load(Ordering::Acquire));
        }
        let h = self.head.load(Ordering::Acquire);
        let n = (h.saturating_sub(t) as usize).min(out.len());
        for (i, o) in out.iter_mut().take(n).enumerate() {
            *o = self
                .buf
                .get(((t + i as u64) % cap) as usize)
                .map_or(0.0, |s| f32::from_bits(s.load(Ordering::Relaxed)));
        }
        self.tail.store(t + n as u64, Ordering::Release);
        n
    }
}

/// Lado do callback: copia da fila para o dispositivo. Não trava, não aloca
/// depois do primeiro bloco e não espera nada; faltando amostras, sai silêncio.
struct RingReader {
    ring: Arc<AudioRing>,
    wake: std::thread::Thread,
    epoch: u64,
    scratch: Vec<f32>,
}

impl RingReader {
    fn new(ring: Arc<AudioRing>, wake: std::thread::Thread) -> Self {
        Self {
            ring,
            wake,
            epoch: 0,
            scratch: Vec::new(),
        }
    }

    fn fill<T: Copy>(&mut self, data: &mut [T], channels: usize, conv: impl Fn(f32) -> T) {
        let channels = channels.max(1);
        let frames = data.len() / channels;
        if self.scratch.len() < frames * 2 {
            // só no primeiro bloco (ou se o dispositivo pedir um maior)
            self.scratch.resize(frames * 2, 0.0);
        }
        let buf = &mut self.scratch[..frames * 2];
        let got = self.ring.pop(buf, &mut self.epoch);
        buf[got..].iter_mut().for_each(|v| *v = 0.0);
        // a mixagem repõe o que saiu
        self.wake.unpark();
        for f in 0..frames {
            let l = buf.get(f * 2).copied().unwrap_or(0.0);
            let r = buf.get(f * 2 + 1).copied().unwrap_or(0.0);
            for c in 0..channels {
                if let Some(d) = data.get_mut(f * channels + c) {
                    *d = conv(match (channels, c) {
                        (1, _) => (l + r) * 0.5,
                        (_, 0) => l,
                        (_, 1) => r,
                        _ => 0.0,
                    });
                }
            }
        }
    }
}

/// Onde a reprodução está: uma mudança entre um bloco e o seguinte que não
/// veio da própria mixagem (parar, saltar, outra velocidade) descarta a fila.
#[derive(Clone, Copy, PartialEq)]
struct Cursor {
    playing: bool,
    pos: i64,
    speed_bits: u64,
    trim_playing: bool,
    trim_pos: i64,
}

fn cursor_of(s: &Shared) -> Cursor {
    let trim = s.trimmer_audio.as_ref().filter(|t| t.playing);
    Cursor {
        playing: s.playing,
        pos: s.pos,
        speed_bits: s.speed.to_bits(),
        trim_playing: trim.is_some(),
        trim_pos: trim.map_or(0, |t| t.pos),
    }
}

/// Thread que mixa à frente do dispositivo (#240): o callback só copia da
/// fila. Aqui ficam a trava do estado compartilhado, a leitura do disco e o
/// processamento dos plug-ins, que antes rodavam no callback.
struct MixerThread {
    ring: Arc<AudioRing>,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl MixerThread {
    fn spawn(shared: Arc<Mutex<Shared>>, ring: Arc<AudioRing>) -> std::io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let (r, st) = (ring.clone(), stop.clone());
        let handle = std::thread::Builder::new()
            .name("audio-mixer".into())
            .spawn(move || {
                let _ = crate::util::catch_isolated(|| mixer_loop(&shared, &r, &st));
            })?;
        Ok(Self {
            ring,
            stop,
            handle: Some(handle),
        })
    }

    fn wake(&self) -> std::thread::Thread {
        self.handle
            .as_ref()
            .map_or_else(std::thread::current, |h| h.thread().clone())
    }
}

impl Drop for MixerThread {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(h) = self.handle.take() {
            h.thread().unpark();
            let _ = h.join();
        }
    }
}

fn mixer_loop(shared: &Arc<Mutex<Shared>>, ring: &AudioRing, stop: &AtomicBool) {
    use std::time::Duration;
    // a mixagem não espera o disco: um pedaço fora do cache sai em silêncio
    // e chega pela leitura antecipada
    crate::media::pcm_disk::mark_realtime_thread();
    let mut buf = vec![0f32; BLOCK_FRAMES * 2];
    let mut last: Option<Cursor> = None;
    while !stop.load(Ordering::Acquire) {
        let before = cursor_of(&crate::util::lock(shared));
        if last.is_some_and(|l| l != before) {
            ring.flush();
        }
        let has_chime = crate::util::lock(shared).ui_chime.is_some();
        if !before.playing && !before.trim_playing && !has_chime {
            // parado: zera os medidores e espera o play
            let _ = crate::util::guard("mixagem de áudio", || {
                mix_into(&mut buf, BLOCK_FRAMES, shared)
            });
            last = Some(cursor_of(&crate::util::lock(shared)));
            std::thread::park_timeout(Duration::from_millis(20));
            continue;
        }
        if ring.len() >= TARGET_FRAMES * 2 {
            last = Some(before);
            std::thread::park_timeout(Duration::from_millis(5));
            continue;
        }
        // §0.6: um pânico na mixagem não derruba o áudio: para e avisa
        match crate::util::guard("mixagem de áudio", || {
            mix_into(&mut buf, BLOCK_FRAMES, shared)
        }) {
            Ok(after) => {
                ring.push(&buf);
                last = Some(after);
            }
            Err(_) => {
                let mut s = crate::util::lock(shared);
                s.playing = false;
                s.reset_dsp();
                s.error = Some("falha interna na mixagem de áudio; reprodução interrompida".into());
                last = Some(cursor_of(&s));
            }
        }
    }
}

/// Mixa `frames` quadros e devolve onde a reprodução ficou, lido sob a mesma
/// trava (uma mudança da interface depois disso aparece como salto).
fn mix_into(buf: &mut [f32], frames: usize, shared: &Arc<Mutex<Shared>>) -> Cursor {
    {
        let mut s = crate::util::lock(shared);
        if s.playing {
            let project = s.project.clone();
            let speed = s.speed;
            let loop_range = s.loop_range;
            let sh = &mut *s;
            let mut pos = sh.pos;
            let mut frac = sh.frac;
            let hit_start = sh.varispeed.process(
                speed,
                &mut pos,
                &mut frac,
                loop_range,
                &mut buf[..frames * 2],
                |sample_pos, chunk| {
                    sh.mixer.process(&project, &sh.audio, sample_pos, chunk);
                },
            );
            sh.pos = pos;
            sh.frac = frac;
            if hit_start {
                sh.playing = false;
                sh.reset_dsp();
            }
            s.meters = s.mixer.meters.clone();
            s.loudness.push_interleaved(&buf[..frames * 2]);
            s.loudness_snapshot = s.loudness.snapshot();
            if s.mono_downmix {
                let mut mono_peak = 0.0_f32;
                for pair in buf.as_chunks_mut::<2>().0.iter_mut().take(frames) {
                    let m = 0.5 * (pair[0] + pair[1]);
                    pair[0] = m;
                    pair[1] = m;
                    mono_peak = mono_peak.max(m.abs());
                }
                s.meters.master = [mono_peak, mono_peak];
            }
            if s.dim {
                buf.iter_mut().take(frames * 2).for_each(|v| *v *= 0.1);
            }
            if s.preview_muted {
                buf.iter_mut().take(frames * 2).for_each(|v| *v = 0.0);
                s.meters.master = [0.0, 0.0];
            }
        } else if let Some(mut trim) = s.trimmer_audio.clone().filter(|t| t.playing) {
            let sr = s.mixer.sr;
            if let Some(audio) = s.audio.get(&trim.media_id).cloned() {
                let spd = trim.effective_speed();
                let preview_gain = if s.preview_bus_gain.is_finite() {
                    s.preview_bus_gain.clamp(0.0, 4.0)
                } else {
                    1.0
                };
                let mut peak = [0.0_f32; 2];
                for (i, frame) in buf
                    .as_chunks_mut::<2>()
                    .0
                    .iter_mut()
                    .take(frames)
                    .enumerate()
                {
                    let offset = (i as f64 * spd).round() as i64;
                    let cur_sample = trim.pos.saturating_add(offset);
                    let sample_in_range = if let Some((start_s, end_s)) = trim.loop_range {
                        if end_s > start_s {
                            wrap_loop_pos(cur_sample, start_s, end_s)
                        } else {
                            cur_sample
                        }
                    } else {
                        cur_sample
                    };
                    if sample_in_range < 0 {
                        frame[0] = 0.0;
                        frame[1] = 0.0;
                        continue;
                    }
                    let t = Ticks::from_samples(sample_in_range, sr);
                    let (l, r) = audio.sample(t);
                    let (l, r) = (l * preview_gain, r * preview_gain);
                    frame[0] = l;
                    frame[1] = r;
                    peak[0] = peak[0].max(l.abs());
                    peak[1] = peak[1].max(r.abs());
                }
                let delta = (frames as f64 * spd).round() as i64;
                trim.pos = trim.pos.saturating_add(delta);
                if let Some((start_s, end_s)) = trim.loop_range {
                    if end_s > start_s && (trim.pos >= end_s || trim.pos < start_s) {
                        trim.pos = wrap_loop_pos(trim.pos, start_s, end_s);
                    }
                } else {
                    let audio_dur = audio.frames() as i64;
                    let dur_in_device_sr =
                        (audio_dur as f64 * sr as f64 / (audio.sample_rate.max(1) as f64)) as i64;
                    if spd >= 0.0 && trim.pos >= dur_in_device_sr {
                        trim.pos = dur_in_device_sr;
                        trim.playing = false;
                    } else if spd < 0.0 && trim.pos <= 0 {
                        trim.pos = 0;
                        trim.playing = false;
                    }
                }
                s.meters.master = peak;
                for v in s.meters.tracks.values_mut() {
                    *v = [0.0, 0.0];
                }
                for v in s.meters.buses.values_mut() {
                    *v = [0.0, 0.0];
                }
                s.loudness.push_interleaved(&buf[..frames * 2]);
                s.loudness_snapshot = s.loudness.snapshot();
                if s.mono_downmix {
                    let mut mono_peak = 0.0_f32;
                    for pair in buf.as_chunks_mut::<2>().0.iter_mut().take(frames) {
                        let m = 0.5 * (pair[0] + pair[1]);
                        pair[0] = m;
                        pair[1] = m;
                        mono_peak = mono_peak.max(m.abs());
                    }
                    s.meters.master = [mono_peak, mono_peak];
                }
                if s.dim {
                    buf.iter_mut().take(frames * 2).for_each(|v| *v *= 0.1);
                }
                if s.preview_muted {
                    buf.iter_mut().take(frames * 2).for_each(|v| *v = 0.0);
                    s.meters.master = [0.0, 0.0];
                }
                s.trimmer_audio = Some(trim);
            } else {
                buf.fill(0.0);
                s.meters.master = [0.0, 0.0];
            }
        } else {
            buf.fill(0.0);
            s.meters.master = [0.0, 0.0];
            for v in s.meters.tracks.values_mut() {
                *v = [0.0, 0.0];
            }
            for v in s.meters.buses.values_mut() {
                *v = [0.0, 0.0];
            }
        }
        if let Some((chime, pos)) = s.ui_chime.as_mut() {
            let avail = chime.len().saturating_sub(*pos).min(frames);
            for (dst, &[l, r]) in buf
                .as_chunks_mut::<2>()
                .0
                .iter_mut()
                .take(avail)
                .zip(chime.get(*pos..*pos + avail).unwrap_or(&[]))
            {
                dst[0] = (dst[0] + l).clamp(-1.0, 1.0);
                dst[1] = (dst[1] + r).clamp(-1.0, 1.0);
            }
            *pos = pos.saturating_add(avail);
            if *pos >= chime.len() {
                s.ui_chime = None;
            }
        }
        cursor_of(&s)
    }
}

/// Sintetiza em Rust puro o efeito sonoro estéreo de conclusão de renderização
/// (sem assets externos, com alocação limitada e proteção contra taxas hostis).
pub fn synthesize_render_chime(sample_rate: u32, success: bool) -> Vec<[f32; 2]> {
    let sr = if sample_rate == 0 {
        48_000
    } else {
        sample_rate.clamp(8_000, 192_000)
    };
    let sr_f = sr as f32;
    let total_secs = if success { 0.78_f32 } else { 0.52_f32 };
    let total_frames = ((total_secs * sr_f).round() as usize).clamp(1, 200_000);
    let mut out = vec![[0.0_f32; 2]; total_frames];

    // Notas: (início_s, duração_s, freq_hz, ganho, pan -1..1)
    let notes: &[(f32, f32, f32, f32, f32)] = if success {
        &[
            (0.00, 0.38, 523.25, 0.22, -0.18), // C5
            (0.09, 0.42, 659.25, 0.22, 0.08),  // E5
            (0.18, 0.48, 783.99, 0.23, -0.06), // G5
            (0.28, 0.50, 1046.50, 0.25, 0.14), // C6
        ]
    } else {
        &[
            (0.00, 0.26, 329.63, 0.24, -0.10), // E4
            (0.16, 0.34, 246.94, 0.24, 0.10),  // B3
        ]
    };

    let two_pi = std::f32::consts::TAU;
    for &(start_s, dur_s, freq, gain, pan) in notes {
        let start_i = ((start_s * sr_f) as usize).min(total_frames);
        let len_i = ((dur_s * sr_f) as usize).min(total_frames.saturating_sub(start_i));
        let pan_l = ((1.0 - pan) * 0.5).clamp(0.2, 0.8);
        let pan_r = ((1.0 + pan) * 0.5).clamp(0.2, 0.8);
        for i in 0..len_i {
            let t = i as f32 / sr_f;
            let attack = (t / 0.008).min(1.0);
            let decay = (-t * 6.5).exp();
            let env = attack * decay;
            // Fundamental + 2º e 3º harmônicos suaves (timbre de sino elétrico limpo)
            let wave = (two_pi * freq * t).sin()
                + 0.28 * (two_pi * freq * 2.0 * t).sin() * (-t * 10.0).exp()
                + 0.10 * (two_pi * freq * 3.0 * t).sin() * (-t * 15.0).exp();
            let sample = wave * env * gain;
            if let Some(frame) = out.get_mut(start_i + i) {
                frame[0] = (frame[0] + sample * pan_l).clamp(-0.95, 0.95);
                frame[1] = (frame[1] + sample * pan_r).clamp(-0.95, 0.95);
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Prévia de vídeo
// ---------------------------------------------------------------------------

/// Modo de comparação da Prévia de Vídeo em tela dividida (manual do VEGAS Pro 21, p. 203).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum PreviewSplitMode {
    #[default]
    Off,
    FxBypass,
    Clipboard,
}

impl PreviewSplitMode {
    pub const ALL: [PreviewSplitMode; 3] = [
        PreviewSplitMode::Off,
        PreviewSplitMode::FxBypass,
        PreviewSplitMode::Clipboard,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PreviewSplitMode::Off => "Normal",
            PreviewSplitMode::FxBypass => "Tela dividida: FX ignorados",
            PreviewSplitMode::Clipboard => "Tela dividida: Área de transferência",
        }
    }
}

/// Cache de quadros pré-renderizados em memória para Prévia Dinâmica em RAM (`Shift+B`, p. 207).
#[derive(Clone, Debug)]
pub struct RamPreviewCache {
    pub generation: u64,
    pub width: usize,
    pub height: usize,
    pub start: Ticks,
    pub end: Ticks,
    pub fps: FrameRate,
    pub frames: HashMap<i64, image::RgbaImage>,
    pub bytes_used: usize,
    pub max_bytes: usize,
}

impl Default for RamPreviewCache {
    fn default() -> Self {
        Self::new(256)
    }
}

impl RamPreviewCache {
    pub fn new(max_mb: usize) -> Self {
        let cap_mb = max_mb.clamp(32, 4096);
        Self {
            generation: 0,
            width: 0,
            height: 0,
            start: Ticks::ZERO,
            end: Ticks::ZERO,
            fps: FrameRate::FPS_29_97,
            frames: HashMap::new(),
            bytes_used: 0,
            max_bytes: cap_mb.saturating_mul(1024 * 1024),
        }
    }

    pub fn reset(
        &mut self,
        generation: u64,
        (width, height): (usize, usize),
        (start, end): (Ticks, Ticks),
        fps: FrameRate,
        max_mb: usize,
    ) {
        self.generation = generation;
        self.width = width;
        self.height = height;
        self.start = start;
        self.end = end;
        self.fps = fps;
        self.frames.clear();
        self.bytes_used = 0;
        self.max_bytes = max_mb.clamp(32, 4096).saturating_mul(1024 * 1024);
    }

    pub fn clear(&mut self) {
        self.frames.clear();
        self.bytes_used = 0;
        self.generation = 0;
    }

    pub fn insert_frame(&mut self, frame_idx: i64, img: image::RgbaImage) -> bool {
        let sz = img.as_raw().len();
        if self.bytes_used.saturating_add(sz) > self.max_bytes {
            return false;
        }
        if let Some(old) = self.frames.insert(frame_idx, img) {
            self.bytes_used = self.bytes_used.saturating_sub(old.as_raw().len());
        }
        self.bytes_used = self.bytes_used.saturating_add(sz);
        true
    }

    pub fn get(
        &self,
        generation: u64,
        frame_idx: i64,
        w: usize,
        h: usize,
    ) -> Option<&image::RgbaImage> {
        if self.generation != generation || self.width != w || self.height != h {
            return None;
        }
        self.frames.get(&frame_idx)
    }

    pub fn mb_used(&self) -> f32 {
        self.bytes_used as f32 / (1024.0 * 1024.0)
    }
}

pub struct PreviewRequest {
    pub project: Arc<Project>,
    pub t: Ticks,
    pub w: usize,
    pub h: usize,
    pub scopes: bool,
    pub scopes_config: Option<scopes::ScopeConfig>,
    pub prefer_proxy: bool,
    pub split_mode: PreviewSplitMode,
    pub mute_video: bool,
    /// Modo de edição expandido (prévia dupla A/B lado a lado): `(esq_id, esq_t, dir_id, dir_t)`.
    pub expanded_ab: Option<(Option<Id>, Ticks, Option<Id>, Ticks)>,
    /// Mídia do documento deste pedido (cada aba de projeto tem a sua; os
    /// ids de mídia de projetos diferentes podem coincidir). `None` usa a
    /// mídia dada em [`Preview::new`].
    pub media: Option<Arc<MediaCache>>,
}

pub struct PreviewResult {
    pub image: image::RgbaImage,
    pub split_alt: Option<image::RgbaImage>,
    pub scopes: Option<scopes::ScopeImages>,
    pub render_ms: f64,
    pub error: Option<String>,
    pub expanded_ab: Option<(image::RgbaImage, image::RgbaImage)>,
}

pub struct Preview {
    tx: Sender<PreviewRequest>,
    pub rx: Receiver<PreviewResult>,
    pub error: Option<String>,
}

fn error_image(w: usize, h: usize) -> image::RgbaImage {
    image::RgbaImage::from_pixel(
        w.max(1) as u32,
        h.max(1) as u32,
        image::Rgba([90, 0, 0, 255]),
    )
}

impl Preview {
    pub fn new(media: Arc<MediaCache>, notify: Box<dyn Fn() + Send + Sync>) -> Self {
        let (tx, rx_req) = channel::<PreviewRequest>();
        let (tx_res, rx) = channel::<PreviewResult>();
        let spawned = std::thread::Builder::new()
            .name("preview".into())
            .spawn(move || {
                while let Ok(mut req) = rx_req.recv() {
                    while let Ok(r) = rx_req.try_recv() {
                        req = r;
                    }
                    let media = req.media.clone().unwrap_or_else(|| media.clone());
                    let t0 = std::time::Instant::now();
                    // §0.6: uma falha ao renderizar um quadro vira um quadro de erro,
                    // e o worker continua vivo para os próximos pedidos.
                    let rendered = crate::util::guard("prévia de vídeo", || {
                        let f = if req.mute_video {
                            Frame::filled(req.w, req.h, [0.04, 0.04, 0.05, 1.0])
                        } else {
                            render_frame_with_opts(
                                &req.project,
                                &media,
                                req.t,
                                req.w,
                                req.h,
                                VideoRenderOpts {
                                    prefer_proxy: req.prefer_proxy,
                                    bypass_fx: false,
                                },
                            )
                        };
                        let split_alt =
                            if !req.mute_video && req.split_mode == PreviewSplitMode::FxBypass {
                                let raw_f = render_frame_with_opts(
                                    &req.project,
                                    &media,
                                    req.t,
                                    req.w,
                                    req.h,
                                    VideoRenderOpts {
                                        prefer_proxy: req.prefer_proxy,
                                        bypass_fx: true,
                                    },
                                );
                                Some(
                                    image::RgbaImage::from_raw(
                                        req.w as u32,
                                        req.h as u32,
                                        raw_f.to_rgba8(),
                                    )
                                    .unwrap_or_else(|| error_image(req.w, req.h)),
                                )
                            } else {
                                None
                            };
                        let sc = if req.scopes {
                            static DEF_CFG: std::sync::OnceLock<scopes::ScopeConfig> =
                                std::sync::OnceLock::new();
                            let default_cfg = DEF_CFG.get_or_init(scopes::ScopeConfig::default);
                            let cfg = req.scopes_config.as_ref().unwrap_or(default_cfg);
                            Some(scopes::compute_with_config(&f, cfg))
                        } else {
                            None
                        };
                        let ab = req.expanded_ab.map(|(lid, lt, rid, rt)| {
                            let hw = (req.w / 2).max(1);
                            let hh = req.h.max(1);
                            let render_side = |ev_id: Option<Id>, st: Ticks| {
                                if let Some(id) = ev_id {
                                    let fr = render_event_still(
                                        &req.project,
                                        &media,
                                        id,
                                        st,
                                        hw,
                                        hh,
                                        req.prefer_proxy,
                                    );
                                    image::RgbaImage::from_raw(hw as u32, hh as u32, fr.to_rgba8())
                                        .unwrap_or_else(|| error_image(hw, hh))
                                } else {
                                    image::RgbaImage::from_pixel(
                                        hw as u32,
                                        hh as u32,
                                        image::Rgba([14, 16, 20, 255]),
                                    )
                                }
                            };
                            (render_side(lid, lt), render_side(rid, rt))
                        });
                        let rgba = {
                            let vt = req.project.settings.view_transform;
                            let cs = req.project.settings.color_space;
                            if vt != crate::color::ViewTransform::Off {
                                let mut disp_f = f.clone();
                                for p in &mut disp_f.px {
                                    let rgb = [p[0], p[1], p[2]];
                                    let transformed = vt.apply(cs, rgb);
                                    p[0] = transformed[0];
                                    p[1] = transformed[1];
                                    p[2] = transformed[2];
                                }
                                disp_f.to_rgba8()
                            } else {
                                f.to_rgba8()
                            }
                        };
                        let img = image::RgbaImage::from_raw(req.w as u32, req.h as u32, rgba)
                            .unwrap_or_else(|| error_image(req.w, req.h));
                        (img, split_alt, sc, ab)
                    });
                    let (image, split_alt, sc, ab, error) = match rendered {
                        Ok((img, split_alt, sc, ab)) => (img, split_alt, sc, ab, None),
                        Err(e) => {
                            let fallback = crate::util::guard("imagem de erro da prévia", || {
                                error_image(req.w, req.h)
                            })
                            .unwrap_or_else(|_| image::RgbaImage::new(2, 2));
                            (fallback, None, None, None, Some(e))
                        }
                    };
                    if tx_res
                        .send(PreviewResult {
                            image,
                            split_alt,
                            scopes: sc,
                            render_ms: t0.elapsed().as_secs_f64() * 1000.0,
                            error,
                            expanded_ab: ab,
                        })
                        .is_err()
                    {
                        break;
                    }
                    let _ = crate::util::guard("notificação da prévia", &notify);
                }
            });
        let error = spawned
            .err()
            .map(|e| format!("não foi possível iniciar a prévia: {e}"));
        Preview { tx, rx, error }
    }

    pub fn request(&self, r: PreviewRequest) {
        let _ = self.tx.send(r);
    }
}

// ---------------------------------------------------------------------------
// Gravação de áudio nas trilhas armadas (manual do VEGAS Pro 21, p. 821)
// ---------------------------------------------------------------------------

struct RecorderInner {
    path: PathBuf,
    target_tracks: Vec<Id>,
    start_cursor: Ticks,
    sample_rate: u32,
    error: Option<String>,
}

/// O que o callback de entrada toca (#240): só a fila e contadores atômicos,
/// sem trava e sem disco; a thread de gravação escreve o WAV.
struct RecCapture {
    ring: AudioRing,
    /// Quadros capturados (o que a interface mostra durante a gravação).
    captured: AtomicU64,
    /// Quadros perdidos porque a fila encheu (disco lento demais).
    dropped: AtomicU64,
    /// Picos `[L, R]` como bits de `f32` não negativo (a ordem dos bits é a
    /// ordem dos valores, então `fetch_max` funciona).
    peak: [AtomicU32; 2],
    stop: AtomicBool,
    /// Forma de onda da tomada: um pico (|L|, |R| juntos) a cada 1/100 s,
    /// escrito pela thread de gravação para a timeline desenhar ao vivo.
    wave: Mutex<Vec<f32>>,
}

/// Picos da forma de onda ao vivo por segundo.
pub const REC_WAVE_PER_SEC: u32 = 100;

impl RecCapture {
    fn new(sample_rate: u32) -> Self {
        Self {
            // 2 s de folga para o disco
            ring: AudioRing::new(sample_rate as usize * 2 * 2),
            captured: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            peak: [AtomicU32::new(0), AtomicU32::new(0)],
            stop: AtomicBool::new(false),
            wave: Mutex::new(Vec::new()),
        }
    }
}

/// Thread de gravação: tira da fila e escreve no WAV até pedirem para parar e
/// a fila esvaziar. Devolve o gravador e os quadros escritos.
fn spawn_rec_writer(
    cap: Arc<RecCapture>,
    inner: Arc<Mutex<RecorderInner>>,
    mut writer: WavWriter,
) -> std::io::Result<std::thread::JoinHandle<(WavWriter, u64)>> {
    std::thread::Builder::new()
        .name("audio-gravacao".into())
        .spawn(move || {
            let mut buf = vec![0f32; 8192];
            let mut epoch = 0;
            let mut written = 0u64;
            let mut failed = false;
            let sr = crate::util::lock(&inner).sample_rate;
            let bucket = (sr / REC_WAVE_PER_SEC).max(1) as usize;
            let (mut in_bucket, mut bucket_peak) = (0usize, 0f32);
            loop {
                let n = cap.ring.pop(&mut buf, &mut epoch) & !1;
                if n == 0 {
                    if cap.stop.load(Ordering::Acquire) && cap.ring.len() == 0 {
                        break;
                    }
                    std::thread::park_timeout(std::time::Duration::from_millis(5));
                    continue;
                }
                let mut done = Vec::new();
                for fr in buf[..n].as_chunks::<2>().0 {
                    bucket_peak = bucket_peak.max(fr[0].abs()).max(fr[1].abs());
                    in_bucket += 1;
                    if in_bucket == bucket {
                        done.push(bucket_peak);
                        (in_bucket, bucket_peak) = (0, 0.0);
                    }
                }
                if !done.is_empty() {
                    crate::util::lock(&cap.wave).extend(done);
                }
                if failed {
                    continue;
                }
                if let Err(e) = writer.write(&buf[..n]) {
                    crate::util::lock(&inner).error = Some(format!("Falha ao gravar WAV: {e}"));
                    failed = true;
                } else {
                    written = written.saturating_add((n / 2) as u64);
                }
            }
            (writer, written)
        })
}

/// Resultado final de uma tomada de gravação em arquivo WAV.
#[derive(Clone, Debug)]
pub struct RecordedClip {
    pub path: PathBuf,
    pub start_cursor: Ticks,
    pub sample_rate: u32,
    pub frames_written: u64,
    pub target_tracks: Vec<Id>,
}

/// Gravador de áudio via `cpal` (entrada padrão do SO) gravando em WAV estéreo
/// PCM 16 bits sob proteção contra pânicos em callbacks (§0.6).
pub struct AudioRecorder {
    _stream: Option<cpal::Stream>,
    inner: Arc<Mutex<RecorderInner>>,
    cap: Arc<RecCapture>,
    writer: Option<std::thread::JoinHandle<(WavWriter, u64)>>,
    pub sample_rate: u32,
    pub channels: u16,
    pub device_name: String,
}

impl AudioRecorder {
    /// Inicia captura do dispositivo de entrada padrão gravando em `out_path`.
    pub fn start(
        target_tracks: Vec<Id>,
        start_cursor: Ticks,
        out_path: PathBuf,
        preferred_input: &str,
    ) -> Result<Self, String> {
        if target_tracks.is_empty() {
            return Err("Nenhuma faixa de áudio armada para gravação.".into());
        }
        ensure_audio_com_keeper();
        let host = cpal::default_host();
        // entrada que sumiu (microfone desconectado): grava pela padrão
        let (device, _) = pick_device(
            device_list(host.input_devices()),
            host.default_input_device(),
            preferred_input,
        );
        let device = device.ok_or_else(|| {
            "Nenhum dispositivo de entrada de áudio (microfone) encontrado.".to_string()
        })?;
        let device_name = device.name().unwrap_or_else(|_| "Entrada de áudio".into());
        let supported = device.default_input_config().map_err(|e| {
            format!("Não foi possível consultar o formato da entrada de áudio: {e}")
        })?;
        let sr = supported.sample_rate().0.clamp(8_000, 192_000);
        let ch = supported.channels().max(1);
        let sample_format = supported.sample_format();
        let cfg = supported.config();

        if let Some(parent) = out_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let writer = WavWriter::create(&out_path, sr, WavBits::Pcm16)
            .map_err(|e| format!("Não foi possível criar WAV de gravação: {e}"))?;
        let inner = Arc::new(Mutex::new(RecorderInner {
            path: out_path,
            target_tracks,
            start_cursor,
            sample_rate: sr,
            error: None,
        }));
        let cap = Arc::new(RecCapture::new(sr));
        let writer = spawn_rec_writer(cap.clone(), inner.clone(), writer)
            .map_err(|e| format!("Não foi possível iniciar a gravação: {e}"))?;

        let err_state = inner.clone();
        let err_fn = move |e: cpal::StreamError| {
            let _ = crate::util::catch_isolated(|| {
                let mut st = crate::util::lock(&err_state);
                st.error = Some(format!("Erro de gravação de áudio: {e}"));
            });
        };
        let state = cap.clone();
        let stream = match sample_format {
            cpal::SampleFormat::F32 => device.build_input_stream(
                &cfg,
                move |data: &[f32], _| Self::push_typed(&state, data, ch as usize, |x| x),
                err_fn,
                None,
            ),
            cpal::SampleFormat::I16 => device.build_input_stream(
                &cfg,
                move |data: &[i16], _| {
                    Self::push_typed(&state, data, ch as usize, |x| f32::from(x) / 32768.0)
                },
                err_fn,
                None,
            ),
            cpal::SampleFormat::U16 => device.build_input_stream(
                &cfg,
                move |data: &[u16], _| {
                    Self::push_typed(&state, data, ch as usize, |x| {
                        (f32::from(x) - 32768.0) / 32768.0
                    })
                },
                err_fn,
                None,
            ),
            other => {
                return Err(format!(
                    "Formato de amostra de entrada não suportado: {other:?}"
                ));
            }
        }
        .map_err(|e| format!("Não foi possível abrir o fluxo de gravação: {e}"))?;

        stream
            .play()
            .map_err(|e| format!("Não foi possível iniciar a captura de áudio: {e}"))?;

        Ok(Self {
            _stream: Some(stream),
            inner,
            cap,
            writer: Some(writer),
            sample_rate: sr,
            channels: ch,
            device_name,
        })
    }

    /// Inicia um gravador sintético sem dispositivo físico (para testes determinísticos em CI).
    pub fn start_synthetic(
        target_tracks: Vec<Id>,
        start_cursor: Ticks,
        out_path: PathBuf,
        sample_rate: u32,
    ) -> Result<Self, String> {
        if target_tracks.is_empty() {
            return Err("Nenhuma faixa de áudio armada para gravação.".into());
        }
        let sr = sample_rate.clamp(8_000, 192_000);
        if let Some(parent) = out_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let writer = WavWriter::create(&out_path, sr, WavBits::Pcm16)
            .map_err(|e| format!("Não foi possível criar WAV sintético: {e}"))?;
        let inner = Arc::new(Mutex::new(RecorderInner {
            path: out_path,
            target_tracks,
            start_cursor,
            sample_rate: sr,
            error: None,
        }));
        let cap = Arc::new(RecCapture::new(sr));
        let writer = spawn_rec_writer(cap.clone(), inner.clone(), writer)
            .map_err(|e| format!("Não foi possível iniciar a gravação: {e}"))?;
        Ok(Self {
            _stream: None,
            inner,
            cap,
            writer: Some(writer),
            sample_rate: sr,
            channels: 2,
            device_name: "Entrada sintética".into(),
        })
    }

    /// Callback de entrada: converte para estéreo e põe na fila. Sem trava,
    /// sem disco e sem alocar (#240).
    fn push_typed<T: Copy>(cap: &RecCapture, data: &[T], channels: usize, conv: impl Fn(T) -> f32) {
        let ch = channels.max(1);
        let clean = |v: f32| {
            if v.is_finite() {
                v.clamp(-1.0, 1.0)
            } else {
                0.0
            }
        };
        let mut pk = [0.0f32; 2];
        let mut frames = 0u64;
        let mut lost = 0u64;
        for f in data.chunks_exact(ch) {
            let l = clean(conv(f[0]));
            let r = f.get(1).map_or(l, |&x| clean(conv(x)));
            pk[0] = pk[0].max(l.abs());
            pk[1] = pk[1].max(r.abs());
            if cap.ring.push(&[l, r]) == 2 {
                frames += 1;
            } else {
                lost += 1;
            }
        }
        cap.captured.fetch_add(frames, Ordering::Relaxed);
        if lost > 0 {
            cap.dropped.fetch_add(lost, Ordering::Relaxed);
        }
        for (slot, v) in cap.peak.iter().zip(pk) {
            slot.fetch_max(v.to_bits(), Ordering::Relaxed);
        }
    }

    /// Alimenta quadros estéreo diretamente (para captura sintética ou ponte externa).
    pub fn push_stereo(&self, stereo: &[f32]) {
        Self::push_typed(&self.cap, stereo, 2, |x| x);
    }

    /// Lê e atenua suavemente os picos de entrada `[L, R]` (`0.0..=1.0`).
    pub fn take_peaks(&self) -> [f32; 2] {
        // lê e atenua no mesmo passo: um pico novo do callback não se perde
        [0, 1].map(|i| {
            let slot = &self.cap.peak[i];
            let mut old = slot.load(Ordering::Relaxed);
            loop {
                let half = (f32::from_bits(old) * 0.5).to_bits();
                match slot.compare_exchange_weak(old, half, Ordering::Relaxed, Ordering::Relaxed) {
                    Ok(_) => break f32::from_bits(old),
                    Err(now) => old = now,
                }
            }
        })
    }

    /// Onde a tomada começa na timeline.
    pub fn start_cursor(&self) -> Ticks {
        crate::util::lock(&self.inner).start_cursor
    }

    /// Picos da forma de onda gravada até agora, `REC_WAVE_PER_SEC` por segundo
    /// (só a fatia `range`, para a interface não copiar a tomada inteira).
    pub fn waveform(&self, range: std::ops::Range<usize>) -> Vec<f32> {
        let w = crate::util::lock(&self.cap.wave);
        let end = range.end.min(w.len());
        w.get(range.start.min(end)..end).unwrap_or(&[]).to_vec()
    }

    /// Quantos quadros de áudio já foram gravados e qual a duração aproximada.
    pub fn frames_written(&self) -> u64 {
        self.cap.captured.load(Ordering::Relaxed)
    }

    pub fn last_error(&self) -> Option<String> {
        crate::util::lock(&self.inner).error.clone()
    }

    /// Encerra a captura, finaliza o cabeçalho RIFF/WAV e retorna os metadados do clipe.
    pub fn stop(mut self) -> Result<RecordedClip, String> {
        self._stream = None;
        self.cap.stop.store(true, Ordering::Release);
        let mut frames_written = 0;
        if let Some(h) = self.writer.take() {
            h.thread().unpark();
            let (w, n) = h
                .join()
                .map_err(|_| "a gravação parou com um erro interno".to_string())?;
            frames_written = n;
            w.finish()
                .map_err(|e| format!("Falha ao finalizar arquivo WAV gravado: {e}"))?;
        }
        let lost = self.cap.dropped.load(Ordering::Relaxed);
        if lost > 0 {
            crate::util::log_warn(&format!(
                "gravação: {lost} quadros perdidos (o disco não acompanhou a entrada)"
            ));
        }
        let st = crate::util::lock(&self.inner);
        if let Some(e) = &st.error {
            return Err(e.clone());
        }
        Ok(RecordedClip {
            path: st.path.clone(),
            start_cursor: st.start_cursor,
            sample_rate: st.sample_rate,
            frames_written,
            target_tracks: st.target_tracks.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Regressão: criar a saída de áudio em threads que terminam não pode
    /// derrubar o processo. Sem a thread guardiã, num Windows sem placa de som
    /// (runner da CI), a segunda criação caía em `STATUS_ACCESS_VIOLATION`.
    #[test]
    fn audio_out_survives_creator_threads_exiting() {
        for i in 0..4 {
            let h = std::thread::spawn(|| {
                let a = AudioOut::new(Arc::new(Project::new_default()));
                a.has_device()
            });
            assert!(h.join().is_ok(), "criação {i} falhou");
        }
    }

    #[test]
    fn gravador_sintetico_gera_wav_pcm16_legivel_e_sem_faixas_falha_limpo() {
        let empty = AudioRecorder::start_synthetic(
            vec![],
            Ticks::ZERO,
            std::env::temp_dir().join("neoveg_rec_empty.wav"),
            48000,
        );
        assert!(empty.is_err());

        let out_wav = std::env::temp_dir().join(format!("neoveg_rec_{}.wav", std::process::id()));
        let rec = AudioRecorder::start_synthetic(
            vec![42],
            Ticks::from_secs_i64(2),
            out_wav.clone(),
            48000,
        )
        .expect("inicia gravador sintético");
        let mut stereo = Vec::with_capacity(4800 * 2);
        for i in 0..4800usize {
            let v = (2.0 * std::f32::consts::PI * 440.0 * (i as f32 / 48000.0)).sin() * 0.5;
            stereo.push(v);
            stereo.push(-v);
        }
        rec.push_stereo(&stereo);
        rec.push_stereo(&[f32::NAN, f32::INFINITY, -f32::INFINITY, 2.0]);
        assert!(rec.frames_written() >= 4802);
        let pk = rec.take_peaks();
        assert!(pk[0] > 0.4 && pk[0] <= 1.0);
        let clip = rec.stop().expect("fecha wav");
        assert_eq!(clip.start_cursor, Ticks::from_secs_i64(2));
        let bytes = std::fs::read(&clip.path).expect("lê wav");
        let decoded = crate::media::wav::decode(&bytes, 1_000_000).expect("decodifica wav gravado");
        assert_eq!(decoded.sample_rate, 48000);
        assert_eq!(decoded.samples.len() / 2, clip.frames_written as usize);
        assert!(decoded.samples.iter().all(|s| s.is_finite()));
        let _ = std::fs::remove_file(&clip.path);
    }

    /// Forma de onda ao vivo da gravação: um pico a cada 1/100 s, na ordem,
    /// com o valor do trecho; a fatia pedida fora do fim não falha.
    #[test]
    fn gravador_monta_a_forma_de_onda_ao_vivo() {
        let out_wav =
            std::env::temp_dir().join(format!("neoveg_rec_wave_{}.wav", std::process::id()));
        let rec = AudioRecorder::start_synthetic(vec![1], Ticks::ZERO, out_wav, 48_000)
            .expect("gravador");
        // 0,1 s em 0,25 e 0,1 s em 0,75
        rec.push_stereo(&[0.25; 4800 * 2]);
        rec.push_stereo(&[-0.75; 4800 * 2]);
        let t0 = std::time::Instant::now();
        while rec.waveform(0..100).len() < 20 && t0.elapsed().as_secs() < 5 {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let w = rec.waveform(0..100);
        assert_eq!(w.len(), 20, "100 picos por segundo");
        assert!(w[..10].iter().all(|v| (*v - 0.25).abs() < 1e-6));
        assert!(w[10..].iter().all(|v| (*v - 0.75).abs() < 1e-6));
        assert_eq!(rec.waveform(15..18).len(), 3);
        assert!(rec.waveform(500..900).is_empty());
        let clip = rec.stop().expect("fecha");
        let _ = std::fs::remove_file(&clip.path);
    }

    #[test]
    fn ram_preview_cache_respeita_orcamento_e_geracao() {
        let mut cache = RamPreviewCache::new(32);
        cache.reset(
            7,
            (64, 64),
            (Ticks::ZERO, Ticks::from_secs_i64(2)),
            FrameRate::FPS_30,
            32,
        );
        cache.max_bytes = 32 * 1024; // 32 KiB para teste determinístico (§0.4)
        let f = image::RgbaImage::from_pixel(64, 64, image::Rgba([10, 20, 30, 255]));
        // 64*64*4 = 16 KiB: cabem 2 quadros e o 3º é recusado sem pânico
        assert!(cache.insert_frame(0, f.clone()));
        assert!(cache.insert_frame(1, f.clone()));
        assert!(!cache.insert_frame(2, f));
        assert!(cache.get(7, 0, 64, 64).is_some());
        assert!(cache.get(8, 0, 64, 64).is_none());
        assert!(cache.get(7, 0, 32, 32).is_none());
    }

    #[test]
    fn trimmer_audio_mixa_corretamente_e_avanca_em_loop_e_parada() {
        let p = Arc::new(Project::new_default());
        let shared = Arc::new(Mutex::new(Shared {
            project: p,
            audio: HashMap::new(),
            playing: false,
            pos: 0,
            loop_range: None,
            mixer: Mixer::new(48000),
            varispeed: TransportVarispeed::new(),
            meters: Meters::default(),
            loudness: LoudnessAnalyzer::new(48000),
            loudness_snapshot: LoudnessSnapshot::default(),
            speed: 1.0,
            frac: 0.0,
            dim: false,
            mono_downmix: false,
            preview_muted: false,
            preview_bus_gain: 1.0,
            error: None,
            trimmer_audio: None,
            ui_chime: None,
        }));

        let mid = 1001;
        let mut audio_data = Vec::with_capacity(4800 * 2);
        for _ in 0..4800 {
            audio_data.push(0.5);
            audio_data.push(-0.5);
        }
        let adata = Arc::new(crate::media::AudioData::from_stereo(48000, audio_data));
        {
            let mut s = crate::util::lock(&shared);
            s.audio.insert(mid, adata);
            s.trimmer_audio = Some(TrimmerAudioPlayback {
                media_id: mid,
                pos: 0,
                loop_range: Some((0, 2400)),
                playing: true,
                speed: 1.0,
            });
        }

        let mut buf = vec![0.0_f32; 256 * 2];
        mix_into(&mut buf, 256, &shared);

        assert_eq!(buf[0], 0.5);
        assert_eq!(buf[1], -0.5);

        let s = crate::util::lock(&shared);
        assert!(s.meters.master[0] > 0.4);
        assert_eq!(s.trimmer_audio.as_ref().map(|t| t.pos), Some(256));
        drop(s);

        // Shuttle 2x avança 512 amostras em 256 quadros
        {
            let mut s = crate::util::lock(&shared);
            if let Some(ref mut t) = s.trimmer_audio {
                t.speed = 2.0;
                t.loop_range = None;
            }
        }
        mix_into(&mut buf, 256, &shared);
        let s = crate::util::lock(&shared);
        assert_eq!(s.trimmer_audio.as_ref().map(|t| t.pos), Some(768));
        drop(s);

        // Shuttle reverso -2x recua até parar em 0 sem loop
        {
            let mut s = crate::util::lock(&shared);
            if let Some(ref mut t) = s.trimmer_audio {
                t.pos = 200;
                t.speed = -2.0;
                t.playing = true;
            }
        }
        mix_into(&mut buf, 256, &shared);
        let s = crate::util::lock(&shared);
        assert_eq!(
            s.trimmer_audio.as_ref().map(|t| (t.pos, t.playing)),
            Some((0, false))
        );
    }

    /// Fila entre a mixagem e o callback (#240): mantém a ordem, enche e
    /// esvazia nos limites, e o descarte (parar, saltar) some com o que estava
    /// na fila, mas não com o que entra depois.
    #[test]
    fn fila_de_audio_ordem_limites_e_descarte() {
        let ring = AudioRing::new(8);
        let mut epoch = 0;
        let mut out = [0f32; 8];
        assert_eq!(ring.pop(&mut out, &mut epoch), 0, "vazia");
        assert_eq!(ring.push(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]), 6);
        assert_eq!(ring.push(&[7.0, 8.0, 9.0, 10.0]), 2, "cheia: só cabem 2");
        assert_eq!(ring.len(), 8);
        assert_eq!(ring.pop(&mut out[..3], &mut epoch), 3);
        assert_eq!(&out[..3], &[1.0, 2.0, 3.0]);
        // dá a volta no fim do buffer
        assert_eq!(ring.push(&[9.0, 10.0, 11.0]), 3);
        assert_eq!(ring.pop(&mut out, &mut epoch), 8);
        assert_eq!(out, [4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0]);

        ring.push(&[20.0, 21.0, 22.0]);
        ring.flush();
        assert_eq!(ring.len(), 0, "o descarte esvazia");
        ring.push(&[30.0, 31.0]);
        assert_eq!(ring.pop(&mut out, &mut epoch), 2);
        assert_eq!(&out[..2], &[30.0, 31.0], "o que veio depois toca");
    }

    /// Produtor e consumidor em threads diferentes: nenhuma amostra trocada,
    /// repetida ou perdida.
    #[test]
    fn fila_de_audio_entre_threads_entrega_tudo_em_ordem() {
        let ring = Arc::new(AudioRing::new(64));
        const N: u32 = 200_000;
        let prod = {
            let ring = ring.clone();
            std::thread::spawn(move || {
                let mut next = 0u32;
                while next < N {
                    let block: Vec<f32> = (next..(next + 7).min(N)).map(|v| v as f32).collect();
                    let n = ring.push(&block);
                    next += n as u32;
                    if n == 0 {
                        std::thread::yield_now();
                    }
                }
            })
        };
        let mut epoch = 0;
        let mut expect = 0u32;
        let mut out = [0f32; 13];
        while expect < N {
            let n = ring.pop(&mut out, &mut epoch);
            for v in &out[..n] {
                assert_eq!(*v, expect as f32);
                expect += 1;
            }
            if n == 0 {
                std::thread::yield_now();
            }
        }
        prod.join().unwrap();
    }

    /// O relógio da interface é o que se ouve: com a fila cheia, a posição
    /// ouvida fica atrás da posição mixada; parado, as duas são iguais.
    #[test]
    fn posicao_ouvida_desconta_a_fila() {
        let mut out = AudioOut::new(Arc::new(Project::new_default()));
        let ring = Arc::new(AudioRing::new(4096));
        ring.push(&[0.0; 2048]);
        out.mixer_thread = Some(MixerThread {
            ring,
            stop: Arc::new(AtomicBool::new(false)),
            handle: None,
        });
        let mut s = crate::util::lock(&out.shared);
        s.pos = 10_000;
        s.playing = true;
        s.speed = 1.0;
        assert_eq!(out.heard_pos(&s), 10_000 - 1024);
        s.speed = 2.0;
        assert_eq!(out.heard_pos(&s), 10_000 - 2048);
        s.playing = false;
        assert_eq!(out.heard_pos(&s), 10_000);
    }

    /// A thread de mixagem enche a fila enquanto toca e descarta o que estava
    /// nela quando a interface para; o callback não toca mais nada.
    #[test]
    fn thread_de_mixagem_enche_a_fila_e_descarta_ao_parar() {
        let out = AudioOut::new(Arc::new(Project::new_default()));
        let shared = out.shared.clone();
        drop(out);
        let mid = 77;
        {
            let mut s = crate::util::lock(&shared);
            s.audio.insert(
                mid,
                Arc::new(crate::media::AudioData::from_stereo(
                    48_000,
                    vec![0.5; 48_000 * 2],
                )),
            );
            s.trimmer_audio = Some(TrimmerAudioPlayback {
                media_id: mid,
                pos: 0,
                loop_range: Some((0, 24_000)),
                playing: true,
                speed: 1.0,
            });
        }
        let ring = Arc::new(AudioRing::new(RING_FRAMES * 2));
        let mt = MixerThread::spawn(shared.clone(), ring.clone()).unwrap();
        let t0 = std::time::Instant::now();
        while ring.len() < TARGET_FRAMES * 2 && t0.elapsed().as_secs() < 5 {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(
            ring.len() >= TARGET_FRAMES * 2,
            "a mixagem não encheu a fila"
        );
        assert!(
            ring.len() <= (TARGET_FRAMES + BLOCK_FRAMES) * 2,
            "passou do alvo"
        );
        let mut epoch = 0;
        let mut out = [0f32; 64];
        assert_eq!(ring.pop(&mut out, &mut epoch), 64);
        assert!(out.iter().all(|v| (*v - 0.5).abs() < 1e-6));

        if let Some(t) = crate::util::lock(&shared).trimmer_audio.as_mut() {
            t.playing = false;
        }
        let t0 = std::time::Instant::now();
        while ring.len() > 0 && t0.elapsed().as_secs() < 5 {
            mt.wake().unpark();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(ring.pop(&mut out, &mut epoch), 0, "parado: nada mais toca");
        drop(mt);
    }

    #[test]
    fn sanitizacao_de_amostras_e_loop_extremo_nao_entram_em_panico() {
        assert_eq!(sanitize_audio_sample(f32::NAN), 0.0);
        assert_eq!(sanitize_audio_sample(f32::INFINITY), 0.0);
        assert_eq!(sanitize_audio_sample(f32::NEG_INFINITY), 0.0);
        assert_eq!(sanitize_audio_sample(2.5), 1.0);
        assert_eq!(sanitize_audio_sample(-2.5), -1.0);

        // Antes, `(end_s - start_s)` entrava em overflow de `i64`
        let wrapped = wrap_loop_pos(i64::MAX, -100, i64::MAX - 10);
        assert!((-100..i64::MAX - 10).contains(&wrapped));
        assert_eq!(wrap_loop_pos(50, 10, 10), 50);
    }

    #[test]
    fn efeito_sonoro_de_fim_de_render_sintetiza_estereo_valido_e_resiste_a_taxa_hostil() {
        let ok = synthesize_render_chime(48_000, true);
        let err = synthesize_render_chime(48_000, false);
        assert!(ok.len() > 20_000 && ok.len() <= 200_000);
        assert!(err.len() > 10_000 && err.len() <= 200_000);
        assert_ne!(ok.len(), err.len());
        let ok_peak = ok
            .iter()
            .flat_map(|s| s.iter().copied())
            .fold(0.0_f32, |m, v| {
                assert!(v.is_finite() && (-1.0..=1.0).contains(&v));
                m.max(v.abs())
            });
        let err_peak = err
            .iter()
            .flat_map(|s| s.iter().copied())
            .fold(0.0_f32, |m, v| {
                assert!(v.is_finite() && (-1.0..=1.0).contains(&v));
                m.max(v.abs())
            });
        assert!(ok_peak > 0.05, "som de sucesso deve ter energia audível");
        assert!(err_peak > 0.05, "som de erro deve ter energia audível");

        // Taxas hostis (0 e u32::MAX) nunca entram em pânico e ficam limitadas
        assert!(!synthesize_render_chime(0, true).is_empty());
        assert!(synthesize_render_chime(u32::MAX, true).len() <= 200_000);
    }
}
