//! Sintaxe H.264 para a decodificação por hardware (VA-API) em Rust puro, Sala Limpa.
//!
//! Implementado a partir da especificação pública ITU-T H.264 (edição 08/2021):
//! - leitura de bits e Exp-Golomb (§7.2, §9.1) e remoção de bytes de prevenção de emulação (§7.4.1);
//! - `AVCDecoderConfigurationRecord` (ISO/IEC 14496-15 §5.3.3.1);
//! - SPS, PPS e cabeçalho da fatia (§7.3.2.1.1, §7.3.2.2, §7.3.3);
//! - contagem de ordem de imagem tipos 0 e 2 (§8.2.1.1, §8.2.1.3);
//! - listas de referência e sua modificação (§8.2.4) e marcação de referências (§8.2.5).
//!
//! Só quadros (sem campos), 4:2:0 de 8 bits, sem FMO e com matriz de quantização plana;
//! o resto retorna erro recuperável. O decodificador não envia nada ao driver: devolve
//! um [`PicturePlan`] que `vaapi.rs` traduz para os buffers VA.

use anyhow::{anyhow, bail, Result};

const MAX_SPS: usize = 32;
const MAX_PPS: usize = 256;
/// Máximo de quadros de referência (`max_num_ref_frames`, §A.3.1).
pub const MAX_REF_FRAMES: usize = 16;
/// Máximo de entradas ativas por lista de referência (`num_ref_idx_lX_active_minus1 <= 31`).
const MAX_ACTIVE_REFS: usize = 32;
/// Limite de operações de modificação de lista ou de marcação por fatia (§0.5).
const MAX_SYNTAX_LOOP: usize = 66;

pub struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> BitReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub fn pos(&self) -> usize {
        self.pos
    }

    fn bit(&mut self) -> Result<u32> {
        let byte = *self
            .data
            .get(self.pos / 8)
            .ok_or_else(|| anyhow!("fluxo H.264 truncado"))?;
        self.pos += 1;
        Ok(u32::from((byte >> (7 - (self.pos - 1) % 8)) & 1))
    }

    fn bits(&mut self, n: u32) -> Result<u32> {
        if n > 32 {
            bail!("leitura de {n} bits H.264");
        }
        let mut v: u64 = 0;
        for _ in 0..n {
            v = (v << 1) | u64::from(self.bit()?);
        }
        u32::try_from(v).map_err(|_| anyhow!("campo H.264 fora de u32"))
    }

    fn flag(&mut self) -> Result<bool> {
        Ok(self.bit()? == 1)
    }

    fn ue(&mut self) -> Result<u32> {
        let mut zeros = 0u32;
        while self.bit()? == 0 {
            zeros += 1;
            if zeros > 31 {
                bail!("Exp-Golomb H.264 inválido");
            }
        }
        let rest = u64::from(self.bits(zeros)?);
        u32::try_from((1u64 << zeros) - 1 + rest).map_err(|_| anyhow!("Exp-Golomb fora de u32"))
    }

    fn se(&mut self) -> Result<i32> {
        let k = i64::from(self.ue()?);
        let v = if k % 2 == 1 { (k + 1) / 2 } else { -(k / 2) };
        i32::try_from(v).map_err(|_| anyhow!("Exp-Golomb com sinal fora de i32"))
    }

    /// `more_rbsp_data()` (§7.2): há bits antes do `rbsp_stop_one_bit`.
    fn more_rbsp_data(&self) -> bool {
        let Some(last) = self.data.iter().rposition(|&b| b != 0) else {
            return false;
        };
        let stop = last * 8 + 7 - self.data[last].trailing_zeros() as usize;
        self.pos < stop
    }
}

/// Remove os bytes `0x03` de prevenção de emulação (§7.4.1).
pub fn unescape(nal: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(nal.len());
    let mut zeros = 0;
    for &b in nal {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

pub struct AvcConfig {
    pub nal_length_size: usize,
    pub sps: Vec<Vec<u8>>,
    pub pps: Vec<Vec<u8>>,
}

/// `AVCDecoderConfigurationRecord` (`avcC` do MP4 ou `CodecPrivate` do Matroska).
pub fn parse_avcc(extra: &[u8]) -> Result<AvcConfig> {
    let get = |i: usize| {
        extra
            .get(i)
            .copied()
            .ok_or_else(|| anyhow!("avcC truncado"))
    };
    if get(0)? != 1 {
        bail!("versão de avcC não suportada");
    }
    let nal_length_size = usize::from(get(4)? & 3) + 1;
    let mut pos = 5;
    let read_list = |count: usize, pos: &mut usize| -> Result<Vec<Vec<u8>>> {
        let mut v = Vec::new();
        for _ in 0..count {
            let len = usize::from(u16::from_be_bytes([get(*pos)?, get(*pos + 1)?]));
            let nal = extra
                .get(*pos + 2..*pos + 2 + len)
                .ok_or_else(|| anyhow!("NAL do avcC fora do registro"))?;
            v.push(nal.to_vec());
            *pos += 2 + len;
        }
        Ok(v)
    };
    let nsps = usize::from(get(pos)? & 0x1f);
    pos += 1;
    let sps = read_list(nsps, &mut pos)?;
    let npps = usize::from(get(pos)?);
    pos += 1;
    let pps = read_list(npps, &mut pos)?;
    Ok(AvcConfig {
        nal_length_size,
        sps,
        pps,
    })
}

/// Separa as NALs de uma amostra com prefixo de tamanho (formato AVCC).
pub fn split_nals(data: &[u8], len_size: usize) -> Result<Vec<&[u8]>> {
    if !(1..=4).contains(&len_size) {
        bail!("tamanho de prefixo NAL inválido ({len_size})");
    }
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < data.len() {
        let head = data
            .get(pos..pos + len_size)
            .ok_or_else(|| anyhow!("prefixo NAL truncado"))?;
        let len = head.iter().fold(0usize, |a, &b| (a << 8) | usize::from(b));
        pos += len_size;
        let nal = data
            .get(pos..pos.saturating_add(len))
            .ok_or_else(|| anyhow!("NAL além do fim da amostra"))?;
        if !nal.is_empty() {
            out.push(nal);
        }
        pos += len;
    }
    Ok(out)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sps {
    pub profile_idc: u8,
    pub constraint_flags: u8,
    pub level_idc: u8,
    pub sps_id: u32,
    pub chroma_format_idc: u32,
    pub log2_max_frame_num_minus4: u32,
    pub pic_order_cnt_type: u32,
    pub log2_max_poc_lsb_minus4: u32,
    pub max_num_ref_frames: u32,
    pub gaps_in_frame_num_allowed: bool,
    pub pic_width_in_mbs: u32,
    pub frame_height_in_mbs: u32,
    pub frame_mbs_only: bool,
    pub mb_adaptive_frame_field: bool,
    pub direct_8x8_inference: bool,
}

impl Sps {
    pub fn max_frame_num(&self) -> i64 {
        1i64 << (self.log2_max_frame_num_minus4 + 4)
    }
}

/// Analisa uma NAL de SPS (com o byte de cabeçalho, já sem prevenção de emulação).
pub fn parse_sps(rbsp: &[u8]) -> Result<Sps> {
    let mut r = BitReader::new(rbsp);
    r.bits(8)?;
    let profile_idc = r.bits(8)? as u8;
    let constraint_flags = r.bits(8)? as u8;
    let level_idc = r.bits(8)? as u8;
    let sps_id = r.ue()?;
    if sps_id as usize >= MAX_SPS {
        bail!("seq_parameter_set_id {sps_id} inválido");
    }
    let mut chroma_format_idc = 1;
    if matches!(
        profile_idc,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
    ) {
        chroma_format_idc = r.ue()?;
        if chroma_format_idc == 3 {
            r.flag()?;
        }
        let depth_luma = r.ue()?;
        let depth_chroma = r.ue()?;
        r.flag()?;
        if r.flag()? {
            // shortcut: matrizes de quantização explícitas recusadas; implementar se aparecerem em mídia real.
            bail!("H.264 com matriz de quantização no SPS não suportado");
        }
        if depth_luma != 0 || depth_chroma != 0 {
            bail!("H.264 com mais de 8 bits não suportado");
        }
    }
    if chroma_format_idc != 1 {
        bail!("H.264 fora de 4:2:0 não suportado");
    }
    let log2_max_frame_num_minus4 = r.ue()?;
    if log2_max_frame_num_minus4 > 12 {
        bail!("log2_max_frame_num inválido");
    }
    let pic_order_cnt_type = r.ue()?;
    let mut log2_max_poc_lsb_minus4 = 0;
    match pic_order_cnt_type {
        0 => {
            log2_max_poc_lsb_minus4 = r.ue()?;
            if log2_max_poc_lsb_minus4 > 12 {
                bail!("log2_max_pic_order_cnt_lsb inválido");
            }
        }
        2 => {}
        // shortcut: POC tipo 1 é raro em câmeras e codificadores comuns; implementar §8.2.1.2 se aparecer.
        _ => bail!("H.264 com pic_order_cnt_type {pic_order_cnt_type} não suportado"),
    }
    let max_num_ref_frames = r.ue()?;
    if max_num_ref_frames as usize > MAX_REF_FRAMES {
        bail!("max_num_ref_frames {max_num_ref_frames} inválido");
    }
    let gaps_in_frame_num_allowed = r.flag()?;
    let pic_width_in_mbs = r.ue()?.saturating_add(1);
    let map_units = r.ue()?.saturating_add(1);
    let frame_mbs_only = r.flag()?;
    let mb_adaptive_frame_field = if frame_mbs_only { false } else { r.flag()? };
    let direct_8x8_inference = r.flag()?;
    let frame_height_in_mbs = map_units.saturating_mul(if frame_mbs_only { 1 } else { 2 });
    // 8192 px por lado (512 MBs) cobre o nível 6.2 (§A.3.1).
    if pic_width_in_mbs > 512 || frame_height_in_mbs > 512 {
        bail!("dimensões H.264 fora do limite");
    }
    Ok(Sps {
        profile_idc,
        constraint_flags,
        level_idc,
        sps_id,
        chroma_format_idc,
        log2_max_frame_num_minus4,
        pic_order_cnt_type,
        log2_max_poc_lsb_minus4,
        max_num_ref_frames,
        gaps_in_frame_num_allowed,
        pic_width_in_mbs,
        frame_height_in_mbs,
        frame_mbs_only,
        mb_adaptive_frame_field,
        direct_8x8_inference,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pps {
    pub pps_id: u32,
    pub sps_id: u32,
    pub entropy_coding_mode: bool,
    pub bottom_field_pic_order_in_frame_present: bool,
    pub num_ref_idx_l0_default_minus1: u32,
    pub num_ref_idx_l1_default_minus1: u32,
    pub weighted_pred: bool,
    pub weighted_bipred_idc: u32,
    pub pic_init_qp_minus26: i32,
    pub pic_init_qs_minus26: i32,
    pub chroma_qp_index_offset: i32,
    pub deblocking_filter_control_present: bool,
    pub constrained_intra_pred: bool,
    pub redundant_pic_cnt_present: bool,
    pub transform_8x8_mode: bool,
    pub second_chroma_qp_index_offset: i32,
}

/// Analisa uma NAL de PPS (com o byte de cabeçalho, já sem prevenção de emulação).
pub fn parse_pps(rbsp: &[u8]) -> Result<Pps> {
    let mut r = BitReader::new(rbsp);
    r.bits(8)?;
    let pps_id = r.ue()?;
    let sps_id = r.ue()?;
    if pps_id as usize >= MAX_PPS || sps_id as usize >= MAX_SPS {
        bail!("identificador de PPS/SPS inválido");
    }
    let entropy_coding_mode = r.flag()?;
    let bottom_field_pic_order_in_frame_present = r.flag()?;
    if r.ue()? != 0 {
        bail!("H.264 com FMO (vários grupos de fatias) não suportado");
    }
    let num_ref_idx_l0_default_minus1 = r.ue()?;
    let num_ref_idx_l1_default_minus1 = r.ue()?;
    if num_ref_idx_l0_default_minus1 >= MAX_ACTIVE_REFS as u32
        || num_ref_idx_l1_default_minus1 >= MAX_ACTIVE_REFS as u32
    {
        bail!("num_ref_idx_default inválido");
    }
    let weighted_pred = r.flag()?;
    let weighted_bipred_idc = r.bits(2)?;
    let pic_init_qp_minus26 = r.se()?;
    let pic_init_qs_minus26 = r.se()?;
    let chroma_qp_index_offset = r.se()?;
    let deblocking_filter_control_present = r.flag()?;
    let constrained_intra_pred = r.flag()?;
    let redundant_pic_cnt_present = r.flag()?;
    let mut transform_8x8_mode = false;
    let mut second_chroma_qp_index_offset = chroma_qp_index_offset;
    if r.more_rbsp_data() {
        transform_8x8_mode = r.flag()?;
        if r.flag()? {
            // shortcut: idem ao SPS, matriz de quantização explícita recusada.
            bail!("H.264 com matriz de quantização no PPS não suportado");
        }
        second_chroma_qp_index_offset = r.se()?;
    }
    if !(-26..=25).contains(&pic_init_qp_minus26)
        || !(-26..=25).contains(&pic_init_qs_minus26)
        || !(-12..=12).contains(&chroma_qp_index_offset)
        || !(-12..=12).contains(&second_chroma_qp_index_offset)
    {
        bail!("parâmetros de quantização do PPS fora do intervalo");
    }
    Ok(Pps {
        pps_id,
        sps_id,
        entropy_coding_mode,
        bottom_field_pic_order_in_frame_present,
        num_ref_idx_l0_default_minus1,
        num_ref_idx_l1_default_minus1,
        weighted_pred,
        weighted_bipred_idc,
        pic_init_qp_minus26,
        pic_init_qs_minus26,
        chroma_qp_index_offset,
        deblocking_filter_control_present,
        constrained_intra_pred,
        redundant_pic_cnt_present,
        transform_8x8_mode,
        second_chroma_qp_index_offset,
    })
}

/// Tabela de pesos de predição de uma lista (§7.3.3.2), já com os valores inferidos.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WeightTable {
    pub luma_weight: Vec<i16>,
    pub luma_offset: Vec<i16>,
    pub chroma_weight: Vec<[i16; 2]>,
    pub chroma_offset: Vec<[i16; 2]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mmco {
    UnmarkShort(u32),
    UnmarkLong(u32),
    ShortToLong(u32, u32),
    MaxLongIdx(u32),
    UnmarkAll,
    CurrentToLong(u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SliceHeader {
    pub nal_ref_idc: u8,
    pub idr: bool,
    pub first_mb_in_slice: u32,
    /// `slice_type % 5`: 0 P, 1 B, 2 I, 3 SP, 4 SI.
    pub slice_type: u8,
    pub pps_id: u32,
    pub frame_num: u32,
    pub pic_order_cnt_lsb: u32,
    pub delta_pic_order_cnt_bottom: i32,
    pub redundant_pic_cnt: u32,
    pub direct_spatial_mv_pred: bool,
    pub num_ref_idx_l0_active_minus1: u32,
    pub num_ref_idx_l1_active_minus1: u32,
    pub modifications_l0: Vec<(u32, u32)>,
    pub modifications_l1: Vec<(u32, u32)>,
    pub luma_log2_weight_denom: u32,
    pub chroma_log2_weight_denom: u32,
    pub weights: Option<[WeightTable; 2]>,
    pub long_term_reference: bool,
    pub mmco: Option<Vec<Mmco>>,
    pub cabac_init_idc: u32,
    pub slice_qp_delta: i32,
    pub disable_deblocking_filter_idc: u32,
    pub slice_alpha_c0_offset_div2: i32,
    pub slice_beta_offset_div2: i32,
    /// Bits do cabeçalho, incluindo o byte da NAL, sem prevenção de emulação.
    pub header_bits: usize,
}

impl SliceHeader {
    fn is_p(&self) -> bool {
        self.slice_type == 0 || self.slice_type == 3
    }

    fn is_b(&self) -> bool {
        self.slice_type == 1
    }
}

fn parse_modifications(r: &mut BitReader<'_>) -> Result<Vec<(u32, u32)>> {
    let mut v = Vec::new();
    if !r.flag()? {
        return Ok(v);
    }
    loop {
        let idc = r.ue()?;
        match idc {
            0..=2 => v.push((idc, r.ue()?)),
            3 => return Ok(v),
            _ => bail!("modification_of_pic_nums_idc {idc} inválido"),
        }
        if v.len() > MAX_SYNTAX_LOOP {
            bail!("modificações de lista demais");
        }
    }
}

fn parse_weights(r: &mut BitReader<'_>, n: usize, luma: u32, chroma: u32) -> Result<WeightTable> {
    let to16 = |v: i32| i16::try_from(v).map_err(|_| anyhow!("peso de predição fora do intervalo"));
    let mut t = WeightTable {
        luma_weight: vec![1 << luma; n],
        luma_offset: vec![0; n],
        chroma_weight: vec![[1 << chroma; 2]; n],
        chroma_offset: vec![[0; 2]; n],
    };
    for i in 0..n {
        if r.flag()? {
            t.luma_weight[i] = to16(r.se()?)?;
            t.luma_offset[i] = to16(r.se()?)?;
        }
        if r.flag()? {
            for j in 0..2 {
                t.chroma_weight[i][j] = to16(r.se()?)?;
                t.chroma_offset[i][j] = to16(r.se()?)?;
            }
        }
    }
    Ok(t)
}

/// Analisa o cabeçalho da fatia (§7.3.3) de uma NAL tipo 1 ou 5 sem prevenção de emulação.
pub fn parse_slice_header(
    rbsp: &[u8],
    sps: &[Option<Sps>],
    pps: &[Option<Pps>],
) -> Result<SliceHeader> {
    let mut r = BitReader::new(rbsp);
    let head = r.bits(8)?;
    let nal_ref_idc = ((head >> 5) & 3) as u8;
    let idr = head & 0x1f == 5;
    let first_mb_in_slice = r.ue()?;
    let raw_type = r.ue()?;
    if raw_type > 9 {
        bail!("slice_type {raw_type} inválido");
    }
    let slice_type = (raw_type % 5) as u8;
    let pps_id = r.ue()?;
    let p = pps
        .get(pps_id as usize)
        .and_then(Option::as_ref)
        .ok_or_else(|| anyhow!("fatia referencia PPS {pps_id} ausente"))?;
    let s = sps
        .get(p.sps_id as usize)
        .and_then(Option::as_ref)
        .ok_or_else(|| anyhow!("PPS referencia SPS {} ausente", p.sps_id))?;
    let frame_num = r.bits(s.log2_max_frame_num_minus4 + 4)?;
    if !s.frame_mbs_only && r.flag()? {
        // shortcut: campos entrelaçados (PAFF) recusados; MBAFF em quadro funciona.
        bail!("H.264 entrelaçado por campos não suportado");
    }
    if idr {
        r.ue()?;
    }
    let mut pic_order_cnt_lsb = 0;
    let mut delta_pic_order_cnt_bottom = 0;
    if s.pic_order_cnt_type == 0 {
        pic_order_cnt_lsb = r.bits(s.log2_max_poc_lsb_minus4 + 4)?;
        if p.bottom_field_pic_order_in_frame_present {
            delta_pic_order_cnt_bottom = r.se()?;
        }
    }
    let redundant_pic_cnt = if p.redundant_pic_cnt_present {
        r.ue()?
    } else {
        0
    };
    let mut h = SliceHeader {
        nal_ref_idc,
        idr,
        first_mb_in_slice,
        slice_type,
        pps_id,
        frame_num,
        pic_order_cnt_lsb,
        delta_pic_order_cnt_bottom,
        redundant_pic_cnt,
        direct_spatial_mv_pred: false,
        num_ref_idx_l0_active_minus1: 0,
        num_ref_idx_l1_active_minus1: 0,
        modifications_l0: Vec::new(),
        modifications_l1: Vec::new(),
        luma_log2_weight_denom: 0,
        chroma_log2_weight_denom: 0,
        weights: None,
        long_term_reference: false,
        mmco: None,
        cabac_init_idc: 0,
        slice_qp_delta: 0,
        disable_deblocking_filter_idc: 0,
        slice_alpha_c0_offset_div2: 0,
        slice_beta_offset_div2: 0,
        header_bits: 0,
    };
    if h.is_b() {
        h.direct_spatial_mv_pred = r.flag()?;
    }
    if h.is_p() || h.is_b() {
        h.num_ref_idx_l0_active_minus1 = p.num_ref_idx_l0_default_minus1;
        h.num_ref_idx_l1_active_minus1 = p.num_ref_idx_l1_default_minus1;
        if r.flag()? {
            h.num_ref_idx_l0_active_minus1 = r.ue()?;
            if h.is_b() {
                h.num_ref_idx_l1_active_minus1 = r.ue()?;
            }
        }
        if h.num_ref_idx_l0_active_minus1 >= MAX_ACTIVE_REFS as u32
            || h.num_ref_idx_l1_active_minus1 >= MAX_ACTIVE_REFS as u32
        {
            bail!("num_ref_idx_active inválido");
        }
        h.modifications_l0 = parse_modifications(&mut r)?;
        if h.is_b() {
            h.modifications_l1 = parse_modifications(&mut r)?;
        }
    }
    if (p.weighted_pred && h.is_p()) || (p.weighted_bipred_idc == 1 && h.is_b()) {
        h.luma_log2_weight_denom = r.ue()?;
        h.chroma_log2_weight_denom = r.ue()?;
        if h.luma_log2_weight_denom > 7 || h.chroma_log2_weight_denom > 7 {
            bail!("log2_weight_denom inválido");
        }
        let (l, c) = (h.luma_log2_weight_denom, h.chroma_log2_weight_denom);
        let w0 = parse_weights(&mut r, h.num_ref_idx_l0_active_minus1 as usize + 1, l, c)?;
        let w1 = if h.is_b() {
            parse_weights(&mut r, h.num_ref_idx_l1_active_minus1 as usize + 1, l, c)?
        } else {
            parse_weights(&mut BitReader::new(&[]), 0, l, c)?
        };
        h.weights = Some([w0, w1]);
    }
    if nal_ref_idc != 0 {
        if idr {
            r.flag()?;
            h.long_term_reference = r.flag()?;
        } else if r.flag()? {
            let mut ops = Vec::new();
            loop {
                let op = match r.ue()? {
                    0 => break,
                    1 => Mmco::UnmarkShort(r.ue()?),
                    2 => Mmco::UnmarkLong(r.ue()?),
                    3 => {
                        let d = r.ue()?;
                        Mmco::ShortToLong(d, r.ue()?)
                    }
                    4 => Mmco::MaxLongIdx(r.ue()?),
                    5 => Mmco::UnmarkAll,
                    6 => Mmco::CurrentToLong(r.ue()?),
                    other => bail!("memory_management_control_operation {other} inválido"),
                };
                ops.push(op);
                if ops.len() > MAX_SYNTAX_LOOP {
                    bail!("operações de marcação demais");
                }
            }
            h.mmco = Some(ops);
        }
    }
    if p.entropy_coding_mode && slice_type != 2 && slice_type != 4 {
        h.cabac_init_idc = r.ue()?;
    }
    h.slice_qp_delta = r.se()?;
    if slice_type == 3 || slice_type == 4 {
        if slice_type == 3 {
            r.flag()?;
        }
        r.se()?;
    }
    if p.deblocking_filter_control_present {
        h.disable_deblocking_filter_idc = r.ue()?;
        if h.disable_deblocking_filter_idc != 1 {
            h.slice_alpha_c0_offset_div2 = r.se()?;
            h.slice_beta_offset_div2 = r.se()?;
        }
    }
    if h.cabac_init_idc > 2
        || h.disable_deblocking_filter_idc > 2
        || !(-6..=6).contains(&h.slice_alpha_c0_offset_div2)
        || !(-6..=6).contains(&h.slice_beta_offset_div2)
        || !(-87..=77).contains(&h.slice_qp_delta)
    {
        bail!("campo do cabeçalho da fatia fora do intervalo");
    }
    h.header_bits = r.pos();
    Ok(h)
}

/// Um quadro decodificado guardado como referência.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RefPic {
    /// Índice da superfície de saída (de `0` a `num_slots - 1`).
    pub slot: usize,
    pub frame_num: u32,
    /// `LongTermFrameIdx` quando é referência de longo prazo.
    pub long_term: Option<u32>,
    pub top_poc: i32,
    pub bottom_poc: i32,
}

impl RefPic {
    fn poc(&self) -> i32 {
        self.top_poc.min(self.bottom_poc)
    }
}

pub struct SlicePlan<'a> {
    /// NAL original (com cabeçalho e prevenção de emulação), como o driver espera.
    pub nal: &'a [u8],
    pub header: SliceHeader,
    pub ref_list0: Vec<Option<RefPic>>,
    pub ref_list1: Vec<Option<RefPic>>,
}

pub struct PicturePlan<'a> {
    pub sps: Sps,
    pub pps: Pps,
    pub slot: usize,
    pub frame_num: u32,
    pub top_poc: i32,
    pub bottom_poc: i32,
    pub is_reference: bool,
    /// Referências válidas enquanto o quadro é decodificado (DPB antes da marcação).
    pub refs: Vec<RefPic>,
    pub slices: Vec<SlicePlan<'a>>,
}

/// Estado entre quadros: SPS/PPS, DPB, POC e alocação das superfícies.
pub struct Decoder {
    sps: Vec<Option<Sps>>,
    pps: Vec<Option<Pps>>,
    dpb: Vec<RefPic>,
    max_long_term_idx: Option<u32>,
    prev_poc_msb: i64,
    prev_poc_lsb: i64,
    prev_frame_num_offset: i64,
    prev_frame_num: u32,
    num_slots: usize,
}

impl Decoder {
    pub fn new(cfg: &AvcConfig, num_slots: usize) -> Result<Self> {
        let mut d = Self {
            sps: vec![None; MAX_SPS],
            pps: vec![None; MAX_PPS],
            dpb: Vec::new(),
            max_long_term_idx: None,
            prev_poc_msb: 0,
            prev_poc_lsb: 0,
            prev_frame_num_offset: 0,
            prev_frame_num: 0,
            num_slots,
        };
        for nal in &cfg.sps {
            d.store_parameter_set(nal)?;
        }
        for nal in &cfg.pps {
            d.store_parameter_set(nal)?;
        }
        Ok(d)
    }

    /// Esquece referências e POC antes de recomeçar num quadro-chave.
    pub fn reset(&mut self) {
        self.dpb.clear();
        self.max_long_term_idx = None;
        self.prev_poc_msb = 0;
        self.prev_poc_lsb = 0;
        self.prev_frame_num_offset = 0;
        self.prev_frame_num = 0;
    }

    fn store_parameter_set(&mut self, nal: &[u8]) -> Result<()> {
        let rbsp = unescape(nal);
        match rbsp.first().map(|b| b & 0x1f) {
            Some(7) => {
                let s = parse_sps(&rbsp)?;
                let i = s.sps_id as usize;
                if let Some(e) = self.sps.get_mut(i) {
                    *e = Some(s);
                }
            }
            Some(8) => {
                let p = parse_pps(&rbsp)?;
                let i = p.pps_id as usize;
                if let Some(e) = self.pps.get_mut(i) {
                    *e = Some(p);
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Planeja um quadro a partir das NALs de uma amostra e atualiza o DPB.
    /// Devolve `None` quando a amostra não tem fatias.
    pub fn decode_access_unit<'a>(&mut self, nals: &[&'a [u8]]) -> Result<Option<PicturePlan<'a>>> {
        let mut slices: Vec<(&'a [u8], SliceHeader)> = Vec::new();
        for &nal in nals {
            match nal.first().map(|b| b & 0x1f) {
                Some(7 | 8) => self.store_parameter_set(nal)?,
                Some(1 | 5) => {
                    let h = parse_slice_header(&unescape(nal), &self.sps, &self.pps)?;
                    if h.redundant_pic_cnt == 0 {
                        slices.push((nal, h));
                    }
                }
                _ => {}
            }
        }
        let Some((_, first)) = slices.first() else {
            return Ok(None);
        };
        let first = first.clone();
        let pps = self
            .pps
            .get(first.pps_id as usize)
            .and_then(Option::clone)
            .ok_or_else(|| anyhow!("PPS ausente"))?;
        let sps = self
            .sps
            .get(pps.sps_id as usize)
            .and_then(Option::clone)
            .ok_or_else(|| anyhow!("SPS ausente"))?;
        let max_frame_num = sps.max_frame_num();
        if first.idr {
            self.reset();
        }
        let (top_poc, bottom_poc, frame_num_offset) = self.compute_poc(&sps, &first)?;
        let slot = (0..self.num_slots)
            .find(|s| self.dpb.iter().all(|r| r.slot != *s))
            .ok_or_else(|| anyhow!("sem superfície livre para o quadro H.264"))?;
        let cur_frame_num = i64::from(first.frame_num);
        let cur_poc = top_poc.min(bottom_poc);
        let refs = self.dpb.clone();

        let mut plans = Vec::with_capacity(slices.len());
        for (nal, h) in slices {
            let (mut l0, mut l1) = (Vec::new(), Vec::new());
            if h.is_p() || h.is_b() {
                let n0 = h.num_ref_idx_l0_active_minus1 as usize + 1;
                let n1 = h.num_ref_idx_l1_active_minus1 as usize + 1;
                let pic_num = |r: &RefPic| frame_num_wrap(r, cur_frame_num, max_frame_num);
                let mut short: Vec<RefPic> = refs
                    .iter()
                    .copied()
                    .filter(|r| r.long_term.is_none())
                    .collect();
                let mut long: Vec<RefPic> = refs
                    .iter()
                    .copied()
                    .filter(|r| r.long_term.is_some())
                    .collect();
                long.sort_by_key(|r| r.long_term);
                if h.is_p() {
                    short.sort_by_key(|r| std::cmp::Reverse(pic_num(r)));
                    l0 = short.iter().chain(&long).copied().map(Some).collect();
                } else {
                    let mut before: Vec<RefPic> = short
                        .iter()
                        .copied()
                        .filter(|r| r.poc() < cur_poc)
                        .collect();
                    let mut after: Vec<RefPic> = short
                        .iter()
                        .copied()
                        .filter(|r| r.poc() > cur_poc)
                        .collect();
                    before.sort_by_key(|r| std::cmp::Reverse(r.poc()));
                    after.sort_by_key(RefPic::poc);
                    l0 = before
                        .iter()
                        .chain(&after)
                        .chain(&long)
                        .copied()
                        .map(Some)
                        .collect();
                    l1 = after
                        .iter()
                        .chain(&before)
                        .chain(&long)
                        .copied()
                        .map(Some)
                        .collect();
                    if l1.len() > 1 && l0 == l1 {
                        l1.swap(0, 1);
                    }
                }
                l0.resize(n0, None);
                modify_list(
                    &mut l0,
                    &h.modifications_l0,
                    &refs,
                    cur_frame_num,
                    max_frame_num,
                )?;
                if h.is_b() {
                    l1.resize(n1, None);
                    modify_list(
                        &mut l1,
                        &h.modifications_l1,
                        &refs,
                        cur_frame_num,
                        max_frame_num,
                    )?;
                }
            }
            plans.push(SlicePlan {
                nal,
                header: h,
                ref_list0: l0,
                ref_list1: l1,
            });
        }

        let mut cur = RefPic {
            slot,
            frame_num: first.frame_num,
            long_term: None,
            top_poc,
            bottom_poc,
        };
        let is_reference = first.nal_ref_idc != 0;
        let mut had_mmco5 = false;
        if is_reference {
            had_mmco5 = self.mark_references(&sps, &first, &mut cur)?;
        }
        if sps.pic_order_cnt_type == 0 {
            if had_mmco5 {
                self.prev_poc_msb = 0;
                self.prev_poc_lsb = i64::from(cur.top_poc);
            } else if is_reference {
                let lsb = i64::from(first.pic_order_cnt_lsb);
                self.prev_poc_msb = i64::from(top_poc) - lsb;
                self.prev_poc_lsb = lsb;
            }
        }
        self.prev_frame_num_offset = if had_mmco5 { 0 } else { frame_num_offset };
        self.prev_frame_num = cur.frame_num;
        if is_reference {
            self.dpb.push(cur);
        }
        Ok(Some(PicturePlan {
            sps,
            pps,
            slot,
            frame_num: first.frame_num,
            top_poc,
            bottom_poc,
            is_reference,
            refs,
            slices: plans,
        }))
    }

    /// §8.2.1.1 (tipo 0) e §8.2.1.3 (tipo 2). Devolve (TopPOC, BottomPOC, FrameNumOffset).
    fn compute_poc(&self, sps: &Sps, h: &SliceHeader) -> Result<(i32, i32, i64)> {
        let to32 = |v: i64| i32::try_from(v).map_err(|_| anyhow!("POC H.264 fora de i32"));
        let frame_num = i64::from(h.frame_num);
        let frame_num_offset = if h.idr {
            0
        } else if i64::from(self.prev_frame_num) > frame_num {
            self.prev_frame_num_offset + sps.max_frame_num()
        } else {
            self.prev_frame_num_offset
        };
        if sps.pic_order_cnt_type == 0 {
            let max_lsb = 1i64 << (sps.log2_max_poc_lsb_minus4 + 4);
            let lsb = i64::from(h.pic_order_cnt_lsb);
            let (pmsb, plsb) = (self.prev_poc_msb, self.prev_poc_lsb);
            let msb = if lsb < plsb && plsb - lsb >= max_lsb / 2 {
                pmsb + max_lsb
            } else if lsb > plsb && lsb - plsb > max_lsb / 2 {
                pmsb - max_lsb
            } else {
                pmsb
            };
            let top = msb + lsb;
            let bottom = top + i64::from(h.delta_pic_order_cnt_bottom);
            return Ok((to32(top)?, to32(bottom)?, frame_num_offset));
        }
        let poc = if h.idr {
            0
        } else if h.nal_ref_idc == 0 {
            2 * (frame_num_offset + frame_num) - 1
        } else {
            2 * (frame_num_offset + frame_num)
        };
        Ok((to32(poc)?, to32(poc)?, frame_num_offset))
    }

    /// §8.2.5: marca o quadro atual e atualiza o DPB. Devolve se houve MMCO 5.
    fn mark_references(&mut self, sps: &Sps, h: &SliceHeader, cur: &mut RefPic) -> Result<bool> {
        let cur_pic_num = i64::from(h.frame_num);
        let max_frame_num = sps.max_frame_num();
        if h.idr {
            self.dpb.clear();
            if h.long_term_reference {
                cur.long_term = Some(0);
                self.max_long_term_idx = Some(0);
            } else {
                self.max_long_term_idx = None;
            }
            return Ok(false);
        }
        let Some(ops) = &h.mmco else {
            let max = (sps.max_num_ref_frames as usize).max(1);
            if self.dpb.len() >= max {
                let oldest = self
                    .dpb
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| r.long_term.is_none())
                    .min_by_key(|(_, r)| frame_num_wrap(r, cur_pic_num, max_frame_num))
                    .map(|(i, _)| i)
                    .ok_or_else(|| anyhow!("DPB cheio só com referências de longo prazo"))?;
                self.dpb.remove(oldest);
            }
            return Ok(false);
        };
        let mut had_mmco5 = false;
        for op in ops.clone() {
            let short_pic_num_x = |d: u32| cur_pic_num - (i64::from(d) + 1);
            match op {
                Mmco::UnmarkShort(d) => {
                    let x = short_pic_num_x(d);
                    self.dpb.retain(|r| {
                        r.long_term.is_some() || frame_num_wrap(r, cur_pic_num, max_frame_num) != x
                    });
                }
                Mmco::UnmarkLong(n) => self.dpb.retain(|r| r.long_term != Some(n)),
                Mmco::ShortToLong(d, idx) => {
                    let x = short_pic_num_x(d);
                    let pos = self.dpb.iter().position(|r| {
                        r.long_term.is_none() && frame_num_wrap(r, cur_pic_num, max_frame_num) == x
                    });
                    if let Some(pos) = pos {
                        let slot = self.dpb[pos].slot;
                        self.dpb
                            .retain(|r| r.long_term != Some(idx) || r.slot == slot);
                        if let Some(r) = self.dpb.iter_mut().find(|r| r.slot == slot) {
                            r.long_term = Some(idx);
                        }
                    }
                }
                Mmco::MaxLongIdx(plus1) => {
                    self.max_long_term_idx = plus1.checked_sub(1);
                    let max = self.max_long_term_idx;
                    self.dpb
                        .retain(|r| r.long_term.is_none_or(|i| max.is_some_and(|m| i <= m)));
                }
                Mmco::UnmarkAll => {
                    self.dpb.clear();
                    self.max_long_term_idx = None;
                    had_mmco5 = true;
                }
                Mmco::CurrentToLong(idx) => {
                    self.dpb.retain(|r| r.long_term != Some(idx));
                    cur.long_term = Some(idx);
                }
            }
        }
        if had_mmco5 {
            // §8.2.1: depois do MMCO 5 o quadro passa a ter frame_num 0 e POC relativo a ele mesmo.
            let temp = cur.poc();
            cur.top_poc -= temp;
            cur.bottom_poc -= temp;
            cur.frame_num = 0;
        }
        Ok(had_mmco5)
    }
}

/// `FrameNumWrap` (§8.2.4.1), que para quadros é também o `PicNum`.
fn frame_num_wrap(r: &RefPic, cur_frame_num: i64, max_frame_num: i64) -> i64 {
    let f = i64::from(r.frame_num);
    if f > cur_frame_num {
        f - max_frame_num
    } else {
        f
    }
}

/// §8.2.4.3: aplica `ref_pic_list_modification` a uma lista já com `num_active` entradas.
fn modify_list(
    list: &mut Vec<Option<RefPic>>,
    mods: &[(u32, u32)],
    refs: &[RefPic],
    cur_pic_num: i64,
    max_pic_num: i64,
) -> Result<()> {
    if mods.is_empty() {
        return Ok(());
    }
    let n = list.len();
    list.resize(n + 1, None);
    let mut pred = cur_pic_num;
    let mut idx = 0usize;
    for &(op, val) in mods {
        if idx >= n {
            bail!("modificações além do tamanho da lista de referência");
        }
        let pic = if op == 2 {
            refs.iter().copied().find(|r| r.long_term == Some(val))
        } else {
            let abs = i64::from(val) + 1;
            let mut no_wrap = if op == 0 { pred - abs } else { pred + abs };
            if no_wrap < 0 {
                no_wrap += max_pic_num;
            } else if no_wrap >= max_pic_num {
                no_wrap -= max_pic_num;
            }
            pred = no_wrap;
            let pic_num = if no_wrap > cur_pic_num {
                no_wrap - max_pic_num
            } else {
                no_wrap
            };
            refs.iter().copied().find(|r| {
                r.long_term.is_none() && frame_num_wrap(r, cur_pic_num, max_pic_num) == pic_num
            })
        };
        list.insert(idx, pic);
        list.truncate(n + 1);
        idx += 1;
        // Remove a cópia anterior da mesma imagem (quadro ausente não tem duplicata).
        if pic.is_some() {
            let mut keep = idx;
            for c in idx..=n {
                if list[c] != pic {
                    list[keep] = list[c];
                    keep += 1;
                }
            }
        }
    }
    list.truncate(n);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exp_golomb_e_prevencao_de_emulacao() {
        // 1 | 010 | 011 | 00100 | 00101 → ue 0, 1, 2, 3 ; se de 4 = -2
        let mut r = BitReader::new(&[0b1010_0110, 0b0100_0010, 0b1000_0000]);
        assert_eq!(r.ue().unwrap(), 0);
        assert_eq!(r.ue().unwrap(), 1);
        assert_eq!(r.ue().unwrap(), 2);
        assert_eq!(r.ue().unwrap(), 3);
        assert_eq!(r.se().unwrap(), -2);
        assert_eq!(
            unescape(&[0, 0, 3, 1, 0, 0, 3, 0, 0, 3]),
            vec![0, 0, 1, 0, 0, 0, 0]
        );
        assert!(BitReader::new(&[0, 0, 0, 0, 0]).ue().is_err());
    }

    fn rp(slot: usize, frame_num: u32, poc: i32) -> RefPic {
        RefPic {
            slot,
            frame_num,
            long_term: None,
            top_poc: poc,
            bottom_poc: poc,
        }
    }

    #[test]
    fn modificacao_de_lista_move_referencia_para_o_inicio() {
        let refs = [rp(0, 1, 2), rp(1, 2, 4), rp(2, 3, 6)];
        // Lista inicial P: PicNum decrescente 3, 2, 1. abs_diff_pic_num_minus1 = 1 com op 0
        // a partir de CurrPicNum 4 → PicNum 2, que vai para o índice 0.
        let mut l: Vec<Option<RefPic>> = vec![Some(refs[2]), Some(refs[1]), Some(refs[0])];
        modify_list(&mut l, &[(0, 1)], &refs, 4, 16).unwrap();
        assert_eq!(l, vec![Some(refs[1]), Some(refs[2]), Some(refs[0])]);
        // Referência inexistente entra como ausente sem descartar as outras.
        let mut l2: Vec<Option<RefPic>> = vec![Some(refs[2]), Some(refs[1])];
        modify_list(&mut l2, &[(0, 9)], &refs, 4, 16).unwrap();
        assert_eq!(l2, vec![None, Some(refs[2])]);
        assert!(modify_list(&mut vec![None], &[(0, 0), (0, 0)], &refs, 4, 16).is_err());
    }

    fn fixture(name: &str) -> Option<std::path::PathBuf> {
        let p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/fixtures")
            .join(name);
        p.exists().then_some(p)
    }

    /// Oráculo: com B-frames, ordenar os quadros pelo POC calculado tem de dar a mesma
    /// ordem do PTS do contêiner, e toda fatia P/B depois do IDR tem lista completa.
    #[test]
    fn poc_e_listas_batem_com_o_pts_das_fixtures() {
        use crate::media::demux;
        use std::io::{Read, Seek, SeekFrom};
        for name in [
            "demux_bframes.mov",
            "demux_sample.mkv",
            "demux_frag.mp4",
            "h264_opengop.mkv",
        ] {
            let Some(path) = fixture(name) else {
                eprintln!("{name} ausente; rode tools/gen_media_fixtures.py");
                continue;
            };
            let idx = demux::demux_file(&path).unwrap();
            let ti = idx
                .tracks
                .iter()
                .position(|t| t.kind == demux::TrackKind::Video)
                .unwrap();
            let cfg = parse_avcc(&idx.tracks[ti].extra).unwrap();
            let mut dec = Decoder::new(&cfg, MAX_REF_FRAMES + 2).unwrap();
            let samples: Vec<_> = idx.samples_for_track(ti).copied().collect();
            let mut f = std::fs::File::open(&path).unwrap();
            let mut decoded = Vec::new();
            for s in &samples {
                let mut buf = vec![0u8; s.size as usize];
                f.seek(SeekFrom::Start(s.offset)).unwrap();
                f.read_exact(&mut buf).unwrap();
                let nals = split_nals(&buf, cfg.nal_length_size).unwrap();
                let plan = dec.decode_access_unit(&nals).unwrap().unwrap();
                for sl in &plan.slices {
                    assert!(
                        sl.ref_list0.iter().all(Option::is_some),
                        "{name}: L0 incompleta"
                    );
                    assert!(
                        sl.ref_list1.iter().all(Option::is_some),
                        "{name}: L1 incompleta"
                    );
                }
                decoded.push((plan.top_poc.min(plan.bottom_poc), s.pts));
            }
            assert!(decoded.len() > 3, "{name}");
            let mut by_poc = decoded.clone();
            by_poc.sort_by_key(|d| d.0);
            let mut by_pts = decoded.clone();
            by_pts.sort_by_key(|d| d.1);
            assert_eq!(by_poc, by_pts, "{name}: ordem do POC difere do PTS");
        }
    }

    /// §0.8: mutações (truncamento e inversão de bits) não podem entrar em pânico.
    #[test]
    fn fuzz_por_mutacao_nao_entra_em_panico() {
        let Some(path) = fixture("demux_bframes.mov") else {
            return;
        };
        let idx = crate::media::demux::demux_file(&path).unwrap();
        let extra = idx
            .tracks
            .iter()
            .find(|t| !t.extra.is_empty())
            .unwrap()
            .extra
            .clone();
        let cfg = parse_avcc(&extra).unwrap();
        let data = std::fs::read(&path).unwrap();
        let samples: Vec<_> = idx
            .samples
            .iter()
            .filter(|s| s.track_index == 0)
            .take(8)
            .collect();
        let mut seed = 0x9e37_79b9u32;
        for round in 0..400 {
            let mut ex = extra.clone();
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            if !ex.is_empty() {
                let i = seed as usize % ex.len();
                ex[i] ^= 1 << (seed >> 29);
                ex.truncate(ex.len().saturating_sub(round % 3));
            }
            let res = std::panic::catch_unwind(|| {
                let _ = parse_avcc(&ex);
                let Ok(mut dec) = Decoder::new(&cfg, 4) else {
                    return;
                };
                for s in &samples {
                    let start = s.offset as usize;
                    let end = (start + s.size as usize).min(data.len());
                    let mut pkt = data.get(start..end).unwrap_or(&[]).to_vec();
                    if !pkt.is_empty() {
                        let i = (seed as usize).wrapping_mul(31) % pkt.len();
                        pkt[i] ^= 1 << ((seed >> 27) & 7);
                        pkt.truncate(pkt.len() - (round % 5).min(pkt.len()));
                    }
                    if let Ok(nals) = split_nals(&pkt, cfg.nal_length_size) {
                        let _ = dec.decode_access_unit(&nals);
                    }
                }
            });
            assert!(res.is_ok(), "pânico na rodada {round}");
        }
    }
}
