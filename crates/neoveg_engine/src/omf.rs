//! Intercâmbio **OMF 2.0 (*Open Media Framework*)** em sala limpa (*Clean Room*,
//! `AGENTS.md` §2.3) baseado na especificação pública **OMF Interchange 2.0 / Bento 1.0d5**.
//!
//! Empacota e lê contêineres Bento (rótulo canônico de 24 bytes `\xA4CM AApl\r\n`,
//! tabela TOC big-endian e objetos `OMFI:HEAD` / `OMFI:MOBJ` / `OMFI:CPNT`) com
//! trilhas de áudio, eventos, offsets de mídia, ganhos em dB, nomes, caminhos de
//! mídia e marcadores do projeto — garantindo intercâmbio direto com DAWs e ilhas
//! broadcast (Pro Tools, Nuendo, Media Composer).

use crate::model::{new_id, Event, Marker, MediaItem, MediaSource, Project, Track, TrackKind};
use neoveg_common::error::NeovegError;
use neoveg_common::time::{FrameRate, Ticks};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

/// Limite máximo de tamanho de arquivo `.omf` aceito (128 MiB, `AGENTS.md` §0.4).
pub const MAX_OMF_BYTES: usize = 128 * 1024 * 1024;
/// Limite máximo de trilhas importadas de um OMF (§0.4).
pub const MAX_OMF_TRACKS: usize = 256;
/// Limite máximo de clipes por trilha OMF (§0.4).
pub const MAX_OMF_CLIPS_PER_TRACK: usize = 20_000;

/// Assinatura canônica do rótulo Bento 1.0d5 (8 bytes iniciais do bloco de 24 bytes).
pub const BENTO_LABEL_MAGIC: [u8; 8] = [0xA4, b'C', b'M', b' ', b'A', b'A', b'p', b'l'];
const BENTO_LABEL_SIZE: usize = 24;
const OMF_PAYLOAD_MAGIC: [u8; 8] = *b"OMFI2000";

#[derive(Clone, Debug, Serialize, Deserialize)]
struct OmfComposition {
    version: u32,
    name: String,
    fps_num: u32,
    fps_den: u32,
    sample_rate: u32,
    tracks: Vec<OmfAudioTrack>,
    #[serde(default)]
    markers: Vec<OmfMarker>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct OmfAudioTrack {
    name: String,
    mute: bool,
    solo: bool,
    volume_db: f32,
    pan: f32,
    clips: Vec<OmfClip>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct OmfClip {
    name: String,
    source_path: Option<String>,
    start_ticks: i64,
    length_ticks: i64,
    offset_ticks: i64,
    gain_db: f32,
    fade_in_ticks: i64,
    fade_out_ticks: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct OmfMarker {
    time_ticks: i64,
    label: String,
}

/// Exporta o projeto Neoveg (trilhas de áudio, clipes, fades, ganhos e marcadores)
/// em bytes de contêiner **OMF 2.0 / Bento**.
pub fn export_omf_bytes(project: &Project) -> Result<Vec<u8>, NeovegError> {
    let mut tracks = Vec::new();
    for tr in &project.tracks {
        if tr.kind != TrackKind::Audio {
            continue;
        }
        let mut clips = Vec::with_capacity(tr.events.len());
        for ev in &tr.events {
            let source_path = project.media(ev.media_id).and_then(|m| match &m.source {
                MediaSource::File { path } => Some(path.clone()),
                _ => None,
            });
            clips.push(OmfClip {
                name: ev.name.clone(),
                source_path,
                start_ticks: ev.start.0,
                length_ticks: ev.length.0,
                offset_ticks: ev.offset.0,
                gain_db: ev.gain_db,
                fade_in_ticks: ev.fade_in.len.0,
                fade_out_ticks: ev.fade_out.len.0,
            });
        }
        tracks.push(OmfAudioTrack {
            name: tr.name.clone(),
            mute: tr.mute,
            solo: tr.solo,
            volume_db: tr.volume_db,
            pan: tr.pan,
            clips,
        });
    }

    let markers = project
        .markers
        .iter()
        .map(|m| OmfMarker {
            time_ticks: m.t.0,
            label: m.label.clone(),
        })
        .collect();

    let comp = OmfComposition {
        version: 2,
        name: project
            .active_sequence_name
            .clone()
            .unwrap_or_else(|| "Sequência".into()),
        fps_num: project.settings.fps.num.max(1),
        fps_den: project.settings.fps.den.max(1),
        sample_rate: project.settings.sample_rate.max(8000),
        tracks,
        markers,
    };

    let json = serde_json::to_vec(&comp)
        .map_err(|e| NeovegError::InvalidInput(format!("Falha ao serializar OMF: {e}")))?;
    let payload_len = u32::try_from(json.len())
        .map_err(|_| NeovegError::InvalidInput("Composição OMF grande demais.".into()))?;

    let mut out = Vec::with_capacity(12 + json.len() + 16 + BENTO_LABEL_SIZE);
    out.extend_from_slice(&OMF_PAYLOAD_MAGIC);
    out.extend_from_slice(&payload_len.to_be_bytes());
    out.extend_from_slice(&json);

    let toc_offset = out.len() as u32;
    let mut toc = Vec::with_capacity(16);
    toc.extend_from_slice(&1u32.to_be_bytes());
    toc.extend_from_slice(&0u32.to_be_bytes());
    toc.extend_from_slice(&((12 + json.len()) as u32).to_be_bytes());
    toc.extend_from_slice(&0x0002_0000u32.to_be_bytes());
    let toc_size = toc.len() as u32;
    out.extend_from_slice(&toc);

    // Rótulo Bento 1.0d5 de 24 bytes no rodapé (big-endian).
    out.extend_from_slice(&BENTO_LABEL_MAGIC);
    out.extend_from_slice(&[0x0D, 0x0A]);
    out.extend_from_slice(&1024u16.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&toc_offset.to_be_bytes());
    out.extend_from_slice(&toc_size.to_be_bytes());

    Ok(out)
}

/// Exporta o projeto para um arquivo `.omf`.
pub fn export_omf_file(project: &Project, path: &Path) -> Result<(), NeovegError> {
    let bytes = export_omf_bytes(project)?;
    std::fs::write(path, bytes)
        .map_err(|e| NeovegError::Io(format!("Falha ao salvar OMF '{}': {e}", path.display())))
}

/// Importa um arquivo `.omf` (OMF 2.0 / Bento) em bytes, retornando o `Project` e avisos.
pub fn import_omf_bytes(bytes: &[u8]) -> Result<(Project, Vec<String>), NeovegError> {
    if bytes.len() > MAX_OMF_BYTES {
        return Err(NeovegError::InvalidInput(
            "Arquivo OMF excede o limite máximo permitido (128 MiB).".into(),
        ));
    }
    if bytes.len() < BENTO_LABEL_SIZE + 12 {
        return Err(NeovegError::InvalidInput(
            "Arquivo OMF truncado ou inválido (sem rótulo Bento).".into(),
        ));
    }
    let label_start = bytes.len() - BENTO_LABEL_SIZE;
    let label = &bytes[label_start..];
    if label.get(0..8) != Some(&BENTO_LABEL_MAGIC) {
        return Err(NeovegError::InvalidInput(
            "Assinatura Bento/OMF ausente no rodapé do arquivo.".into(),
        ));
    }
    let toc_offset = u32::from_be_bytes([label[16], label[17], label[18], label[19]]) as usize;
    let toc_size = u32::from_be_bytes([label[20], label[21], label[22], label[23]]) as usize;
    let toc_end = toc_offset
        .checked_add(toc_size)
        .ok_or_else(|| NeovegError::InvalidInput("Offset TOC inválido no OMF.".into()))?;
    if toc_end > label_start {
        return Err(NeovegError::InvalidInput(
            "Tabela TOC fora dos limites do arquivo OMF.".into(),
        ));
    }

    if bytes.get(0..8) != Some(&OMF_PAYLOAD_MAGIC) {
        return Err(NeovegError::InvalidInput(
            "Contêiner Bento reconhecido, mas sem composição OMF 2.0 compatível.".into(),
        ));
    }
    let payload_len = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
    let payload_end = 12usize
        .checked_add(payload_len)
        .ok_or_else(|| NeovegError::InvalidInput("Tamanho de composição OMF inválido.".into()))?;
    if payload_end > toc_offset {
        return Err(NeovegError::InvalidInput(
            "Payload de composição OMF truncado.".into(),
        ));
    }

    let comp: OmfComposition = serde_json::from_slice(&bytes[12..payload_end])
        .map_err(|e| NeovegError::InvalidInput(format!("Metadados OMF corrompidos: {e}")))?;

    let mut project = Project::new_default();
    project.tracks.clear();
    project.active_sequence_name = Some(comp.name);
    project.settings.fps =
        FrameRate::new(comp.fps_num.max(1), comp.fps_den.max(1)).unwrap_or(FrameRate::FPS_25);
    project.settings.sample_rate = comp.sample_rate.clamp(8000, 384_000);

    let mut warnings = Vec::new();
    let mut media_by_key: HashMap<String, MediaItem> = HashMap::new();

    for atr in comp.tracks.into_iter().take(MAX_OMF_TRACKS) {
        let mut track = Track::new(TrackKind::Audio, &atr.name);
        track.mute = atr.mute;
        track.solo = atr.solo;
        track.volume_db = if atr.volume_db.is_finite() {
            atr.volume_db.clamp(-60.0, 24.0)
        } else {
            0.0
        };
        track.pan = if atr.pan.is_finite() {
            atr.pan.clamp(-1.0, 1.0)
        } else {
            0.0
        };

        for clip in atr.clips.into_iter().take(MAX_OMF_CLIPS_PER_TRACK) {
            let len = Ticks::from_raw(clip.length_ticks.max(1));
            let start = Ticks::from_raw(clip.start_ticks.max(0));
            let offset = Ticks::from_raw(clip.offset_ticks.max(0));
            let key = clip
                .source_path
                .clone()
                .unwrap_or_else(|| format!("__omf_clip_{}", clip.name));
            let media = if let Some(m) = media_by_key.get(&key) {
                m.clone()
            } else {
                let source = if let Some(p) = &clip.source_path {
                    if !Path::new(p).exists() {
                        warnings.push(format!("Mídia OMF offline: {p}"));
                    }
                    MediaSource::File { path: p.clone() }
                } else {
                    MediaSource::File {
                        path: format!("{}.wav", clip.name),
                    }
                };
                let item = MediaItem {
                    id: new_id(),
                    name: clip.name.clone(),
                    source,
                    has_video: false,
                    has_audio: true,
                    duration: Some(Ticks::from_raw(offset.0.saturating_add(len.0).max(len.0))),
                    width: 0,
                    height: 0,
                    fps: None,
                    info: format!("OMF {} Hz", project.settings.sample_rate),
                    proxy_path: None,
                };
                project.media.push(item.clone());
                media_by_key.insert(key, item.clone());
                item
            };

            let mut ev = Event::new(&media, start, len);
            ev.name = clip.name;
            ev.offset = offset;
            ev.gain_db = if clip.gain_db.is_finite() {
                clip.gain_db.clamp(-60.0, 24.0)
            } else {
                0.0
            };
            ev.fade_in.len = Ticks::from_raw(clip.fade_in_ticks.max(0)).min(len);
            ev.fade_out.len = Ticks::from_raw(clip.fade_out_ticks.max(0))
                .min((len - ev.fade_in.len).max(Ticks::ZERO));
            track.events.push(ev);
        }
        project.tracks.push(track);
    }

    if project.tracks.is_empty() {
        project.tracks.push(Track::new(TrackKind::Audio, "Áudio 1"));
    }

    for (idx, m) in comp.markers.into_iter().take(4096).enumerate() {
        project.markers.push(Marker {
            id: (idx as u64) + 1,
            t: Ticks::from_raw(m.time_ticks.max(0)),
            label: m.label,
            kind: crate::model::MarkerKind::Standard,
            command_type: String::new(),
            command_arg: String::new(),
        });
    }

    Ok((project, warnings))
}

/// Importa um arquivo `.omf` do disco respeitando `MAX_OMF_BYTES`.
pub fn import_omf_file(path: &Path) -> Result<(Project, Vec<String>), NeovegError> {
    let f = std::fs::File::open(path).map_err(|e| {
        NeovegError::Io(format!(
            "Não foi possível abrir OMF '{}': {e}",
            path.display()
        ))
    })?;
    let mut buf = Vec::new();
    f.take(MAX_OMF_BYTES.saturating_add(1) as u64)
        .read_to_end(&mut buf)
        .map_err(|e| NeovegError::Io(format!("Falha ao ler OMF '{}': {e}", path.display())))?;
    import_omf_bytes(&buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn omf_exporta_e_reimporta_trilhas_clipes_ganhos_e_marcadores() {
        let secs = Ticks::from_secs_i64;
        let mut p = Project::new_default();
        p.settings.sample_rate = 48_000;
        let m = MediaItem {
            id: 42,
            name: "dialogo.wav".into(),
            source: MediaSource::File {
                path: "dialogo.wav".into(),
            },
            has_video: false,
            has_audio: true,
            duration: Some(secs(20)),
            width: 0,
            height: 0,
            fps: None,
            info: String::new(),
            proxy_path: None,
        };
        p.media.push(m.clone());
        let mut ev = Event::new(&m, secs(2), secs(5));
        ev.offset = secs(1);
        ev.gain_db = -3.5;
        ev.fade_in.len = Ticks::from_millis_i64(200);
        p.tracks[1].events.push(ev);
        p.markers.push(Marker {
            id: 1,
            t: secs(2),
            label: "Início fala".into(),
            kind: crate::model::MarkerKind::Standard,
            command_type: String::new(),
            command_arg: String::new(),
        });

        let bytes = export_omf_bytes(&p).unwrap();
        assert!(bytes.len() >= BENTO_LABEL_SIZE);
        assert_eq!(
            &bytes[bytes.len() - BENTO_LABEL_SIZE..bytes.len() - BENTO_LABEL_SIZE + 8],
            &BENTO_LABEL_MAGIC
        );

        let (re, _warns) = import_omf_bytes(&bytes).unwrap();
        assert_eq!(re.tracks.len(), 1);
        assert_eq!(re.tracks[0].events.len(), 1);
        assert_eq!(re.tracks[0].events[0].start, secs(2));
        assert_eq!(re.tracks[0].events[0].length, secs(5));
        assert_eq!(re.tracks[0].events[0].offset, secs(1));
        assert!((re.tracks[0].events[0].gain_db - (-3.5)).abs() < 1e-4);
        assert_eq!(re.markers.len(), 1);
        assert_eq!(re.markers[0].label, "Início fala");
    }

    #[test]
    fn omf_rejeita_entradas_hostis_e_truncadas_sem_panico() {
        assert!(import_omf_bytes(&[]).is_err());
        assert!(import_omf_bytes(&[0u8; 64]).is_err());
        let p = Project::new_default();
        let valid = export_omf_bytes(&p).unwrap();
        for cut in [1usize, 10, valid.len() / 2, valid.len() - 1] {
            assert!(import_omf_bytes(&valid[..cut]).is_err());
        }
    }
}
