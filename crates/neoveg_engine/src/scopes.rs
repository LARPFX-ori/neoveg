//! Escopos de vídeo (Video Scopes): histograma, forma de onda (waveform),
//! vectorscope e RGB parade com opções configuráveis de escala, modos e alvos.

// Laços indexam vários buffers paralelos (canais/amostras) ao mesmo tempo;
// iteradores encadeados deixariam o DSP menos legível.
#![allow(clippy::needless_range_loop)]

use crate::engine::Frame;
use image::{Rgba, RgbaImage};
use serde::{Deserialize, Serialize};

/// Escala de níveis da Forma de Onda (Waveform Scale).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum WaveformScale {
    /// Escala IRE canônica do VEGAS Pro (-20 a 120 IRE).
    #[default]
    Ire,
    /// Milivolts (-140 mV a 714 mV).
    MilliVolts,
    /// Níveis digitais de 8 bits (0 a 255).
    Digital8Bit,
    /// Ponto flutuante normalizado (0.0 a 1.0).
    Float,
}

/// Linha horizontal de referência da escala da Waveform/RGB Parade.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaveformGridLine {
    /// Rótulo curto exibido na gratícula da UI (ex.: `"100"`, `"700"`, `"235"`, `"0.5"`).
    pub label: &'static str,
    /// Fração vertical normalizada a partir do topo (`0.0` = linha 0 / pico,
    /// `1.0` = última linha / zero), idêntica ao mapeamento `row(v)` de `scopes.rs`.
    pub y_frac: f32,
    /// Cor RGB da linha traçada na textura da Waveform.
    pub color: [u8; 3],
    /// Marca principal (prioritária em telas compactas onde marcas secundárias
    /// como `7.5` IRE ou `235`/`16` poderiam colidir com os extremos).
    pub primary: bool,
}

impl WaveformGridLine {
    /// Linha de pixel correspondente em uma textura de altura `height`.
    pub fn pixel_y(self, height: usize) -> usize {
        if height <= 1 || !self.y_frac.is_finite() {
            return 0;
        }
        let max_y = height - 1;
        (self.y_frac.clamp(0.0, 1.0) * max_y as f32).round() as usize
    }
}

impl WaveformScale {
    pub const ALL: [WaveformScale; 4] = [
        WaveformScale::Ire,
        WaveformScale::MilliVolts,
        WaveformScale::Digital8Bit,
        WaveformScale::Float,
    ];

    pub fn label(self) -> &'static str {
        match self {
            WaveformScale::Ire => "IRE (-20 a 120)",
            WaveformScale::MilliVolts => "Milivolts (mV)",
            WaveformScale::Digital8Bit => "Digital (8-bit)",
            WaveformScale::Float => "Float (0.0 a 1.0)",
        }
    }

    /// Linhas horizontais de referência da escala (do topo para a base),
    /// compartilhadas entre a textura gerada em `compute_with_config` e os
    /// rótulos da gratícula na UI.
    pub fn grid_lines(self) -> &'static [WaveformGridLine] {
        match self {
            WaveformScale::Ire => &[
                WaveformGridLine {
                    label: "100",
                    y_frac: 0.0,
                    color: [220, 220, 220],
                    primary: true,
                },
                WaveformGridLine {
                    label: "75",
                    y_frac: 0.25,
                    color: [150, 150, 150],
                    primary: true,
                },
                WaveformGridLine {
                    label: "50",
                    y_frac: 0.5,
                    color: [180, 180, 180],
                    primary: true,
                },
                WaveformGridLine {
                    label: "25",
                    y_frac: 0.75,
                    color: [150, 150, 150],
                    primary: true,
                },
                WaveformGridLine {
                    label: "7.5",
                    y_frac: 1.0 - 0.075,
                    color: [120, 180, 240],
                    primary: false,
                },
                WaveformGridLine {
                    label: "0",
                    y_frac: 1.0,
                    color: [200, 200, 200],
                    primary: true,
                },
            ],
            WaveformScale::MilliVolts => &[
                WaveformGridLine {
                    label: "700",
                    y_frac: 0.0,
                    color: [220, 220, 220],
                    primary: true,
                },
                WaveformGridLine {
                    label: "350",
                    y_frac: 0.5,
                    color: [180, 180, 180],
                    primary: true,
                },
                WaveformGridLine {
                    label: "0",
                    y_frac: 1.0,
                    color: [200, 200, 200],
                    primary: true,
                },
            ],
            WaveformScale::Digital8Bit => &[
                WaveformGridLine {
                    label: "255",
                    y_frac: 0.0,
                    color: [255, 255, 255],
                    primary: true,
                },
                WaveformGridLine {
                    label: "235",
                    y_frac: 1.0 - 235.0 / 255.0,
                    color: [220, 200, 120],
                    primary: false,
                },
                WaveformGridLine {
                    label: "128",
                    y_frac: 1.0 - 128.0 / 255.0,
                    color: [180, 180, 180],
                    primary: true,
                },
                WaveformGridLine {
                    label: "16",
                    y_frac: 1.0 - 16.0 / 255.0,
                    color: [120, 180, 240],
                    primary: false,
                },
                WaveformGridLine {
                    label: "0",
                    y_frac: 1.0,
                    color: [200, 200, 200],
                    primary: true,
                },
            ],
            WaveformScale::Float => &[
                WaveformGridLine {
                    label: "1.0",
                    y_frac: 0.0,
                    color: [220, 220, 220],
                    primary: true,
                },
                WaveformGridLine {
                    label: "0.5",
                    y_frac: 0.5,
                    color: [180, 180, 180],
                    primary: true,
                },
                WaveformGridLine {
                    label: "0.0",
                    y_frac: 1.0,
                    color: [200, 200, 200],
                    primary: true,
                },
            ],
        }
    }
}

/// Modo de exibição da Forma de Onda.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum WaveformMode {
    /// Apenas luminância (Y).
    #[default]
    Luminance,
    /// Sobreposição aditiva dos canais R, G, B.
    RgbOverlay,
    /// Sinal YC (Y com envelope de crominância).
    YC,
    /// Sinal YC sem modulação de crominância.
    YCNoChroma,
}

impl WaveformMode {
    pub const ALL: [WaveformMode; 4] = [
        WaveformMode::Luminance,
        WaveformMode::RgbOverlay,
        WaveformMode::YC,
        WaveformMode::YCNoChroma,
    ];

    pub fn label(self) -> &'static str {
        match self {
            WaveformMode::Luminance => "Luminância",
            WaveformMode::RgbOverlay => "Sobreposição RGB",
            WaveformMode::YC => "YC (Com Croma)",
            WaveformMode::YCNoChroma => "YC (Sem Croma)",
        }
    }
}

/// Alvos de saturação do Vectorscope.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum VectorscopeTarget {
    /// Alvos de 75% (padrão de barras de cores SMPTE / EBU).
    #[default]
    Percent75,
    /// Alvos de 100% de saturação.
    Percent100,
}

impl VectorscopeTarget {
    pub fn amplitude(self) -> f32 {
        match self {
            VectorscopeTarget::Percent75 => 0.75,
            VectorscopeTarget::Percent100 => 1.0,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            VectorscopeTarget::Percent75 => "75%",
            VectorscopeTarget::Percent100 => "100%",
        }
    }
}

/// Modo de exibição do Parade.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum ParadeMode {
    /// Canais R, G e B lado a lado.
    #[default]
    Rgb,
    /// Canais Y, Cb e Cr lado a lado.
    Yuv,
    /// R, G, B e canal Branco (Luminância) como 4ª coluna.
    RgbWhite,
}

impl ParadeMode {
    pub const ALL: [ParadeMode; 3] = [ParadeMode::Rgb, ParadeMode::Yuv, ParadeMode::RgbWhite];

    pub fn label(self) -> &'static str {
        match self {
            ParadeMode::Rgb => "RGB",
            ParadeMode::Yuv => "YUV",
            ParadeMode::RgbWhite => "RGB + Branco",
        }
    }
}

/// Matriz de conversão de cores para cálculo de luma e croma.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum ScopeColorMatrix {
    /// Rec. 601 (SD / NTSC / PAL).
    Rec601,
    /// Rec. 709 (HD / SDR padrão).
    #[default]
    Rec709,
    /// Rec. 2020 (UHD / HDR / Wide Color Gamut).
    Rec2020,
}

impl ScopeColorMatrix {
    pub const ALL: [ScopeColorMatrix; 3] = [
        ScopeColorMatrix::Rec709,
        ScopeColorMatrix::Rec601,
        ScopeColorMatrix::Rec2020,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ScopeColorMatrix::Rec601 => "Rec. 601",
            ScopeColorMatrix::Rec709 => "Rec. 709",
            ScopeColorMatrix::Rec2020 => "Rec. 2020",
        }
    }

    pub fn luma_weights(self) -> (f32, f32, f32) {
        match self {
            ScopeColorMatrix::Rec601 => (0.299, 0.587, 0.114),
            ScopeColorMatrix::Rec709 => (0.2126, 0.7152, 0.0722),
            ScopeColorMatrix::Rec2020 => (0.2627, 0.6780, 0.0593),
        }
    }
}

/// Canal exibido no Histograma (paridade com o VEGAS Pro: Luminância, RGB+Luma ou canal individual).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum HistogramChannel {
    /// Luminância (Y) sólida, padrão do VEGAS Pro.
    #[default]
    Luminance,
    /// Sobreposição RGB + Luminância.
    RgbLuma,
    /// Apenas canal Vermelho (R).
    Red,
    /// Apenas canal Verde (G).
    Green,
    /// Apenas canal Azul (B).
    Blue,
}

impl HistogramChannel {
    pub const ALL: [HistogramChannel; 5] = [
        HistogramChannel::Luminance,
        HistogramChannel::RgbLuma,
        HistogramChannel::Red,
        HistogramChannel::Green,
        HistogramChannel::Blue,
    ];

    pub fn label(self) -> &'static str {
        match self {
            HistogramChannel::Luminance => "Luminância",
            HistogramChannel::RgbLuma => "RGB + Luma",
            HistogramChannel::Red => "Vermelho",
            HistogramChannel::Green => "Verde",
            HistogramChannel::Blue => "Azul",
        }
    }
}

/// Configuração completa dos escopos de vídeo.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScopeConfig {
    pub waveform_scale: WaveformScale,
    pub waveform_mode: WaveformMode,
    pub vectorscope_targets: VectorscopeTarget,
    pub vectorscope_skin_line: bool,
    pub parade_mode: ParadeMode,
    #[serde(default)]
    pub histogram_channel: HistogramChannel,
    pub matrix: ScopeColorMatrix,
    pub clamp: bool,
}

impl Default for ScopeConfig {
    fn default() -> Self {
        Self {
            waveform_scale: WaveformScale::Ire,
            waveform_mode: WaveformMode::Luminance,
            vectorscope_targets: VectorscopeTarget::Percent75,
            vectorscope_skin_line: true,
            parade_mode: ParadeMode::Rgb,
            histogram_channel: HistogramChannel::Luminance,
            matrix: ScopeColorMatrix::Rec709,
            clamp: true,
        }
    }
}

pub struct ScopeImages {
    pub histogram: RgbaImage,
    pub waveform: RgbaImage,
    pub vectorscope: RgbaImage,
    pub parade: RgbaImage,
    /// Média (0..=255) do canal ativo no Histograma.
    pub hist_mean: f32,
    /// Desvio padrão (0..=255) do canal ativo no Histograma.
    pub hist_std_dev: f32,
}

/// Calcula média e desvio padrão em 0..=255 a partir de 256 caixas de histograma.
pub fn histogram_stats(bins: &[u32; 256]) -> (f32, f32) {
    let mut total: u64 = 0;
    let mut sum: f64 = 0.0;
    for (i, &c) in bins.iter().enumerate() {
        let count = u64::from(c);
        total = total.saturating_add(count);
        sum += i as f64 * count as f64;
    }
    if total == 0 {
        return (0.0, 0.0);
    }
    let mean = sum / total as f64;
    let mut var_sum: f64 = 0.0;
    for (i, &c) in bins.iter().enumerate() {
        if c > 0 {
            let d = i as f64 - mean;
            var_sum += d * d * f64::from(c);
        }
    }
    let std_dev = (var_sum / total as f64).max(0.0).sqrt();
    (mean as f32, std_dev as f32)
}

fn img(w: usize, h: usize) -> RgbaImage {
    RgbaImage::from_pixel(w as u32, h as u32, Rgba([12, 12, 14, 255]))
}

fn add(img: &mut RgbaImage, x: usize, y: usize, c: [u8; 3], k: u8) {
    let Some(p) = img.get_pixel_mut_checked(x as u32, y as u32) else {
        return;
    };
    let s = |v: u8| ((v as u16 * k as u16) / 255) as u8;
    p.0 = [
        p.0[0].saturating_add(s(c[0])),
        p.0[1].saturating_add(s(c[1])),
        p.0[2].saturating_add(s(c[2])),
        255,
    ];
}

/// Computa os escopos de vídeo com a configuração padrão.
pub fn compute(f: &Frame) -> ScopeImages {
    compute_with_config(f, &ScopeConfig::default())
}

/// Computa os escopos de vídeo com parâmetros customizados de escala, modo e alvos.
pub fn compute_with_config(f: &Frame, cfg: &ScopeConfig) -> ScopeImages {
    let ww = 256usize;
    let wh = 200usize;
    let vs = 200usize;
    let (hw, hh) = (256usize, 120usize);

    if f.w == 0 || f.h == 0 || f.px.is_empty() {
        return ScopeImages {
            histogram: img(hw, hh),
            waveform: img(ww, wh),
            vectorscope: img(vs, vs),
            parade: img(ww, wh),
            hist_mean: 0.0,
            hist_std_dev: 0.0,
        };
    }

    // Subamostragem para manter o processamento fluido a 60 FPS
    let step = ((f.w * f.h) as f32 / 120_000.0).sqrt().max(1.0) as usize;
    let mut hist = [[0u32; 256]; 4];

    // Acumuladores de waveform
    let mut wf_luma = vec![0u32; ww * wh];
    let mut wf_rgb = vec![[0u32; 3]; ww * wh];
    let mut wf_yc_chroma = vec![0u32; ww * wh];

    // Acumuladores de parade (RGB, YUV ou RGB-White)
    let parade_cols = match cfg.parade_mode {
        ParadeMode::RgbWhite => 4,
        _ => 3,
    };
    let mut par = vec![vec![0u32; parade_cols]; ww * wh];

    // Acumulador de vectorscope com cor real média de cada célula (VEGAS Pro)
    let mut vec_acc = vec![0u32; vs * vs];
    let mut vec_rgb = vec![[0f32; 3]; vs * vs];

    let (wr, wg, wb) = cfg.matrix.luma_weights();

    for y in (0..f.h).step_by(step) {
        for x in (0..f.w).step_by(step) {
            let p = f.px[y * f.w + x];
            let (r, g, b) = if cfg.clamp {
                (
                    p[0].clamp(0.0, 1.0),
                    p[1].clamp(0.0, 1.0),
                    p[2].clamp(0.0, 1.0),
                )
            } else {
                (p[0].max(0.0), p[1].max(0.0), p[2].max(0.0))
            };

            let l = wr * r + wg * g + wb * b;

            // Histograma
            hist[0][(r.clamp(0.0, 1.0) * 255.0) as usize] += 1;
            hist[1][(g.clamp(0.0, 1.0) * 255.0) as usize] += 1;
            hist[2][(b.clamp(0.0, 1.0) * 255.0) as usize] += 1;
            hist[3][(l.clamp(0.0, 1.0) * 255.0) as usize] += 1;

            let col = (x * ww / f.w).min(ww - 1);
            let row = |v: f32| ((1.0 - v.clamp(0.0, 1.0)) * (wh - 1) as f32) as usize;

            // Waveform
            match cfg.waveform_mode {
                WaveformMode::Luminance | WaveformMode::YCNoChroma => {
                    wf_luma[row(l) * ww + col] += 1;
                }
                WaveformMode::RgbOverlay => {
                    wf_rgb[row(r) * ww + col][0] += 1;
                    wf_rgb[row(g) * ww + col][1] += 1;
                    wf_rgb[row(b) * ww + col][2] += 1;
                }
                WaveformMode::YC => {
                    wf_luma[row(l) * ww + col] += 1;
                    let cb = (b - l) * 0.5389;
                    let cr = (r - l) * 0.6350;
                    let c_amp = (cb * cb + cr * cr).sqrt() * 1.5;
                    wf_yc_chroma[row(l + c_amp) * ww + col] += 1;
                    wf_yc_chroma[row(l - c_amp) * ww + col] += 1;
                }
            }

            // Parade
            let slot_w = ww / parade_cols;
            let pc = ((x * slot_w) / f.w).min(slot_w - 1);
            let cb = (b - l) * 0.5389;
            let cr = (r - l) * 0.6350;

            match cfg.parade_mode {
                ParadeMode::Rgb => {
                    par[row(r) * ww + pc][0] += 1;
                    par[row(g) * ww + pc + slot_w][1] += 1;
                    par[row(b) * ww + pc + 2 * slot_w][2] += 1;
                }
                ParadeMode::Yuv => {
                    par[row(l) * ww + pc][0] += 1;
                    par[row(cb + 0.5) * ww + pc + slot_w][1] += 1;
                    par[row(cr + 0.5) * ww + pc + 2 * slot_w][2] += 1;
                }
                ParadeMode::RgbWhite => {
                    par[row(r) * ww + pc][0] += 1;
                    par[row(g) * ww + pc + slot_w][1] += 1;
                    par[row(b) * ww + pc + 2 * slot_w][2] += 1;
                    par[row(l) * ww + pc + 3 * slot_w][3] += 1;
                }
            }

            // Vectorscope
            let vx = ((cb + 0.5) * (vs - 1) as f32).clamp(0.0, (vs - 1) as f32) as usize;
            let vy = ((0.5 - cr) * (vs - 1) as f32).clamp(0.0, (vs - 1) as f32) as usize;
            let vi = vy * vs + vx;
            vec_acc[vi] += 1;
            vec_rgb[vi][0] += r.clamp(0.0, 1.0);
            vec_rgb[vi][1] += g.clamp(0.0, 1.0);
            vec_rgb[vi][2] += b.clamp(0.0, 1.0);
        }
    }

    // Estatísticas (Média e Desvio padrão) do canal ativo no Histograma
    let stat_bins = match cfg.histogram_channel {
        HistogramChannel::Red => &hist[0],
        HistogramChannel::Green => &hist[1],
        HistogramChannel::Blue => &hist[2],
        HistogramChannel::Luminance | HistogramChannel::RgbLuma => &hist[3],
    };
    let (hist_mean, hist_std_dev) = histogram_stats(stat_bins);

    // Histograma com linhas verticais de referência em 0, 64, 128, 192, 255
    let mut histogram = img(hw, hh);
    for gx in [0usize, 32, 64, 96, 128, 160, 192, 224, 255] {
        let major = gx % 64 == 0 || gx == 255;
        let k = if major { 55u8 } else { 25u8 };
        for y in 0..hh {
            add(&mut histogram, gx, y, [215, 175, 65], k);
        }
    }
    match cfg.histogram_channel {
        HistogramChannel::RgbLuma => {
            let maxv = hist
                .iter()
                .flat_map(|h| h.iter())
                .cloned()
                .max()
                .unwrap_or(1)
                .max(1) as f32;
            let colors = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 255]];
            for (ci, h) in hist.iter().enumerate() {
                for x in 0..256 {
                    let v = ((h[x] as f32 / maxv).sqrt() * (hh - 1) as f32) as usize;
                    for y in (hh - 1 - v)..hh {
                        add(
                            &mut histogram,
                            x,
                            y,
                            colors[ci],
                            if ci == 3 { 50 } else { 90 },
                        );
                    }
                }
            }
        }
        other => {
            let (bins, col) = match other {
                HistogramChannel::Red => (&hist[0], [235u8, 65, 65]),
                HistogramChannel::Green => (&hist[1], [65u8, 220, 90]),
                HistogramChannel::Blue => (&hist[2], [75u8, 130, 245]),
                _ => (&hist[3], [218u8, 220, 224]),
            };
            let maxv = bins.iter().copied().max().unwrap_or(1).max(1) as f32;
            for x in 0..256 {
                let v = ((bins[x] as f32 / maxv).sqrt() * (hh - 1) as f32) as usize;
                for y in (hh - 1 - v)..hh {
                    add(&mut histogram, x, y, col, 210);
                }
            }
        }
    }

    let intensity = |n: u32| -> u8 { ((n as f32).sqrt() * 40.0).min(255.0) as u8 };

    // Waveform
    let mut waveform = img(ww, wh);
    match cfg.waveform_mode {
        WaveformMode::RgbOverlay => {
            for (dst, &[r, g, b]) in waveform
                .as_mut()
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(wf_rgb.iter())
            {
                if r + g + b > 0 {
                    *dst = [intensity(r), intensity(g), intensity(b), 255];
                }
            }
        }
        WaveformMode::YC => {
            for (i, dst) in waveform
                .as_mut()
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .enumerate()
            {
                let kl = intensity(wf_luma[i]);
                let kc = intensity(wf_yc_chroma[i]);
                if kl > 0 || kc > 0 {
                    *dst = [
                        kc.saturating_add(kl / 3),
                        kl.saturating_add(kc / 2),
                        (kl / 3).saturating_add(kc / 4),
                        255,
                    ];
                }
            }
        }
        _ => {
            // Luminância em prata/branco nítido estilo VEGAS Pro
            for (dst, &count) in waveform
                .as_mut()
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(wf_luma.iter())
            {
                let k = intensity(count);
                if k > 0 {
                    *dst = [
                        (k as u16 * 225 / 255) as u8,
                        (k as u16 * 232 / 255) as u8,
                        (k as u16 * 238 / 255) as u8,
                        255,
                    ];
                }
            }
        }
    }

    // Linhas de referência âmbar da escala da Waveform
    for line in cfg.waveform_scale.grid_lines() {
        let yy = line.pixel_y(wh);
        for x in (0..ww).step_by(2) {
            add(&mut waveform, x, yy, [215, 175, 65], 65);
        }
    }

    // Parade
    let mut parade = img(ww, wh);
    for (i, dst) in parade
        .as_mut()
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .enumerate()
    {
        let sample = &par[i];
        match cfg.parade_mode {
            ParadeMode::Rgb => {
                let (r, g, b) = (sample[0], sample[1], sample[2]);
                if r + g + b > 0 {
                    *dst = [intensity(r), intensity(g), intensity(b), 255];
                }
            }
            ParadeMode::Yuv => {
                let (y_val, u_val, v_val) = (sample[0], sample[1], sample[2]);
                if y_val + u_val + v_val > 0 {
                    *dst = [
                        intensity(v_val).saturating_add(intensity(y_val) / 2),
                        intensity(y_val),
                        intensity(u_val).saturating_add(intensity(y_val) / 2),
                        255,
                    ];
                }
            }
            ParadeMode::RgbWhite => {
                let (r, g, b, w_val) = (sample[0], sample[1], sample[2], sample[3]);
                if r + g + b + w_val > 0 {
                    *dst = [
                        intensity(r).saturating_add(intensity(w_val) / 3),
                        intensity(g).saturating_add(intensity(w_val) / 3),
                        intensity(b).saturating_add(intensity(w_val) / 3),
                        255,
                    ];
                }
            }
        }
    }

    // Linhas de grade âmbar do parade (alinhadas à mesma escala da Waveform)
    for line in cfg.waveform_scale.grid_lines() {
        let yy = line.pixel_y(wh);
        for x in (0..ww).step_by(2) {
            add(&mut parade, x, yy, [215, 175, 65], 55);
        }
    }

    // Vectorscope colorido estilo VEGAS Pro (nuvem com cor real dos pixels)
    let mut vectorscope = img(vs, vs);
    for (i, dst) in vectorscope
        .as_mut()
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .enumerate()
    {
        let count = vec_acc[i];
        let k = intensity(count);
        if k > 0 && count > 0 {
            let inv = 1.0 / count as f32;
            let avg_r = (vec_rgb[i][0] * inv).clamp(0.0, 1.0);
            let avg_g = (vec_rgb[i][1] * inv).clamp(0.0, 1.0);
            let avg_b = (vec_rgb[i][2] * inv).clamp(0.0, 1.0);
            // Mantém legibilidade em pixels escuros elevando o brilho mínimo
            let boost = (0.35 + 0.65 * (k as f32 / 255.0)).min(1.0);
            let rr = ((0.22 + 0.78 * avg_r) * 255.0 * boost) as u8;
            let gg = ((0.22 + 0.78 * avg_g) * 255.0 * boost) as u8;
            let bb = ((0.22 + 0.78 * avg_b) * 255.0 * boost) as u8;
            *dst = [rr, gg, bb, 255];
        }
    }

    // Gratícula do Vectorscope: eixos centrais, anéis 20/40/60/80/100% e anel cromático
    let c = vs as f32 / 2.0;
    let outer_r = c - 3.0;
    let ci = c as usize;
    for p in 2..(vs - 2) {
        add(&mut vectorscope, p, ci.min(vs - 1), [180, 180, 185], 45);
        add(&mut vectorscope, ci.min(vs - 1), p, [180, 180, 185], 45);
    }
    for frac in [0.2_f32, 0.4, 0.6, 0.8] {
        let rad = outer_r * frac;
        for a in (0..360).step_by(2) {
            let r = a as f32 * std::f32::consts::PI / 180.0;
            let x = (c + r.cos() * rad) as usize;
            let y = (c + r.sin() * rad) as usize;
            add(
                &mut vectorscope,
                x.min(vs - 1),
                y.min(vs - 1),
                [160, 160, 170],
                40,
            );
        }
    }
    // Anel externo cromático + marcas de grau
    for a in 0..720 {
        let deg = a as f32 * 0.5;
        let rad = deg * std::f32::consts::PI / 180.0;
        let cb = rad.cos() * 0.5;
        let cr = -rad.sin() * 0.5;
        let rr = (0.5 + cr / 0.6350).clamp(0.0, 1.0);
        let bb = (0.5 + cb / 0.5389).clamp(0.0, 1.0);
        let gg = (0.5 - (wr * (rr - 0.5) + wb * (bb - 0.5)) / wg).clamp(0.0, 1.0);
        let col = [(rr * 235.0) as u8, (gg * 235.0) as u8, (bb * 235.0) as u8];
        for dr in [0.0_f32, 1.0] {
            let x = (c + rad.cos() * (outer_r - dr)) as usize;
            let y = (c + rad.sin() * (outer_r - dr)) as usize;
            add(&mut vectorscope, x.min(vs - 1), y.min(vs - 1), col, 145);
        }
        if a % 20 == 0 {
            for t in 2..=5 {
                let x = (c + rad.cos() * (outer_r - t as f32)) as usize;
                let y = (c + rad.sin() * (outer_r - t as f32)) as usize;
                add(
                    &mut vectorscope,
                    x.min(vs - 1),
                    y.min(vs - 1),
                    [210, 210, 215],
                    70,
                );
            }
        }
    }

    // Linha tom de pele (Skin Tone Line / Eixo I a 123°)
    if cfg.vectorscope_skin_line {
        let skin_rad = 123.0f32 * std::f32::consts::PI / 180.0;
        let cos_a = skin_rad.cos();
        let sin_a = skin_rad.sin();
        let max_len = c - 4.0;
        for step_i in 0..=(max_len as usize) {
            let t = step_i as f32;
            let sx = (c + t * cos_a) as usize;
            let sy = (c - t * sin_a) as usize; // tela Y invertido
            if sx < vs && sy < vs {
                add(&mut vectorscope, sx, sy, [255, 180, 110], 80);
            }
        }
        // Marcadores de referência na linha tom de pele
        for tick_t in [max_len * 0.40, max_len * 0.70] {
            let px = c + tick_t * cos_a;
            let py = c - tick_t * sin_a;
            for offset in -2..=2 {
                let ox = (px - offset as f32 * sin_a) as usize;
                let oy = (py - offset as f32 * cos_a) as usize;
                if ox < vs && oy < vs {
                    add(&mut vectorscope, ox, oy, [255, 210, 140], 120);
                }
            }
        }
    }

    // Alvos coloridos das cores primárias e secundárias (75% ou 100%)
    let amp = cfg.vectorscope_targets.amplitude();
    for (col, box_col) in [
        ([amp, 0.0, 0.0], [235u8, 65, 65]),
        ([0.0, amp, 0.0], [65, 225, 90]),
        ([0.0, 0.0, amp], [75, 130, 245]),
        ([amp, amp, 0.0], [235, 220, 65]),
        ([0.0, amp, amp], [65, 225, 235]),
        ([amp, 0.0, amp], [235, 75, 225]),
    ] {
        let l = wr * col[0] + wg * col[1] + wb * col[2];
        let cb = (col[2] - l) * 0.5389;
        let cr = (col[0] - l) * 0.6350;
        let vx = ((cb + 0.5) * (vs - 1) as f32) as i32;
        let vy = ((0.5 - cr) * (vs - 1) as f32) as i32;
        for d in -4..=4 {
            for (xx, yy) in [
                (vx + d, vy - 4),
                (vx + d, vy + 4),
                (vx - 4, vy + d),
                (vx + 4, vy + d),
            ] {
                if xx >= 0 && yy >= 0 && (xx as usize) < vs && (yy as usize) < vs {
                    add(&mut vectorscope, xx as usize, yy as usize, box_col, 160);
                }
            }
        }
    }

    ScopeImages {
        histogram,
        waveform,
        vectorscope,
        parade,
        hist_mean,
        hist_std_dev,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scopes_com_config_padrao_e_variantes() {
        let mut px = vec![[0.0f32; 4]; 1920 * 1080];
        // Preenche com gradiente colorido e tom de pele aproximado
        for y in 0..1080 {
            for x in 0..1920 {
                let r = (x as f32) / 1920.0;
                let g = (y as f32) / 1080.0;
                let b = 0.5;
                px[y * 1920 + x] = [r, g, b, 1.0];
            }
        }
        let frame = Frame {
            w: 1920,
            h: 1080,
            px,
        };

        // 1. Configuração padrão (IRE, Luminância, 75%, Skin line, RGB)
        let sc_def = compute(&frame);
        assert_eq!(sc_def.waveform.width(), 256);
        assert_eq!(sc_def.vectorscope.width(), 200);

        // 2. Waveform RGB Overlay e Digital 8-bit
        let mut cfg = ScopeConfig {
            waveform_scale: WaveformScale::Digital8Bit,
            waveform_mode: WaveformMode::RgbOverlay,
            vectorscope_targets: VectorscopeTarget::Percent100,
            vectorscope_skin_line: false,
            parade_mode: ParadeMode::RgbWhite,
            histogram_channel: HistogramChannel::RgbLuma,
            matrix: ScopeColorMatrix::Rec2020,
            clamp: true,
        };
        let sc_rgb = compute_with_config(&frame, &cfg);
        assert_eq!(sc_rgb.waveform.width(), 256);

        // 3. Waveform YC e mV com Rec. 601
        cfg.waveform_mode = WaveformMode::YC;
        cfg.waveform_scale = WaveformScale::MilliVolts;
        cfg.matrix = ScopeColorMatrix::Rec601;
        cfg.parade_mode = ParadeMode::Yuv;
        cfg.vectorscope_skin_line = true;
        let sc_yc = compute_with_config(&frame, &cfg);
        assert_eq!(sc_yc.waveform.width(), 256);

        // 4. Frame vazio ou hostil não entra em pânico
        let empty_frame = Frame {
            w: 0,
            h: 0,
            px: Vec::new(),
        };
        let sc_empty = compute_with_config(&empty_frame, &cfg);
        assert_eq!(sc_empty.histogram.width(), 256);
    }

    #[test]
    fn grid_lines_cobrem_topo_e_base_em_todas_as_escalas() {
        for scale in WaveformScale::ALL {
            let lines = scale.grid_lines();
            assert!(!lines.is_empty());
            assert_eq!(lines[0].y_frac, 0.0);
            assert_eq!(lines[0].pixel_y(200), 0);
            let last = lines[lines.len() - 1];
            assert_eq!(last.y_frac, 1.0);
            assert_eq!(last.pixel_y(200), 199);
            // Altura degenerada não entra em pânico
            assert_eq!(last.pixel_y(0), 0);
            assert_eq!(last.pixel_y(1), 0);
        }
        // IRE usa mapeamento exato 1.0 - v / 100.0
        let ire = WaveformScale::Ire.grid_lines();
        for (lbl, v) in [
            ("100", 100.0f32),
            ("75", 75.0),
            ("50", 50.0),
            ("25", 25.0),
            ("7.5", 7.5),
            ("0", 0.0),
        ] {
            let line = ire.iter().find(|l| l.label == lbl).expect("marca IRE");
            assert!((line.y_frac - (1.0 - v / 100.0)).abs() < 1e-6);
        }
    }

    #[test]
    fn histogram_stats_e_canais_funcionam_sem_panico() {
        let empty = [0u32; 256];
        assert_eq!(histogram_stats(&empty), (0.0, 0.0));

        let mut uniform = [0u32; 256];
        uniform[128] = 100;
        let (m, sd) = histogram_stats(&uniform);
        assert!((m - 128.0).abs() < 1e-3);
        assert!(sd.abs() < 1e-3);

        let mut split = [0u32; 256];
        split[100] = 50;
        split[140] = 50;
        let (m2, sd2) = histogram_stats(&split);
        assert!((m2 - 120.0).abs() < 1e-3);
        assert!((sd2 - 20.0).abs() < 1e-3);

        let frame = Frame {
            w: 16,
            h: 16,
            px: vec![[0.8, 0.4, 0.2, 1.0]; 256],
        };
        for ch in HistogramChannel::ALL {
            let cfg = ScopeConfig {
                histogram_channel: ch,
                ..ScopeConfig::default()
            };
            let sc = compute_with_config(&frame, &cfg);
            assert!(sc.hist_mean.is_finite() && sc.hist_mean > 0.0);
            assert!(sc.hist_std_dev.is_finite() && sc.hist_std_dev < 1.0);
        }
    }
}
