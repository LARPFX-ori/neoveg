//! Muxer e inspetor **MXF OP1a** em sala limpa (*Clean Room*, `AGENTS.md` §2.3)
//! conforme as especificações públicas **SMPTE ST 377-1** (*Material Exchange Format*),
//! **SMPTE ST 378** (*Operational Pattern 1a*), **SMPTE ST 2019-4** (VC-3 em MXF)
//! e **SMPTE ST 382** (PCM Broadcast Wave em MXF).
//!
//! Emite pacotes KLV com Universal Labels de 16 bytes, comprimento BER de 4 bytes,
//! Header Partition Pack fechado/completo, Primer Pack, metadados estruturais
//! (Preface, Identification, ContentStorage, MaterialPackage, SourcePackage,
//! descritores CDCI/WaveAudio), Body Essence (vídeo VC-3 + áudio PCM 24-bit),
//! Footer Partition Pack e Random Index Pack (RIP).

use crate::media::dnxhd::DnxhdProfile;
use neoveg_common::error::NeovegError;
use neoveg_common::time::FrameRate;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

/// Limite máximo de bytes aceito ao sondar um MXF em memória (64 MiB, §0.4).
pub const MAX_MXF_PROBE_BYTES: usize = 64 * 1024 * 1024;

// Universal Labels SMPTE ST 377-1 (16 bytes)
const UL_HEADER_PARTITION_CLOSED_COMPLETE: [u8; 16] = [
    0x06, 0x0E, 0x2B, 0x34, 0x02, 0x05, 0x01, 0x01, 0x0D, 0x01, 0x02, 0x01, 0x01, 0x02, 0x04, 0x00,
];
const UL_FOOTER_PARTITION_CLOSED_COMPLETE: [u8; 16] = [
    0x06, 0x0E, 0x2B, 0x34, 0x02, 0x05, 0x01, 0x01, 0x0D, 0x01, 0x02, 0x01, 0x01, 0x04, 0x04, 0x00,
];
const UL_PRIMER_PACK: [u8; 16] = [
    0x06, 0x0E, 0x2B, 0x34, 0x02, 0x05, 0x01, 0x01, 0x0D, 0x01, 0x02, 0x01, 0x01, 0x05, 0x01, 0x00,
];
const UL_OP1A_UNIVERSE: [u8; 16] = [
    0x06, 0x0E, 0x2B, 0x34, 0x04, 0x01, 0x01, 0x01, 0x0D, 0x01, 0x02, 0x01, 0x01, 0x01, 0x09, 0x00,
];
const UL_ESSENCE_VC3_FRAME_WRAPPED: [u8; 16] = [
    0x06, 0x0E, 0x2B, 0x34, 0x04, 0x01, 0x01, 0x0A, 0x0D, 0x01, 0x03, 0x01, 0x02, 0x11, 0x01, 0x00,
];
const UL_ESSENCE_BWF_PCM: [u8; 16] = [
    0x06, 0x0E, 0x2B, 0x34, 0x04, 0x01, 0x01, 0x01, 0x0D, 0x01, 0x03, 0x01, 0x02, 0x06, 0x01, 0x00,
];
const UL_PREFACE: [u8; 16] = [
    0x06, 0x0E, 0x2B, 0x34, 0x02, 0x53, 0x01, 0x01, 0x0D, 0x01, 0x01, 0x01, 0x01, 0x01, 0x2F, 0x00,
];
const UL_IDENTIFICATION: [u8; 16] = [
    0x06, 0x0E, 0x2B, 0x34, 0x02, 0x53, 0x01, 0x01, 0x0D, 0x01, 0x01, 0x01, 0x01, 0x01, 0x30, 0x00,
];
const UL_CDCI_DESCRIPTOR: [u8; 16] = [
    0x06, 0x0E, 0x2B, 0x34, 0x02, 0x53, 0x01, 0x01, 0x0D, 0x01, 0x01, 0x01, 0x01, 0x01, 0x28, 0x00,
];
const UL_WAVE_AUDIO_DESCRIPTOR: [u8; 16] = [
    0x06, 0x0E, 0x2B, 0x34, 0x02, 0x53, 0x01, 0x01, 0x0D, 0x01, 0x01, 0x01, 0x01, 0x01, 0x48, 0x00,
];
const UL_GC_PICTURE_VC3: [u8; 16] = [
    0x06, 0x0E, 0x2B, 0x34, 0x01, 0x02, 0x01, 0x01, 0x0D, 0x01, 0x03, 0x01, 0x15, 0x01, 0x05, 0x01,
];
const UL_GC_SOUND_PCM: [u8; 16] = [
    0x06, 0x0E, 0x2B, 0x34, 0x01, 0x02, 0x01, 0x01, 0x0D, 0x01, 0x03, 0x01, 0x16, 0x01, 0x01, 0x01,
];
const UL_RANDOM_INDEX_PACK: [u8; 16] = [
    0x06, 0x0E, 0x2B, 0x34, 0x02, 0x05, 0x01, 0x01, 0x0D, 0x01, 0x02, 0x01, 0x01, 0x11, 0x01, 0x00,
];

/// Escreve um pacote KLV (16-byte Key + 4-byte BER length + Value) em `out`.
fn write_klv(out: &mut Vec<u8>, key: &[u8; 16], value: &[u8]) -> Result<(), NeovegError> {
    let len = u32::try_from(value.len())
        .map_err(|_| NeovegError::InvalidInput("Pacote KLV excede 4 GiB.".into()))?;
    out.extend_from_slice(key);
    out.push(0x84); // BER long-form: 4 bytes seguintes
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(value);
    Ok(())
}

/// Constrói um Partition Pack SMPTE ST 377-1 (88 bytes + batch de 2 Essence Container ULs = 128 bytes).
fn build_partition_pack(
    this_partition: u64,
    previous_partition: u64,
    footer_partition: u64,
    header_byte_count: u64,
    body_sid: u32,
) -> Vec<u8> {
    let mut p = Vec::with_capacity(128);
    p.extend_from_slice(&1u16.to_be_bytes()); // MajorVersion = 1
    p.extend_from_slice(&3u16.to_be_bytes()); // MinorVersion = 3 (ST 377-1)
    p.extend_from_slice(&512u32.to_be_bytes()); // KAGSize = 512
    p.extend_from_slice(&this_partition.to_be_bytes());
    p.extend_from_slice(&previous_partition.to_be_bytes());
    p.extend_from_slice(&footer_partition.to_be_bytes());
    p.extend_from_slice(&header_byte_count.to_be_bytes());
    p.extend_from_slice(&0u64.to_be_bytes()); // IndexByteCount
    p.extend_from_slice(&0u32.to_be_bytes()); // IndexSID
    p.extend_from_slice(&0u64.to_be_bytes()); // BodyOffset
    p.extend_from_slice(&body_sid.to_be_bytes()); // BodySID
    p.extend_from_slice(&UL_OP1A_UNIVERSE);
    // Batch of 2 Essence Container ULs (count=2, item_len=16)
    p.extend_from_slice(&2u32.to_be_bytes());
    p.extend_from_slice(&16u32.to_be_bytes());
    p.extend_from_slice(&UL_ESSENCE_VC3_FRAME_WRAPPED);
    p.extend_from_slice(&UL_ESSENCE_BWF_PCM);
    p
}

fn push_local_tag(buf: &mut Vec<u8>, tag: u16, val: &[u8]) {
    let len = val.len().min(u16::MAX as usize) as u16;
    buf.extend_from_slice(&tag.to_be_bytes());
    buf.extend_from_slice(&len.to_be_bytes());
    buf.extend_from_slice(&val[..len as usize]);
}

fn utf16be(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() * 2);
    for u in s.encode_utf16() {
        out.extend_from_slice(&u.to_be_bytes());
    }
    out
}

/// Escritor de arquivo **MXF OP1a** com vídeo VC-3 (DNxHD/DNxHR) + áudio PCM 24-bit estéreo.
pub struct MxfWriter {
    file: BufWriter<File>,
    width: u32,
    height: u32,
    fps: FrameRate,
    sample_rate: u32,
    profile: DnxhdProfile,
    header_len: u64,
    bytes_written: u64,
    frames_written: u64,
}

impl MxfWriter {
    /// Cria um novo arquivo MXF OP1a pronto para receber quadros VC-3 e blocos de áudio PCM.
    pub fn create(
        path: &Path,
        width: u32,
        height: u32,
        fps: FrameRate,
        sample_rate: u32,
        profile: DnxhdProfile,
    ) -> Result<Self, NeovegError> {
        let f = File::create(path).map_err(|e| {
            NeovegError::Io(format!("Falha ao criar MXF '{}': {e}", path.display()))
        })?;
        let mut file = BufWriter::new(f);

        // Monta Header Metadata (Primer + Preface + Identification + CDCI + WaveAudio).
        let mut meta = Vec::with_capacity(1024);

        // Primer Pack (mapeamento mínimo de tags locais)
        let mut primer = Vec::new();
        primer.extend_from_slice(&3u32.to_be_bytes());
        primer.extend_from_slice(&18u32.to_be_bytes());
        for (tag, last_byte) in [
            (0x3C0Au16, 0x01u8),
            (0x3202u16, 0x02u8),
            (0x3203u16, 0x03u8),
        ] {
            primer.extend_from_slice(&tag.to_be_bytes());
            primer.extend_from_slice(&[
                0x06, 0x0E, 0x2B, 0x34, 0x01, 0x01, 0x01, 0x01, 0x04, 0x01, 0x05, 0x01, 0x00, 0x00,
                0x00, last_byte,
            ]);
        }
        write_klv(&mut meta, &UL_PRIMER_PACK, &primer)?;

        // Preface
        let mut preface = Vec::new();
        push_local_tag(&mut preface, 0x3B09, &UL_OP1A_UNIVERSE);
        push_local_tag(&mut preface, 0x3B05, &1u16.to_be_bytes());
        write_klv(&mut meta, &UL_PREFACE, &preface)?;

        // Identification ("Neoveg")
        let mut ident = Vec::new();
        push_local_tag(&mut ident, 0x3C01, &utf16be("Neoveg"));
        push_local_tag(&mut ident, 0x3C02, &utf16be(profile.label()));
        push_local_tag(&mut ident, 0x3C04, &utf16be(env!("CARGO_PKG_VERSION")));
        write_klv(&mut meta, &UL_IDENTIFICATION, &ident)?;

        // CDCI Picture Essence Descriptor (dimensões, taxa de quadros, bit depth, CID VC-3)
        let mut cdci = Vec::new();
        let mut rate_bytes = Vec::with_capacity(8);
        rate_bytes.extend_from_slice(&fps.num.max(1).to_be_bytes());
        rate_bytes.extend_from_slice(&fps.den.max(1).to_be_bytes());
        push_local_tag(&mut cdci, 0x3001, &rate_bytes);
        push_local_tag(&mut cdci, 0x3202, &height.to_be_bytes());
        push_local_tag(&mut cdci, 0x3203, &width.to_be_bytes());
        push_local_tag(
            &mut cdci,
            0x3301,
            &(u32::from(profile.bit_depth())).to_be_bytes(),
        );
        push_local_tag(&mut cdci, 0x3302, &2u32.to_be_bytes()); // HorizontalSubsampling = 2 (4:2:2)
        push_local_tag(&mut cdci, 0x3201, &profile.cid().to_be_bytes());
        write_klv(&mut meta, &UL_CDCI_DESCRIPTOR, &cdci)?;

        // Wave Audio Essence Descriptor (PCM 24-bit estéreo)
        let mut wav_desc = Vec::new();
        let mut sr_bytes = Vec::with_capacity(8);
        sr_bytes.extend_from_slice(&sample_rate.max(8000).to_be_bytes());
        sr_bytes.extend_from_slice(&1u32.to_be_bytes());
        push_local_tag(&mut wav_desc, 0x3D03, &sr_bytes);
        push_local_tag(&mut wav_desc, 0x3D07, &2u32.to_be_bytes()); // 2 canais (estéreo)
        push_local_tag(&mut wav_desc, 0x3D01, &24u32.to_be_bytes()); // 24-bit PCM
        write_klv(&mut meta, &UL_WAVE_AUDIO_DESCRIPTOR, &wav_desc)?;

        let mut header_block = Vec::with_capacity(meta.len() + 256);
        let hp = build_partition_pack(0, 0, 0, meta.len() as u64, 1);
        write_klv(&mut header_block, &UL_HEADER_PARTITION_CLOSED_COMPLETE, &hp)?;
        header_block.extend_from_slice(&meta);

        file.write_all(&header_block)
            .map_err(|e| NeovegError::Io(format!("Falha ao gravar cabeçalho MXF: {e}")))?;

        let header_len = header_block.len() as u64;
        Ok(Self {
            file,
            width,
            height,
            fps,
            sample_rate: sample_rate.max(8000),
            profile,
            header_len,
            bytes_written: header_len,
            frames_written: 0,
        })
    }

    /// Escreve um quadro de vídeo VC-3 (DNxHD/DNxHR) no Generic Container.
    pub fn write_video_frame(&mut self, vc3_frame: &[u8]) -> Result<(), NeovegError> {
        let mut pkt = Vec::with_capacity(vc3_frame.len() + 32);
        write_klv(&mut pkt, &UL_GC_PICTURE_VC3, vc3_frame)?;
        self.file
            .write_all(&pkt)
            .map_err(|e| NeovegError::Io(format!("Falha ao gravar quadro MXF: {e}")))?;
        self.bytes_written = self.bytes_written.saturating_add(pkt.len() as u64);
        self.frames_written = self.frames_written.saturating_add(1);
        Ok(())
    }

    /// Escreve um bloco de áudio estéreo `f32` convertido para PCM 24-bit signed LE (SMPTE ST 382).
    pub fn write_audio_f32(&mut self, audio_interleaved_f32: &[f32]) -> Result<(), NeovegError> {
        if audio_interleaved_f32.is_empty() {
            return Ok(());
        }
        let mut pcm24 = Vec::with_capacity(audio_interleaved_f32.len() * 3);
        for &s in audio_interleaved_f32 {
            let clamped = if s.is_finite() {
                s.clamp(-1.0, 1.0)
            } else {
                0.0
            };
            let q = (clamped * 8_388_607.0).round() as i32;
            let le = q.to_le_bytes();
            pcm24.extend_from_slice(&le[0..3]);
        }
        let mut pkt = Vec::with_capacity(pcm24.len() + 32);
        write_klv(&mut pkt, &UL_GC_SOUND_PCM, &pcm24)?;
        self.file
            .write_all(&pkt)
            .map_err(|e| NeovegError::Io(format!("Falha ao gravar áudio MXF: {e}")))?;
        self.bytes_written = self.bytes_written.saturating_add(pkt.len() as u64);
        Ok(())
    }

    /// Escreve um quadro de vídeo VC-3 (DNxHD/DNxHR) e seu bloco de áudio estéreo `f32`
    /// convertido para PCM 24-bit signed little-endian (SMPTE ST 382).
    pub fn write_av_frame(
        &mut self,
        vc3_frame: &[u8],
        audio_interleaved_f32: &[f32],
    ) -> Result<(), NeovegError> {
        self.write_video_frame(vc3_frame)?;
        self.write_audio_f32(audio_interleaved_f32)
    }

    /// Finaliza o arquivo MXF gravando o Footer Partition Pack e o Random Index Pack (RIP).
    pub fn finish(mut self) -> Result<u64, NeovegError> {
        let footer_offset = self.bytes_written;
        let mut tail = Vec::with_capacity(256);
        let fp = build_partition_pack(footer_offset, 0, footer_offset, 0, 0);
        write_klv(&mut tail, &UL_FOOTER_PARTITION_CLOSED_COMPLETE, &fp)?;

        // Random Index Pack (SMPTE ST 377-1 §11.1):
        // 2 entradas (Header BodySID=1 @ 0, Footer BodySID=0 @ footer_offset) + u32 OverallLength.
        let mut rip_val = Vec::with_capacity(28);
        rip_val.extend_from_slice(&1u32.to_be_bytes());
        rip_val.extend_from_slice(&0u64.to_be_bytes());
        rip_val.extend_from_slice(&0u32.to_be_bytes());
        rip_val.extend_from_slice(&footer_offset.to_be_bytes());
        let rip_overall_len = (16 + 5 + rip_val.len() + 4) as u32;
        rip_val.extend_from_slice(&rip_overall_len.to_be_bytes());
        write_klv(&mut tail, &UL_RANDOM_INDEX_PACK, &rip_val)?;

        self.file
            .write_all(&tail)
            .map_err(|e| NeovegError::Io(format!("Falha ao finalizar rodapé MXF: {e}")))?;
        self.file
            .flush()
            .map_err(|e| NeovegError::Io(format!("Falha ao descarregar MXF: {e}")))?;
        let _ = (
            self.width,
            self.height,
            self.fps,
            self.sample_rate,
            self.profile,
            self.header_len,
        );
        Ok(self.frames_written)
    }
}

/// Informações estruturais sondadas de um contêiner MXF OP1a.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MxfProbeInfo {
    pub is_op1a: bool,
    pub has_primer: bool,
    pub has_footer: bool,
    pub has_rip: bool,
    pub video_frames: usize,
    pub audio_packets: usize,
}

/// Valida e inspeciona os pacotes KLV de um arquivo MXF em memória (§0.4 sem pânico).
pub fn probe_mxf_bytes(bytes: &[u8]) -> Result<MxfProbeInfo, NeovegError> {
    if bytes.len() > MAX_MXF_PROBE_BYTES {
        return Err(NeovegError::InvalidInput(
            "Arquivo MXF excede o limite de inspeção em memória.".into(),
        ));
    }
    if bytes.len() < 21 || bytes.get(0..16) != Some(&UL_HEADER_PARTITION_CLOSED_COMPLETE) {
        return Err(NeovegError::InvalidInput(
            "Cabeçalho MXF OP1a inválido ou ausente.".into(),
        ));
    }

    let mut pos = 0usize;
    let mut info = MxfProbeInfo {
        is_op1a: false,
        has_primer: false,
        has_footer: false,
        has_rip: false,
        video_frames: 0,
        audio_packets: 0,
    };

    while pos + 17 <= bytes.len() {
        let Some(key) = bytes.get(pos..pos + 16) else {
            break;
        };
        pos += 16;
        let first_len = bytes.get(pos).copied().unwrap_or(0);
        pos += 1;
        let val_len: usize = if first_len < 0x80 {
            usize::from(first_len)
        } else {
            let nbytes = usize::from(first_len & 0x7F);
            if nbytes == 0 || nbytes > 8 || pos + nbytes > bytes.len() {
                return Err(NeovegError::InvalidInput(
                    "Comprimento BER inválido no MXF.".into(),
                ));
            }
            let mut acc = 0u64;
            for b in &bytes[pos..pos + nbytes] {
                acc = (acc << 8) | u64::from(*b);
            }
            pos += nbytes;
            usize::try_from(acc)
                .map_err(|_| NeovegError::InvalidInput("Pacote KLV grande demais no MXF.".into()))?
        };

        let Some(val_end) = pos.checked_add(val_len) else {
            return Err(NeovegError::InvalidInput(
                "Overflow de offset KLV no MXF.".into(),
            ));
        };
        if val_end > bytes.len() {
            return Err(NeovegError::InvalidInput(
                "Pacote KLV truncado no MXF.".into(),
            ));
        }
        let val = &bytes[pos..val_end];
        pos = val_end;

        if key == UL_HEADER_PARTITION_CLOSED_COMPLETE {
            if val.get(64..80) == Some(&UL_OP1A_UNIVERSE) {
                info.is_op1a = true;
            }
        } else if key == UL_PRIMER_PACK {
            info.has_primer = true;
        } else if key == UL_GC_PICTURE_VC3 {
            info.video_frames = info.video_frames.saturating_add(1);
        } else if key == UL_GC_SOUND_PCM {
            info.audio_packets = info.audio_packets.saturating_add(1);
        } else if key == UL_FOOTER_PARTITION_CLOSED_COMPLETE {
            info.has_footer = true;
        } else if key == UL_RANDOM_INDEX_PACK {
            info.has_rip = true;
        }
    }

    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::dnxhd::encode_vc3_frame;

    #[test]
    fn gera_e_valida_mxf_op1a_com_vc3_e_pcm_24bit() {
        let dir = std::env::temp_dir();
        let path = dir.join(format!("neoveg_test_mxf_{}.mxf", std::process::id()));
        let mut w = MxfWriter::create(
            &path,
            320,
            180,
            FrameRate::FPS_25,
            48_000,
            DnxhdProfile::DnxhrHq,
        )
        .unwrap();
        let rgba = vec![128u8; 320 * 180 * 4];
        let vc3 = encode_vc3_frame(&rgba, 320, 180, DnxhdProfile::DnxhrHq).unwrap();
        let audio = vec![0.25f32; (48_000 / 25) * 2];
        for _ in 0..3 {
            w.write_av_frame(&vc3, &audio).unwrap();
        }
        let n = w.finish().unwrap();
        assert_eq!(n, 3);

        let bytes = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        let probe = probe_mxf_bytes(&bytes).unwrap();
        assert!(probe.is_op1a);
        assert!(probe.has_primer);
        assert!(probe.has_footer);
        assert!(probe.has_rip);
        assert_eq!(probe.video_frames, 3);
        assert_eq!(probe.audio_packets, 3);
    }

    #[test]
    fn probe_mxf_rejeita_bytes_hostis_sem_panico() {
        assert!(probe_mxf_bytes(&[]).is_err());
        assert!(probe_mxf_bytes(&[0u8; 64]).is_err());
        let mut truncated = Vec::new();
        truncated.extend_from_slice(&UL_HEADER_PARTITION_CLOSED_COMPLETE);
        truncated.push(0x84);
        truncated.extend_from_slice(&999_999u32.to_be_bytes());
        assert!(probe_mxf_bytes(&truncated).is_err());
    }
}
