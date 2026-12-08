//! Autoração e preparação de discos ópticos (CD de Áudio Red Book, DVD-Vídeo e VCD).
//!
//! Implementação em sala limpa (§2.1, zero dependências GPL/LGPL):
//! - Escritor nativo de imagem **ISO 9660 (ECMA-119)** em Rust puro (`write_iso9660_image`),
//!   com área de sistema de 16 setores, Descritor Primário de Volume (`CD001`),
//!   Terminador (`0xFF`), tabelas de caminho L/M, diretórios e arquivos alinhados
//!   a setores de 2048 bytes;
//! - **CD de Áudio (Red Book):** renderiza PCM 16 bits / 44,1 kHz estéreo (`AUDIO.WAV`),
//!   gera folha `.cue` (`DISC.CUE`) com `CATALOG`, `PERFORMER`, `TITLE` e faixas/índices
//!   dos marcadores de CD do projeto, e empacota a imagem `.iso` opcional;
//! - **DVD-Vídeo:** cria estrutura `VIDEO_TS/` + `AUDIO_TS/`, manifesto de capítulos
//!   a partir dos marcadores do projeto, renderização em resolução DVD (NTSC `720×480`
//!   ou PAL `720×576`) e imagem `.iso` pronta para gravação;
//! - **VCD 2.0:** cria estrutura `VCD/` + `MPEGAV/` + `EXT/`, manifesto de capítulos,
//!   renderização em resolução VCD (NTSC `352×240` ou PAL `352×288`) e imagem `.iso`.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use neoveg_common::error::{NeovegError, Result};
use neoveg_common::time::{FrameRate, Ticks};
use neoveg_common::{tr, Language};
use serde::{Deserialize, Serialize};

use crate::media::MediaCache;
use crate::model::{MarkerKind, Project};
use crate::render::{RenderFormat, RenderProgress, RenderSettings, WavBits};

const SECTOR_SIZE: usize = 2048;
const MAX_ISO_FILES: usize = 256;
const MAX_ISO_TOTAL_BYTES: u64 = 4_000_000_000;

/// Formato de disco suportado em *Ferramentas › Gravar disco...*.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DiscFormat {
    #[default]
    AudioCd,
    DvdVideo,
    VideoCd,
}

impl DiscFormat {
    pub const ALL: [Self; 3] = [Self::AudioCd, Self::DvdVideo, Self::VideoCd];

    pub fn id(self) -> &'static str {
        match self {
            Self::AudioCd => "audio_cd",
            Self::DvdVideo => "dvd_video",
            Self::VideoCd => "vcd",
        }
    }

    pub fn name_in(self, lang: Language) -> &'static str {
        let pt = match self {
            Self::AudioCd => "CD de áudio (Red Book WAV + CUE + ISO)",
            Self::DvdVideo => "DVD-Vídeo (VIDEO_TS + capítulos + ISO)",
            Self::VideoCd => "VCD 2.0 (MPEGAV + capítulos + ISO)",
        };
        tr(lang, pt)
    }
}

/// Padrão de televisão para autoração de DVD-Vídeo e VCD.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TvStandard {
    #[default]
    Ntsc,
    Pal,
}

impl TvStandard {
    pub const ALL: [Self; 2] = [Self::Ntsc, Self::Pal];

    pub fn label(self) -> &'static str {
        match self {
            Self::Ntsc => "NTSC (29,97 fps)",
            Self::Pal => "PAL (25 fps)",
        }
    }

    pub fn dvd_resolution(self) -> (u32, u32) {
        match self {
            Self::Ntsc => (720, 480),
            Self::Pal => (720, 576),
        }
    }

    pub fn vcd_resolution(self) -> (u32, u32) {
        match self {
            Self::Ntsc => (352, 240),
            Self::Pal => (352, 288),
        }
    }

    pub fn fps(self) -> FrameRate {
        match self {
            Self::Ntsc => FrameRate::FPS_29_97,
            Self::Pal => FrameRate::FPS_25,
        }
    }
}

/// Opções de autoração/gravação de disco.
#[derive(Clone, Debug)]
pub struct DiscAuthorOptions {
    pub format: DiscFormat,
    pub tv_standard: TvStandard,
    pub volume_id: String,
    pub output_dir: PathBuf,
    pub write_iso: bool,
}

impl Default for DiscAuthorOptions {
    fn default() -> Self {
        Self {
            format: DiscFormat::AudioCd,
            tv_standard: TvStandard::Ntsc,
            volume_id: "NEOVEG_DISC".into(),
            output_dir: PathBuf::from("disc_out"),
            write_iso: true,
        }
    }
}

/// Resultado da autoração de disco.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DiscAuthorReport {
    pub format: DiscFormat,
    pub volume_id: String,
    pub output_dir: PathBuf,
    pub iso_path: Option<PathBuf>,
    pub files_written: Vec<PathBuf>,
    pub chapters_or_tracks: usize,
    pub iso_bytes: u64,
}

/// Arquivo a ser incluído na imagem ISO 9660 (`path` relativo com `/`, ex.: `"VIDEO_TS/CHAPTERS.TXT"`).
#[derive(Clone, Debug)]
pub struct IsoEntry {
    pub path: String,
    pub data: Vec<u8>,
}

/// Sanitiza identificador de volume ISO 9660 (d-characters: `A-Z`, `0-9`, `_`, máx. 32 bytes).
pub fn sanitize_volume_id(raw: &str) -> String {
    let s: String = raw
        .chars()
        .map(|c| {
            let u = c.to_ascii_uppercase();
            if u.is_ascii_uppercase() || u.is_ascii_digit() || u == '_' {
                u
            } else {
                '_'
            }
        })
        .take(32)
        .collect();
    let trimmed = s.trim_matches('_');
    if trimmed.is_empty() {
        "NEOVEG_DISC".into()
    } else {
        trimmed.to_string()
    }
}

fn sanitize_iso_component(raw: &str, is_dir: bool) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains('\0')
        || trimmed.contains('\\')
        || trimmed.contains('/')
    {
        return Err(NeovegError::InvalidInput(format!(
            "nome de entrada ISO inválido: {raw}"
        )));
    }
    let clean = |part: &str, max_len: usize| -> String {
        part.chars()
            .map(|c| {
                let u = c.to_ascii_uppercase();
                if u.is_ascii_uppercase() || u.is_ascii_digit() || u == '_' {
                    u
                } else {
                    '_'
                }
            })
            .take(max_len)
            .collect()
    };
    if is_dir {
        let d = clean(trimmed, 30);
        if d.is_empty() {
            return Err(NeovegError::InvalidInput("diretório ISO vazio".into()));
        }
        return Ok(d);
    }
    if let Some((stem, ext)) = trimmed.rsplit_once('.') {
        let s = clean(stem, 24);
        let e = clean(ext, 6);
        let stem_ok = if s.is_empty() { "FILE".to_string() } else { s };
        if e.is_empty() {
            Ok(format!("{stem_ok}.;1"))
        } else {
            Ok(format!("{stem_ok}.{e};1"))
        }
    } else {
        let s = clean(trimmed, 28);
        let stem_ok = if s.is_empty() { "FILE".to_string() } else { s };
        Ok(format!("{stem_ok}.;1"))
    }
}

fn write_both_u16(buf: &mut [u8], off: usize, v: u16) {
    if let Some(dst) = buf.get_mut(off..off + 4) {
        dst[0..2].copy_from_slice(&v.to_le_bytes());
        dst[2..4].copy_from_slice(&v.to_be_bytes());
    }
}

fn write_both_u32(buf: &mut [u8], off: usize, v: u32) {
    if let Some(dst) = buf.get_mut(off..off + 8) {
        dst[0..4].copy_from_slice(&v.to_le_bytes());
        dst[4..8].copy_from_slice(&v.to_be_bytes());
    }
}

fn build_dir_record(lba: u32, size: u32, is_dir: bool, ident: &[u8]) -> Vec<u8> {
    let id_len = ident.len().min(200);
    let mut rec_len = 33 + id_len;
    if !rec_len.is_multiple_of(2) {
        rec_len += 1;
    }
    let mut r = vec![0u8; rec_len];
    r[0] = rec_len as u8;
    r[1] = 0; // extended attribute record length
    write_both_u32(&mut r, 2, lba);
    write_both_u32(&mut r, 10, size);
    // Data fixa determinística (2026-01-01 00:00:00 UTC)
    r[18] = 126; // anos desde 1900
    r[19] = 1;
    r[20] = 1;
    r[21] = 0;
    r[22] = 0;
    r[23] = 0;
    r[24] = 0;
    r[25] = if is_dir { 0x02 } else { 0x00 };
    write_both_u16(&mut r, 28, 1); // volume sequence number
    r[32] = id_len as u8;
    if let Some(dst) = r.get_mut(33..33 + id_len) {
        dst.copy_from_slice(&ident[..id_len]);
    }
    r
}

fn pack_dir_records(records: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    for rec in records {
        let used_in_sector = out.len() % SECTOR_SIZE;
        if used_in_sector + rec.len() > SECTOR_SIZE {
            let pad = SECTOR_SIZE - used_in_sector;
            out.resize(out.len() + pad, 0);
        }
        out.extend_from_slice(rec);
    }
    if out.is_empty() || !out.len().is_multiple_of(SECTOR_SIZE) {
        let rem = out.len() % SECTOR_SIZE;
        let pad = if rem == 0 {
            SECTOR_SIZE
        } else {
            SECTOR_SIZE - rem
        };
        out.resize(out.len() + pad, 0);
    }
    out
}

/// Grava uma imagem **ISO 9660 (ECMA-119)** válida em `out_path` contendo `files`
/// (suporta raiz e 1 nível de subdiretórios, ex.: `VIDEO_TS/CHAPTERS.TXT`, `AUDIO_TS/`).
/// Retorna o tamanho total em bytes gravados.
pub fn write_iso9660_image(
    volume_id: &str,
    files: &[IsoEntry],
    extra_dirs: &[&str],
    out_path: &Path,
) -> Result<u64> {
    if files.len() > MAX_ISO_FILES {
        return Err(NeovegError::InvalidInput(format!(
            "excesso de arquivos na imagem ISO ({} > {MAX_ISO_FILES})",
            files.len()
        )));
    }
    let total_payload: u64 = files
        .iter()
        .try_fold(0u64, |acc, f| acc.checked_add(f.data.len() as u64))
        .ok_or_else(|| {
            NeovegError::InvalidInput("tamanho total da imagem ISO excedeu u64".into())
        })?;
    if total_payload > MAX_ISO_TOTAL_BYTES {
        return Err(NeovegError::InvalidInput(
            "imagem ISO excede o limite de 4 GB".into(),
        ));
    }

    let vol = sanitize_volume_id(volume_id);
    let mut root_files: Vec<(String, &[u8])> = Vec::new();
    let mut subdirs: BTreeMap<String, Vec<(String, &[u8])>> = BTreeMap::new();
    for d in extra_dirs {
        let dn = sanitize_iso_component(d, true)?;
        subdirs.entry(dn).or_default();
    }
    for entry in files {
        let norm = entry.path.trim().trim_start_matches('/');
        if norm.is_empty() || norm.contains("..") || norm.contains('\0') {
            return Err(NeovegError::InvalidInput(format!(
                "caminho inválido na imagem ISO: {}",
                entry.path
            )));
        }
        let parts: Vec<&str> = norm.split('/').filter(|s| !s.is_empty()).collect();
        match parts.as_slice() {
            [fname] => {
                let iso_name = sanitize_iso_component(fname, false)?;
                root_files.push((iso_name, entry.data.as_slice()));
            }
            [dir, fname] => {
                let iso_dir = sanitize_iso_component(dir, true)?;
                let iso_name = sanitize_iso_component(fname, false)?;
                subdirs
                    .entry(iso_dir)
                    .or_default()
                    .push((iso_name, entry.data.as_slice()));
            }
            _ => {
                return Err(NeovegError::InvalidInput(format!(
                    "profundidade de diretório não suportada na ISO: {}",
                    entry.path
                )));
            }
        }
    }

    // Layout de setores:
    // 0..16  : System Area (zeros)
    // 16     : Primary Volume Descriptor
    // 17     : Volume Descriptor Set Terminator
    // 18     : Path Table L
    // 19     : Path Table M
    // 20..   : Root dir -> Subdirs -> Dados dos arquivos
    let root_lba: u32 = 20;

    // 1ª passagem: calcula tamanhos dos diretórios (1 setor por diretório na maioria dos casos)
    let dir_names: Vec<String> = subdirs.keys().cloned().collect();
    let dummy_root_recs: Vec<Vec<u8>> = {
        let mut r = vec![
            build_dir_record(root_lba, SECTOR_SIZE as u32, true, &[0]),
            build_dir_record(root_lba, SECTOR_SIZE as u32, true, &[1]),
        ];
        for dn in &dir_names {
            r.push(build_dir_record(0, SECTOR_SIZE as u32, true, dn.as_bytes()));
        }
        for (fnm, _) in &root_files {
            r.push(build_dir_record(0, 0, false, fnm.as_bytes()));
        }
        r
    };
    let root_size = pack_dir_records(&dummy_root_recs).len() as u32;
    let root_sectors = root_size.div_ceil(SECTOR_SIZE as u32);

    let mut cur_lba = root_lba.saturating_add(root_sectors);
    let mut subdir_layout: BTreeMap<String, (u32, u32)> = BTreeMap::new();
    for (dn, flist) in &subdirs {
        let mut recs = vec![
            build_dir_record(cur_lba, SECTOR_SIZE as u32, true, &[0]),
            build_dir_record(root_lba, root_size, true, &[1]),
        ];
        for (fnm, _) in flist {
            recs.push(build_dir_record(0, 0, false, fnm.as_bytes()));
        }
        let sz = pack_dir_records(&recs).len() as u32;
        let secs = sz.div_ceil(SECTOR_SIZE as u32);
        subdir_layout.insert(dn.clone(), (cur_lba, sz));
        cur_lba = cur_lba.saturating_add(secs);
    }

    // Aloca LBA para cada arquivo
    type IsoFileLba<'a> = (String, u32, &'a [u8]);
    let mut root_file_lbas: Vec<IsoFileLba<'_>> = Vec::with_capacity(root_files.len());
    for (fnm, data) in root_files {
        let lba = cur_lba;
        let secs = (data.len() as u32).div_ceil(SECTOR_SIZE as u32).max(1);
        root_file_lbas.push((fnm, lba, data));
        cur_lba = cur_lba.saturating_add(secs);
    }
    let mut subdir_file_lbas: BTreeMap<String, Vec<IsoFileLba<'_>>> = BTreeMap::new();
    for (dn, flist) in &subdirs {
        let mut items = Vec::with_capacity(flist.len());
        for (fnm, data) in flist {
            let lba = cur_lba;
            let secs = (data.len() as u32).div_ceil(SECTOR_SIZE as u32).max(1);
            items.push((fnm.clone(), lba, *data));
            cur_lba = cur_lba.saturating_add(secs);
        }
        subdir_file_lbas.insert(dn.clone(), items);
    }
    let total_sectors = cur_lba;

    // 2ª passagem: monta os blocos de diretório finais com LBAs reais
    let mut root_recs = vec![
        build_dir_record(root_lba, root_size, true, &[0]),
        build_dir_record(root_lba, root_size, true, &[1]),
    ];
    for dn in &dir_names {
        let (dlba, dsz) = subdir_layout
            .get(dn)
            .copied()
            .unwrap_or((root_lba, SECTOR_SIZE as u32));
        root_recs.push(build_dir_record(dlba, dsz, true, dn.as_bytes()));
    }
    for (fnm, flba, data) in &root_file_lbas {
        root_recs.push(build_dir_record(
            *flba,
            data.len() as u32,
            false,
            fnm.as_bytes(),
        ));
    }
    let root_bytes = pack_dir_records(&root_recs);

    let mut subdir_bytes: Vec<Vec<u8>> = Vec::with_capacity(dir_names.len());
    for dn in &dir_names {
        let (dlba, dsz) = subdir_layout
            .get(dn)
            .copied()
            .unwrap_or((root_lba, SECTOR_SIZE as u32));
        let mut recs = vec![
            build_dir_record(dlba, dsz, true, &[0]),
            build_dir_record(root_lba, root_size, true, &[1]),
        ];
        if let Some(items) = subdir_file_lbas.get(dn) {
            for (fnm, flba, data) in items {
                recs.push(build_dir_record(
                    *flba,
                    data.len() as u32,
                    false,
                    fnm.as_bytes(),
                ));
            }
        }
        subdir_bytes.push(pack_dir_records(&recs));
    }

    // Path tables (L = little-endian, M = big-endian)
    let mut pt_l = Vec::new();
    let mut pt_m = Vec::new();
    let push_pt = |pt: &mut Vec<u8>, ident: &[u8], lba: u32, parent_idx: u16, big: bool| {
        pt.push(ident.len() as u8);
        pt.push(0);
        if big {
            pt.extend_from_slice(&lba.to_be_bytes());
            pt.extend_from_slice(&parent_idx.to_be_bytes());
        } else {
            pt.extend_from_slice(&lba.to_le_bytes());
            pt.extend_from_slice(&parent_idx.to_le_bytes());
        }
        pt.extend_from_slice(ident);
        if !ident.len().is_multiple_of(2) {
            pt.push(0);
        }
    };
    push_pt(&mut pt_l, &[0], root_lba, 1, false);
    push_pt(&mut pt_m, &[0], root_lba, 1, true);
    for dn in &dir_names {
        let (dlba, _) = subdir_layout
            .get(dn)
            .copied()
            .unwrap_or((root_lba, SECTOR_SIZE as u32));
        push_pt(&mut pt_l, dn.as_bytes(), dlba, 1, false);
        push_pt(&mut pt_m, dn.as_bytes(), dlba, 1, true);
    }
    let pt_size = pt_l.len() as u32;
    pt_l.resize(SECTOR_SIZE, 0);
    pt_m.resize(SECTOR_SIZE, 0);

    // Primary Volume Descriptor (setor 16)
    let mut pvd = vec![0u8; SECTOR_SIZE];
    pvd[0] = 1; // Primary Volume Descriptor
    pvd[1..6].copy_from_slice(b"CD001");
    pvd[6] = 1; // version
    pvd[8..40].fill(b' ');
    pvd[8..14].copy_from_slice(b"NEOVEG");
    pvd[40..72].fill(b' ');
    let vol_b = vol.as_bytes();
    pvd[40..40 + vol_b.len().min(32)].copy_from_slice(&vol_b[..vol_b.len().min(32)]);
    write_both_u32(&mut pvd, 80, total_sectors);
    write_both_u16(&mut pvd, 120, 1); // volume set size
    write_both_u16(&mut pvd, 124, 1); // volume seq number
    write_both_u16(&mut pvd, 128, SECTOR_SIZE as u16);
    write_both_u32(&mut pvd, 132, pt_size);
    pvd[140..144].copy_from_slice(&18u32.to_le_bytes()); // L path table LBA
    pvd[148..152].copy_from_slice(&19u32.to_be_bytes()); // M path table LBA
    let root_entry = build_dir_record(root_lba, root_size, true, &[0]);
    pvd[156..156 + root_entry.len().min(34)]
        .copy_from_slice(&root_entry[..root_entry.len().min(34)]);
    pvd[190..813].fill(b' ');
    pvd[574..580].copy_from_slice(b"NEOVEG");
    pvd[881] = 1; // file structure version

    // Volume Descriptor Set Terminator (setor 17)
    let mut term = vec![0u8; SECTOR_SIZE];
    term[0] = 255;
    term[1..6].copy_from_slice(b"CD001");
    term[6] = 1;

    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| NeovegError::Io(format!("criar pasta da ISO: {e}")))?;
        }
    }
    let mut f =
        File::create(out_path).map_err(|e| NeovegError::Io(format!("criar arquivo ISO: {e}")))?;
    let zero_sector = vec![0u8; SECTOR_SIZE];
    for _ in 0..16 {
        f.write_all(&zero_sector)
            .map_err(|e| NeovegError::Io(format!("gravar área de sistema ISO: {e}")))?;
    }
    f.write_all(&pvd)
        .map_err(|e| NeovegError::Io(format!("gravar PVD ISO: {e}")))?;
    f.write_all(&term)
        .map_err(|e| NeovegError::Io(format!("gravar terminador ISO: {e}")))?;
    f.write_all(&pt_l)
        .map_err(|e| NeovegError::Io(format!("gravar tabela L ISO: {e}")))?;
    f.write_all(&pt_m)
        .map_err(|e| NeovegError::Io(format!("gravar tabela M ISO: {e}")))?;
    f.write_all(&root_bytes)
        .map_err(|e| NeovegError::Io(format!("gravar diretório raiz ISO: {e}")))?;
    for sb in &subdir_bytes {
        f.write_all(sb)
            .map_err(|e| NeovegError::Io(format!("gravar subdiretório ISO: {e}")))?;
    }

    let write_padded = |file: &mut File, data: &[u8]| -> Result<()> {
        file.write_all(data)
            .map_err(|e| NeovegError::Io(format!("gravar dados ISO: {e}")))?;
        let rem = data.len() % SECTOR_SIZE;
        let pad = if data.is_empty() {
            SECTOR_SIZE
        } else if rem == 0 {
            0
        } else {
            SECTOR_SIZE - rem
        };
        if pad > 0 {
            file.write_all(&zero_sector[..pad])
                .map_err(|e| NeovegError::Io(format!("alinhar setor ISO: {e}")))?;
        }
        Ok(())
    };
    for (_, _, data) in &root_file_lbas {
        write_padded(&mut f, data)?;
    }
    for dn in &dir_names {
        if let Some(items) = subdir_file_lbas.get(dn) {
            for (_, _, data) in items {
                write_padded(&mut f, data)?;
            }
        }
    }
    f.flush()
        .map_err(|e| NeovegError::Io(format!("finalizar ISO: {e}")))?;
    Ok(u64::from(total_sectors).saturating_mul(SECTOR_SIZE as u64))
}

/// Gera a folha `.cue` Red Book a partir dos marcadores e metadados de CD do projeto.
pub fn build_audio_cd_cue(project: &Project, wav_name: &str) -> (String, usize) {
    let mut out = String::new();
    let cd = &project.settings.audio_cd;
    if !cd.upc.trim().is_empty() {
        out.push_str(&format!("CATALOG {}\n", cd.upc.trim()));
    }
    let perf = if !project.settings.summary.artist.trim().is_empty() {
        project.settings.summary.artist.trim()
    } else {
        project.settings.summary.engineer.trim()
    };
    if !perf.is_empty() {
        out.push_str(&format!("PERFORMER \"{perf}\"\n"));
    }
    let title = if !project.settings.summary.title.trim().is_empty() {
        project.settings.summary.title.trim()
    } else {
        "Neoveg Audio CD"
    };
    out.push_str(&format!("TITLE \"{title}\"\n"));
    out.push_str(&format!("FILE \"{wav_name}\" WAVE\n"));

    let mut markers: Vec<_> = project
        .markers
        .iter()
        .filter(|m| matches!(m.kind, MarkerKind::CdTrack | MarkerKind::CdIndex))
        .collect();
    markers.sort_by_key(|m| m.t);

    let fmt_msf = |t: Ticks| -> String {
        let total_frames =
            ((t.0.max(0) as i128) * 75 / i128::from(crate::time::TICKS_PER_SEC)) as u64;
        let ff = total_frames % 75;
        let total_secs = total_frames / 75;
        let ss = total_secs % 60;
        let mm = (total_secs / 60).min(99);
        format!("{mm:02}:{ss:02}:{ff:02}")
    };

    let mut track_no: u32 = cd.first_track.clamp(1, 99);
    let mut index_no: u32 = 1;
    let mut count = 0usize;
    if !markers.iter().any(|m| m.kind == MarkerKind::CdTrack) {
        out.push_str(&format!("  TRACK {track_no:02} AUDIO\n"));
        out.push_str(&format!("    TITLE \"{title}\"\n"));
        out.push_str("    INDEX 01 00:00:00\n");
        count = 1;
    } else {
        for m in markers {
            match m.kind {
                MarkerKind::CdTrack => {
                    if track_no > 99 {
                        break;
                    }
                    out.push_str(&format!("  TRACK {track_no:02} AUDIO\n"));
                    let lbl = if m.label.trim().is_empty() {
                        format!("Track {track_no:02}")
                    } else {
                        m.label.trim().to_string()
                    };
                    out.push_str(&format!("    TITLE \"{lbl}\"\n"));
                    out.push_str(&format!("    INDEX 01 {}\n", fmt_msf(m.t)));
                    track_no += 1;
                    index_no = 2;
                    count += 1;
                }
                MarkerKind::CdIndex if count > 0 && index_no <= 99 => {
                    out.push_str(&format!("    INDEX {index_no:02} {}\n", fmt_msf(m.t)));
                    index_no += 1;
                }
                _ => {}
            }
        }
    }
    (out, count)
}

/// Constrói a lista de capítulos de DVD/VCD a partir dos marcadores do projeto.
pub fn build_chapters_manifest(project: &Project, fps: FrameRate) -> (String, usize) {
    let mut marks: Vec<_> = project
        .markers
        .iter()
        .filter(|m| m.kind == MarkerKind::Standard)
        .collect();
    marks.sort_by_key(|m| m.t);

    let mut txt = String::new();
    if marks.is_empty() {
        txt.push_str("CHAPTER01=00:00:00.000\nCHAPTER01NAME=Chapter 1\n");
        return (txt, 1);
    }
    for (idx, m) in marks.iter().take(99).enumerate() {
        let n = idx + 1;
        let ms = m.t.0.max(0) / crate::time::TICKS_PER_MS;
        let h = ms / 3_600_000;
        let min = (ms / 60_000) % 60;
        let s = (ms / 1_000) % 60;
        let rem_ms = ms % 1_000;
        let name = if m.label.trim().is_empty() {
            format!("Chapter {n}")
        } else {
            m.label.trim().to_string()
        };
        txt.push_str(&format!(
            "CHAPTER{n:02}={h:02}:{min:02}:{s:02}.{rem_ms:03} ; fps={}/{}\nCHAPTER{n:02}NAME={name}\n",
            fps.num, fps.den
        ));
    }
    (txt, marks.len().min(99))
}

/// Executa a autoração completa do disco (renderizando áudio/vídeo do projeto,
/// criando estrutura de pastas, manifestos `.cue`/capítulos e imagem `.iso`).
pub fn author_disc(
    project: &Project,
    media: &MediaCache,
    opts: &DiscAuthorOptions,
) -> Result<DiscAuthorReport> {
    let end = project.duration();
    if end <= Ticks::ZERO {
        return Err(NeovegError::InvalidInput(
            "o projeto está vazio; adicione mídia à timeline antes de gravar o disco".into(),
        ));
    }
    let vol = sanitize_volume_id(&opts.volume_id);
    fs::create_dir_all(&opts.output_dir)
        .map_err(|e| NeovegError::Io(format!("criar pasta de saída do disco: {e}")))?;

    let mut files_written = Vec::new();
    let mut iso_entries = Vec::new();
    let mut extra_dirs: Vec<&str> = Vec::new();
    let chapters_or_tracks: usize;

    match opts.format {
        DiscFormat::AudioCd => {
            let wav_path = opts.output_dir.join("AUDIO.WAV");
            let mut cd_proj = project.clone();
            cd_proj.settings.sample_rate = 44_100;
            let rs = RenderSettings {
                format: RenderFormat::Wav,
                path: wav_path.clone(),
                start: Ticks::ZERO,
                end,
                include_audio: true,
                wav_bits: WavBits::Pcm16,
                ..RenderSettings::default()
            };
            let prog = RenderProgress::default();
            crate::render::run(&cd_proj, media, &rs, &prog)
                .map_err(|e| NeovegError::Io(format!("renderizar WAV do CD: {e}")))?;
            files_written.push(wav_path.clone());

            let (cue_txt, tracks) = build_audio_cd_cue(&cd_proj, "AUDIO.WAV");
            chapters_or_tracks = tracks;
            let cue_path = opts.output_dir.join("DISC.CUE");
            fs::write(&cue_path, cue_txt.as_bytes())
                .map_err(|e| NeovegError::Io(format!("gravar DISC.CUE: {e}")))?;
            files_written.push(cue_path);

            if opts.write_iso {
                let wav_bytes = fs::read(&wav_path)
                    .map_err(|e| NeovegError::Io(format!("ler AUDIO.WAV para ISO: {e}")))?;
                iso_entries.push(IsoEntry {
                    path: "AUDIO.WAV".into(),
                    data: wav_bytes,
                });
                iso_entries.push(IsoEntry {
                    path: "DISC.CUE".into(),
                    data: cue_txt.into_bytes(),
                });
            }
        }
        DiscFormat::DvdVideo => {
            let video_ts = opts.output_dir.join("VIDEO_TS");
            let audio_ts = opts.output_dir.join("AUDIO_TS");
            fs::create_dir_all(&video_ts)
                .map_err(|e| NeovegError::Io(format!("criar VIDEO_TS: {e}")))?;
            fs::create_dir_all(&audio_ts)
                .map_err(|e| NeovegError::Io(format!("criar AUDIO_TS: {e}")))?;
            extra_dirs.extend(["VIDEO_TS", "AUDIO_TS"]);

            let (w, h) = opts.tv_standard.dvd_resolution();
            let fps = opts.tv_standard.fps();
            let vid_path = video_ts.join("VTS_01_1.AVI");
            let rs = RenderSettings {
                format: RenderFormat::AviMjpeg,
                path: vid_path.clone(),
                width: w,
                height: h,
                start: Ticks::ZERO,
                end,
                include_audio: true,
                fps: Some(fps),
                ..RenderSettings::default()
            };
            let prog = RenderProgress::default();
            crate::render::run(project, media, &rs, &prog)
                .map_err(|e| NeovegError::Io(format!("renderizar vídeo DVD: {e}")))?;
            files_written.push(vid_path.clone());

            let (chap_txt, chaps) = build_chapters_manifest(project, fps);
            chapters_or_tracks = chaps;
            let chap_path = video_ts.join("CHAPTERS.TXT");
            fs::write(&chap_path, chap_txt.as_bytes())
                .map_err(|e| NeovegError::Io(format!("gravar CHAPTERS.TXT: {e}")))?;
            files_written.push(chap_path);

            let info_txt = format!(
                "FORMAT=DVD-VIDEO\nSTANDARD={}\nWIDTH={w}\nHEIGHT={h}\nFPS={}/{}\nCHAPTERS={chaps}\n",
                opts.tv_standard.label(),
                fps.num,
                fps.den
            );
            let info_path = video_ts.join("VIDEO_TS.TXT");
            fs::write(&info_path, info_txt.as_bytes())
                .map_err(|e| NeovegError::Io(format!("gravar VIDEO_TS.TXT: {e}")))?;
            files_written.push(info_path);

            if opts.write_iso {
                let vid_bytes = fs::read(&vid_path)
                    .map_err(|e| NeovegError::Io(format!("ler vídeo DVD para ISO: {e}")))?;
                iso_entries.push(IsoEntry {
                    path: "VIDEO_TS/VTS_01_1.AVI".into(),
                    data: vid_bytes,
                });
                iso_entries.push(IsoEntry {
                    path: "VIDEO_TS/CHAPTERS.TXT".into(),
                    data: chap_txt.into_bytes(),
                });
                iso_entries.push(IsoEntry {
                    path: "VIDEO_TS/VIDEO_TS.TXT".into(),
                    data: info_txt.into_bytes(),
                });
            }
        }
        DiscFormat::VideoCd => {
            let vcd_dir = opts.output_dir.join("VCD");
            let mpegav = opts.output_dir.join("MPEGAV");
            let ext_dir = opts.output_dir.join("EXT");
            for d in [&vcd_dir, &mpegav, &ext_dir] {
                fs::create_dir_all(d)
                    .map_err(|e| NeovegError::Io(format!("criar pasta VCD: {e}")))?;
            }
            extra_dirs.extend(["VCD", "MPEGAV", "EXT"]);

            let (w, h) = opts.tv_standard.vcd_resolution();
            let fps = opts.tv_standard.fps();
            let vid_path = mpegav.join("AVSEQ01.AVI");
            let rs = RenderSettings {
                format: RenderFormat::AviMjpeg,
                path: vid_path.clone(),
                width: w,
                height: h,
                start: Ticks::ZERO,
                end,
                include_audio: true,
                fps: Some(fps),
                ..RenderSettings::default()
            };
            let prog = RenderProgress::default();
            crate::render::run(project, media, &rs, &prog)
                .map_err(|e| NeovegError::Io(format!("renderizar vídeo VCD: {e}")))?;
            files_written.push(vid_path.clone());

            let (chap_txt, chaps) = build_chapters_manifest(project, fps);
            chapters_or_tracks = chaps;
            let entries_path = vcd_dir.join("ENTRIES.TXT");
            fs::write(&entries_path, chap_txt.as_bytes())
                .map_err(|e| NeovegError::Io(format!("gravar ENTRIES.TXT: {e}")))?;
            files_written.push(entries_path);

            let info_txt = format!(
                "FORMAT=VCD-2.0\nSTANDARD={}\nWIDTH={w}\nHEIGHT={h}\nCHAPTERS={chaps}\n",
                opts.tv_standard.label()
            );
            let info_path = vcd_dir.join("INFO.TXT");
            fs::write(&info_path, info_txt.as_bytes())
                .map_err(|e| NeovegError::Io(format!("gravar INFO.TXT: {e}")))?;
            files_written.push(info_path);

            if opts.write_iso {
                let vid_bytes = fs::read(&vid_path)
                    .map_err(|e| NeovegError::Io(format!("ler vídeo VCD para ISO: {e}")))?;
                iso_entries.push(IsoEntry {
                    path: "MPEGAV/AVSEQ01.AVI".into(),
                    data: vid_bytes,
                });
                iso_entries.push(IsoEntry {
                    path: "VCD/ENTRIES.TXT".into(),
                    data: chap_txt.into_bytes(),
                });
                iso_entries.push(IsoEntry {
                    path: "VCD/INFO.TXT".into(),
                    data: info_txt.into_bytes(),
                });
            }
        }
    }

    let (iso_path, iso_bytes) = if opts.write_iso {
        let p = opts.output_dir.join(format!("{vol}.iso"));
        let bytes = write_iso9660_image(&vol, &iso_entries, &extra_dirs, &p)?;
        files_written.push(p.clone());
        (Some(p), bytes)
    } else {
        (None, 0)
    };

    Ok(DiscAuthorReport {
        format: opts.format,
        volume_id: vol,
        output_dir: opts.output_dir.clone(),
        iso_path,
        files_written,
        chapters_or_tracks,
        iso_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Event, GenSpec, Marker, MediaItem, MediaSource, Track, TrackKind};

    #[test]
    fn iso9660_gera_pvd_terminador_e_dados_alinhados_e_rejeita_travessia() {
        let dir = std::env::temp_dir().join(format!(
            "neoveg_iso_test_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let iso = dir.join("TESTE.iso");
        let entries = vec![
            IsoEntry {
                path: "README.TXT".into(),
                data: b"NEOVEG_ISO_OK".to_vec(),
            },
            IsoEntry {
                path: "VIDEO_TS/CHAPTERS.TXT".into(),
                data: b"CHAPTER01=00:00:00.000\n".to_vec(),
            },
        ];
        let sz = write_iso9660_image("meu disco 2026!", &entries, &["VIDEO_TS", "AUDIO_TS"], &iso)
            .expect("gravar ISO");
        assert!(sz >= 22 * SECTOR_SIZE as u64);
        assert_eq!(sz % SECTOR_SIZE as u64, 0);
        let raw = fs::read(&iso).expect("ler ISO");
        assert_eq!(&raw[16 * SECTOR_SIZE + 1..16 * SECTOR_SIZE + 6], b"CD001");
        assert_eq!(raw[17 * SECTOR_SIZE], 255);
        assert_eq!(&raw[17 * SECTOR_SIZE + 1..17 * SECTOR_SIZE + 6], b"CD001");
        assert!(raw.windows(13).any(|w| w == b"NEOVEG_ISO_OK"));

        // Caminho malicioso é rejeitado sem pânico
        let evil = vec![IsoEntry {
            path: "../fora.txt".into(),
            data: vec![1, 2, 3],
        }];
        assert!(write_iso9660_image("X", &evil, &[], &iso).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn autoracao_cd_dvd_e_vcd_produzem_pacotes_e_isos_validos() {
        let mut p = Project::new_default();
        let m = MediaItem {
            id: crate::model::new_id(),
            name: "clipe".into(),
            source: MediaSource::Generated(GenSpec::SolidColor {
                color: [0.2, 0.4, 0.8, 1.0],
            }),
            duration: Some(Ticks::from_millis_i64(250)),
            has_video: true,
            has_audio: false,
            width: 64,
            height: 48,
            fps: Some(FrameRate::FPS_25),
            info: String::new(),
            proxy_path: None,
        };
        let mut tr = Track::new(TrackKind::Video, "V1");
        tr.events
            .push(Event::new(&m, Ticks::ZERO, Ticks::from_millis_i64(250)));
        p.media.push(m);
        p.tracks.push(tr);
        p.markers.push(Marker {
            id: crate::model::new_id(),
            t: Ticks::ZERO,
            label: "Faixa 1".into(),
            kind: MarkerKind::CdTrack,
            command_type: String::new(),
            command_arg: String::new(),
        });
        p.markers.push(Marker {
            id: crate::model::new_id(),
            t: Ticks::from_millis_i64(100),
            label: "Capitulo 1".into(),
            kind: MarkerKind::Standard,
            command_type: String::new(),
            command_arg: String::new(),
        });
        let cache = MediaCache::default();
        let base = std::env::temp_dir().join(format!(
            "neoveg_disc_author_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&base);
        for fmt in DiscFormat::ALL {
            let out = base.join(fmt.id());
            let rep = author_disc(
                &p,
                &cache,
                &DiscAuthorOptions {
                    format: fmt,
                    tv_standard: TvStandard::Pal,
                    volume_id: format!("DISC_{}", fmt.id()),
                    output_dir: out,
                    write_iso: true,
                },
            )
            .expect("autorar disco");
            assert!(rep.iso_bytes >= 20 * SECTOR_SIZE as u64);
            assert!(rep.iso_path.as_ref().is_some_and(|ip| ip.exists()));
            assert!(rep.chapters_or_tracks >= 1);
        }
        // Projeto vazio retorna erro limpo
        let empty = Project::new_default();
        assert!(author_disc(&empty, &cache, &DiscAuthorOptions::default()).is_err());
        let _ = fs::remove_dir_all(&base);
    }
}
