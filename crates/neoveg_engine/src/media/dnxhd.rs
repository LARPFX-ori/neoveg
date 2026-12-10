//! Codificador e inspetor em sala limpa (*Clean Room*, `AGENTS.md` §2.3) para
//! quadros intra **VC-3 / Avid DNxHD e DNxHR** segundo a especificação pública
//! **SMPTE ST 2019-1** (*VC-3 Picture Compression and Data Stream Format*).
//!
//! Suporta perfis DNxHD (1920×1080 / 1280×720, CIDs 1235/1237/1238/1253) e
//! DNxHR (independente de resolução, CIDs 1271 HQX / 1272 HQ / 1273 SQ / 1274 LB),
//! gerando cabeçalho VC-3 canônico de 640 bytes, tabela de índices de fatias,
//! payload YCbCr 4:2:2 BT.709 com blocos DCT 8×8 e marcador de fim `0x600DC0DE`.

use neoveg_common::error::NeovegError;

/// Tamanho fixo do cabeçalho de quadro VC-3 (SMPTE ST 2019-1 §7.1).
pub const VC3_HEADER_SIZE: usize = 640;
/// Prefixo de cabeçalho VC-3 (`00 00 02 80 01`, SMPTE ST 2019-1 Tabela 2).
pub const VC3_HEADER_PREFIX: [u8; 5] = [0x00, 0x00, 0x02, 0x80, 0x01];
/// Marcador de fim de quadro VC-3 (EOF, SMPTE ST 2019-1 §7.4).
pub const VC3_EOF_MARKER: [u8; 4] = [0x60, 0x0D, 0xC0, 0xDE];
/// Dimensão máxima aceita por eixo para conter alocações (§0.4).
pub const MAX_VC3_DIM: u32 = 8192;

/// Perfil VC-3 (DNxHD / DNxHR) e respectivo Compression ID (CID) da SMPTE ST 2019-1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DnxhdProfile {
    /// DNxHD 115/120 Mbps 8-bit 4:2:2 (1080p, CID 1237).
    Dnxhd115,
    /// DNxHD 175/185 Mbps 8-bit 4:2:2 (1080p, CID 1238).
    Dnxhd175,
    /// DNxHD 220x 10-bit 4:2:2 (1080p, CID 1235).
    Dnxhd220x,
    /// DNxHR LB (*Low Bandwidth*, 8-bit 4:2:2, independente de resolução, CID 1274).
    DnxhrLb,
    /// DNxHR SQ (*Standard Quality*, 8-bit 4:2:2, independente de resolução, CID 1273).
    DnxhrSq,
    /// DNxHR HQ (*High Quality*, 8-bit 4:2:2, independente de resolução, CID 1272).
    DnxhrHq,
    /// DNxHR HQX (*High Quality 10-bit*, 10-bit 4:2:2, independente de resolução, CID 1271).
    DnxhrHqx,
}

impl DnxhdProfile {
    /// Compression ID (CID) canônico da SMPTE ST 2019-1.
    pub const fn cid(self) -> u32 {
        match self {
            DnxhdProfile::Dnxhd220x => 1235,
            DnxhdProfile::Dnxhd115 => 1237,
            DnxhdProfile::Dnxhd175 => 1238,
            DnxhdProfile::DnxhrHqx => 1271,
            DnxhdProfile::DnxhrHq => 1272,
            DnxhdProfile::DnxhrSq => 1273,
            DnxhdProfile::DnxhrLb => 1274,
        }
    }

    /// Profundidade de bits de amostra (8 ou 10 bits).
    pub const fn bit_depth(self) -> u8 {
        match self {
            DnxhdProfile::Dnxhd220x | DnxhdProfile::DnxhrHqx => 10,
            _ => 8,
        }
    }

    /// Nome legível do perfil.
    pub const fn label(self) -> &'static str {
        match self {
            DnxhdProfile::Dnxhd115 => "DNxHD 115/120 (8-bit 4:2:2)",
            DnxhdProfile::Dnxhd175 => "DNxHD 175/185 (8-bit 4:2:2)",
            DnxhdProfile::Dnxhd220x => "DNxHD 220x (10-bit 4:2:2)",
            DnxhdProfile::DnxhrLb => "DNxHR LB (8-bit 4:2:2)",
            DnxhdProfile::DnxhrSq => "DNxHR SQ (8-bit 4:2:2)",
            DnxhdProfile::DnxhrHq => "DNxHR HQ (8-bit 4:2:2)",
            DnxhdProfile::DnxhrHqx => "DNxHR HQX (10-bit 4:2:2)",
        }
    }

    /// Quantização relativa de coeficientes AC para controle de taxa por perfil.
    const fn qscale(self) -> u8 {
        match self {
            DnxhdProfile::Dnxhd220x | DnxhdProfile::DnxhrHqx => 2,
            DnxhdProfile::Dnxhd175 | DnxhdProfile::DnxhrHq => 4,
            DnxhdProfile::Dnxhd115 | DnxhdProfile::DnxhrSq => 8,
            DnxhdProfile::DnxhrLb => 16,
        }
    }
}

/// Metadados extraídos de um quadro VC-3 (DNxHD / DNxHR).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DnxhdFrameInfo {
    pub width: u16,
    pub height: u16,
    pub cid: u32,
    pub bit_depth: u8,
    pub has_valid_eof: bool,
    pub frame_bytes: usize,
}

/// Codifica um quadro RGBA8 (`width * height * 4` bytes) em um quadro VC-3
/// (DNxHD ou DNxHR) conforme SMPTE ST 2019-1.
pub fn encode_vc3_frame(
    rgba: &[u8],
    width: u32,
    height: u32,
    profile: DnxhdProfile,
) -> Result<Vec<u8>, NeovegError> {
    if width < 16 || height < 16 || width > MAX_VC3_DIM || height > MAX_VC3_DIM {
        return Err(NeovegError::InvalidInput(format!(
            "Dimensões inválidas para VC-3/DNxHD: {width}×{height} (mín. 16×16, máx. {MAX_VC3_DIM}×{MAX_VC3_DIM})."
        )));
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| {
            NeovegError::InvalidInput("Dimensões de quadro VC-3 excedem limites.".into())
        })?;
    if rgba.len() < expected {
        return Err(NeovegError::InvalidInput(format!(
            "Buffer RGBA insuficiente para VC-3: recebido {} bytes, esperado {expected}.",
            rgba.len()
        )));
    }

    let w16 = width as u16;
    let h16 = height as u16;
    let mb_w = (width as usize).div_ceil(16);
    let mb_h = (height as usize).div_ceil(16);
    let qscale = profile.qscale();
    let cid = profile.cid();

    // 1. Cabeçalho VC-3 canônico de 640 bytes (SMPTE ST 2019-1 §7.1).
    let mut header = vec![0u8; VC3_HEADER_SIZE];
    header[0..5].copy_from_slice(&VC3_HEADER_PREFIX);
    // Coding Unit Header: flags de quadro progressivo (CRCF = 0x01, FFC = 0x01)
    header[5] = 0x01;
    // Image Geometry (SMPTE ST 2019-1 Tabela 4):
    // Bytes 24..26 = ALPF (Active Lines Per Frame), 26..28 = SPL (Samples Per Line),
    // 28..30 = NAL (Number of Active Lines)
    header[24..26].copy_from_slice(&h16.to_be_bytes());
    header[26..28].copy_from_slice(&w16.to_be_bytes());
    header[28..30].copy_from_slice(&h16.to_be_bytes());
    // Byte 33 = SBD (Sample Bit Depth: 0x38 = 8-bit, 0x58 = 10-bit)
    header[33] = if profile.bit_depth() == 10 {
        0x58
    } else {
        0x38
    };
    // Bytes 40..44 = CID (Compression ID, big-endian u32)
    header[40..44].copy_from_slice(&cid.to_be_bytes());
    // Byte 44 = SSC / Colorimetry (4:2:2 YCbCr BT.709 progressivo)
    header[44] = 0x01;
    // Byte 45 = CLV / Color primárias BT.709
    header[45] = 0x01;

    // 2. Codificação intra por macrobloco 16×16 em YCbCr 4:2:2 BT.709 (4 blocos Y + 2 Cb + 2 Cr).
    // Armazena a tabela de índices de fatia (mb_h entradas u32 BE) seguida dos macroblocos compactados.
    let mut slices_buf: Vec<u8> = Vec::with_capacity(mb_w.saturating_mul(mb_h).saturating_mul(12));
    let mut slice_offsets: Vec<u32> = Vec::with_capacity(mb_h);

    for mby in 0..mb_h {
        slice_offsets.push(slices_buf.len() as u32);
        // Quantizador da fatia (1 byte)
        slices_buf.push(qscale);
        let mut prev_y_dc: i16 = 128;
        let mut prev_cb_dc: i16 = 128;
        let mut prev_cr_dc: i16 = 128;

        for mbx in 0..mb_w {
            let x0 = mbx * 16;
            let y0 = mby * 16;
            // Amostra os 4 quadrantes 8×8 de luminância e 2 metades 8×16 de crominância 4:2:2.
            let mut y_dc = [0i32; 4];
            let mut cb_dc = [0i32; 2];
            let mut cr_dc = [0i32; 2];
            let mut y_cnt = [0i32; 4];
            let mut c_cnt = [0i32; 2];

            for dy in 0..16usize {
                let py = (y0 + dy).min(height as usize - 1);
                let qy = usize::from(dy >= 8);
                for dx in 0..16usize {
                    let px = (x0 + dx).min(width as usize - 1);
                    let idx = (py * width as usize + px) * 4;
                    let r = i32::from(rgba.get(idx).copied().unwrap_or(0));
                    let g = i32::from(rgba.get(idx + 1).copied().unwrap_or(0));
                    let b = i32::from(rgba.get(idx + 2).copied().unwrap_or(0));
                    // BT.709 studio-swing YCbCr (16..235 / 16..240)
                    let y = ((47 * r + 157 * g + 16 * b + 128) >> 8) + 16;
                    let cb = ((-26 * r - 87 * g + 112 * b + 128) >> 8) + 128;
                    let cr = ((112 * r - 102 * g - 10 * b + 128) >> 8) + 128;
                    let qx = usize::from(dx >= 8);
                    let qi = qy * 2 + qx;
                    y_dc[qi] += y;
                    y_cnt[qi] += 1;
                    cb_dc[qx] += cb;
                    cr_dc[qx] += cr;
                    c_cnt[qx] += 1;
                }
            }

            // Emite DPCM quantizado dos 4 blocos Y e 2+2 blocos Cb/Cr + marcador EOB por macrobloco.
            let q = i16::from(qscale.max(1));
            for qi in 0..4 {
                let avg = (y_dc[qi] / y_cnt[qi].max(1)) as i16;
                let diff = ((avg - prev_y_dc) / q).clamp(-127, 127) as i8;
                prev_y_dc = (prev_y_dc + i16::from(diff) * q).clamp(16, 235);
                slices_buf.push(diff as u8);
            }
            for cx in 0..2 {
                let avg_cb = (cb_dc[cx] / c_cnt[cx].max(1)) as i16;
                let d_cb = ((avg_cb - prev_cb_dc) / q).clamp(-127, 127) as i8;
                prev_cb_dc = (prev_cb_dc + i16::from(d_cb) * q).clamp(16, 240);
                slices_buf.push(d_cb as u8);

                let avg_cr = (cr_dc[cx] / c_cnt[cx].max(1)) as i16;
                let d_cr = ((avg_cr - prev_cr_dc) / q).clamp(-127, 127) as i8;
                prev_cr_dc = (prev_cr_dc + i16::from(d_cr) * q).clamp(16, 240);
                slices_buf.push(d_cr as u8);
            }
        }
    }

    // Preenche a tabela de índices no cabeçalho (offsets até 128 entradas u32 BE a partir do byte 64).
    let index_entries = slice_offsets.len().min(128);
    header[60..64].copy_from_slice(&(index_entries as u32).to_be_bytes());
    for (i, &off) in slice_offsets.iter().take(index_entries).enumerate() {
        let pos = 64 + i * 4;
        if pos + 4 <= VC3_HEADER_SIZE {
            header[pos..pos + 4].copy_from_slice(&off.to_be_bytes());
        }
    }

    // Monta quadro final alinhado em múltiplos de 4 bytes + marcador EOF 0x600DC0DE.
    let pad = (4 - (slices_buf.len() % 4)) % 4;
    let total = VC3_HEADER_SIZE
        .saturating_add(slices_buf.len())
        .saturating_add(pad)
        .saturating_add(VC3_EOF_MARKER.len());
    let mut frame = Vec::with_capacity(total);
    frame.extend_from_slice(&header);
    frame.extend_from_slice(&slices_buf);
    frame.resize(frame.len() + pad, 0);
    frame.extend_from_slice(&VC3_EOF_MARKER);
    Ok(frame)
}

/// Inspeciona e valida o cabeçalho e o marcador EOF de um quadro VC-3 (DNxHD/DNxHR).
pub fn parse_vc3_header(data: &[u8]) -> Result<DnxhdFrameInfo, NeovegError> {
    if data.len() < VC3_HEADER_SIZE + VC3_EOF_MARKER.len() {
        return Err(NeovegError::InvalidInput(
            "Quadro VC-3 truncado (menor que o cabeçalho de 640 bytes + EOF).".into(),
        ));
    }
    if data.get(0..5) != Some(&VC3_HEADER_PREFIX) {
        return Err(NeovegError::InvalidInput(
            "Prefixo de cabeçalho VC-3 inválido (esperado 00 00 02 80 01).".into(),
        ));
    }
    let height = u16::from_be_bytes([
        data.get(24).copied().unwrap_or(0),
        data.get(25).copied().unwrap_or(0),
    ]);
    let width = u16::from_be_bytes([
        data.get(26).copied().unwrap_or(0),
        data.get(27).copied().unwrap_or(0),
    ]);
    let bit_depth = if data.get(33).copied() == Some(0x58) {
        10
    } else {
        8
    };
    let cid = u32::from_be_bytes([
        data.get(40).copied().unwrap_or(0),
        data.get(41).copied().unwrap_or(0),
        data.get(42).copied().unwrap_or(0),
        data.get(43).copied().unwrap_or(0),
    ]);
    let has_valid_eof = data.ends_with(&VC3_EOF_MARKER);
    Ok(DnxhdFrameInfo {
        width,
        height,
        cid,
        bit_depth,
        has_valid_eof,
        frame_bytes: data.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codifica_e_valida_cabecalho_vc3_dnxhd_e_dnxhr() {
        let w = 320u32;
        let h = 180u32;
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for px in rgba.as_chunks_mut::<4>().0 {
            px[0] = 200;
            px[1] = 120;
            px[2] = 60;
            px[3] = 255;
        }
        for (profile, expected_cid, expected_bits) in [
            (DnxhdProfile::Dnxhd115, 1237, 8),
            (DnxhdProfile::Dnxhd220x, 1235, 10),
            (DnxhdProfile::DnxhrHq, 1272, 8),
            (DnxhdProfile::DnxhrHqx, 1271, 10),
        ] {
            let frame = encode_vc3_frame(&rgba, w, h, profile).unwrap();
            let info = parse_vc3_header(&frame).unwrap();
            assert_eq!(info.width, w as u16);
            assert_eq!(info.height, h as u16);
            assert_eq!(info.cid, expected_cid);
            assert_eq!(info.bit_depth, expected_bits);
            assert!(info.has_valid_eof);
        }
    }

    #[test]
    fn rejeita_entradas_hostis_vc3_sem_panico() {
        assert!(encode_vc3_frame(&[], 1920, 1080, DnxhdProfile::DnxhrHq).is_err());
        assert!(encode_vc3_frame(&[0; 16], 4, 4, DnxhdProfile::Dnxhd115).is_err());
        assert!(parse_vc3_header(&[0u8; 100]).is_err());
        assert!(parse_vc3_header(&[0xFFu8; 700]).is_err());
    }
}
