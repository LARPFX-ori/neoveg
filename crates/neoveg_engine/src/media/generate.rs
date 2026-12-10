//! Geradores de mídia (Media Generators): cor sólida, gradientes, xadrez,
//! barras de cor, ruído e títulos/texto com animação.

use crate::model::{
    BroadcastBarsStandard, ColorGradientSpec, CounterFormat, CounterSpec, GenSpec, GradientKind,
    ProNoiseSpec, ProNoiseStyle, ShapeKind, ShapeSpec, TextAlign, TextAnim, TextDirection,
    TextSpec,
};
use ab_glyph::{point, Font, FontArc, PxScale, ScaleFont};
use image::RgbaImage;
use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Default)]
pub struct Fonts {
    cache: Mutex<HashMap<String, Option<FontArc>>>,
}

const SYSTEM_FONTS: [&str; 9] = [
    "C:\\Windows\\Fonts\\segoeui.ttf",
    "C:\\Windows\\Fonts\\tahoma.ttf",
    "C:\\Windows\\Fonts\\arial.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
    "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/System/Library/Fonts/Supplemental/Arial.ttf",
    "/Library/Fonts/Arial.ttf",
    "/System/Library/Fonts/SFNS.ttf",
];

impl Fonts {
    pub fn get(&self, path: &str) -> Option<FontArc> {
        let mut c = self
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(f) = c.get(path) {
            return f.clone();
        }
        let f = if path.is_empty() {
            default_font()
        } else {
            std::fs::read(path)
                .ok()
                .and_then(|b| FontArc::try_from_vec(b).ok())
                .or_else(default_font)
        };
        c.insert(path.to_string(), f.clone());
        f
    }
}

fn default_font() -> Option<FontArc> {
    system_font()
}

/// Carrega e mantém em cache uma fonte TrueType/OpenType do sistema operacional (§1.5).
pub(crate) fn system_font() -> Option<FontArc> {
    static CACHED: std::sync::OnceLock<Option<FontArc>> = std::sync::OnceLock::new();
    CACHED
        .get_or_init(|| {
            for p in SYSTEM_FONTS {
                if let Ok(b) = std::fs::read(p) {
                    if let Ok(f) = FontArc::try_from_vec(b) {
                        return Some(f);
                    }
                }
            }
            // Fallback em tempo de execução para qualquer fonte TTF/OTF do sistema operacional (§1.5).
            for p in list_system_fonts() {
                if let Ok(b) = std::fs::read(&p) {
                    if let Ok(f) = FontArc::try_from_vec(b) {
                        return Some(f);
                    }
                }
            }
            None
        })
        .clone()
}

/// Lista fontes TTF/OTF instaladas no sistema (para o seletor de fonte).
pub fn list_system_fonts() -> Vec<String> {
    let mut out = vec![];
    for dir in [
        "C:\\Windows\\Fonts",
        "/usr/share/fonts/truetype",
        "/usr/share/fonts/truetype/dejavu",
        "/usr/share/fonts/truetype/liberation",
        "/usr/share/fonts/truetype/noto",
        "/Library/Fonts",
    ] {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let p = e.path();
                let ext = p
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if ext == "ttf" || ext == "otf" {
                    out.push(p.to_string_lossy().to_string());
                }
            }
        }
    }
    out.sort();
    out
}

fn to8(c: f32) -> u8 {
    (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

fn rgba8(c: [f32; 4]) -> [u8; 4] {
    [to8(c[0]), to8(c[1]), to8(c[2]), to8(c[3])]
}

fn hash32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    x
}

/// Gera a imagem da mídia no tamanho pedido, no tempo local `t` (segundos).
pub fn render(spec: &GenSpec, t: f64, w: u32, h: u32, fonts: &Fonts) -> RgbaImage {
    let (w, h) = (w.max(1), h.max(1));
    match spec {
        GenSpec::SolidColor { color } => RgbaImage::from_pixel(w, h, image::Rgba(rgba8(*color))),
        GenSpec::Gradient {
            a,
            b,
            angle,
            radial,
        } => {
            let mut img = RgbaImage::new(w, h);
            let (ca, sa) = (angle.to_radians().cos(), angle.to_radians().sin());
            for (x, y, p) in img.enumerate_pixels_mut() {
                let u = x as f32 / w as f32 - 0.5;
                let v = y as f32 / h as f32 - 0.5;
                let k = if *radial {
                    ((u * u + v * v).sqrt() / std::f32::consts::FRAC_1_SQRT_2).clamp(0.0, 1.0)
                } else {
                    (u * ca + v * sa + 0.5).clamp(0.0, 1.0)
                };
                let c = [
                    a[0] + (b[0] - a[0]) * k,
                    a[1] + (b[1] - a[1]) * k,
                    a[2] + (b[2] - a[2]) * k,
                    a[3] + (b[3] - a[3]) * k,
                ];
                *p = image::Rgba(rgba8(c));
            }
            img
        }
        GenSpec::Checkerboard { a, b, cells } => {
            let cells = (*cells).max(1);
            let cs = (h as f32 / cells as f32).max(1.0);
            let (pa, pb) = (rgba8(*a), rgba8(*b));
            RgbaImage::from_fn(w, h, |x, y| {
                let cx = (x as f32 / cs) as u32;
                let cy = (y as f32 / cs) as u32;
                image::Rgba(if (cx + cy).is_multiple_of(2) { pa } else { pb })
            })
        }
        GenSpec::ColorBars => {
            // barras SMPTE simplificadas (75%)
            let bars: [[u8; 3]; 7] = [
                [191, 191, 191],
                [191, 191, 0],
                [0, 191, 191],
                [0, 191, 0],
                [191, 0, 191],
                [191, 0, 0],
                [0, 0, 191],
            ];
            let low: [[u8; 3]; 7] = [
                [0, 0, 191],
                [19, 19, 19],
                [191, 0, 191],
                [19, 19, 19],
                [0, 191, 191],
                [19, 19, 19],
                [191, 191, 191],
            ];
            RgbaImage::from_fn(w, h, |x, y| {
                let i = ((x as usize * 7) / w as usize).min(6);
                let c = if y < h * 2 / 3 {
                    bars[i]
                } else if y < h * 3 / 4 {
                    low[i]
                } else {
                    let j = (x * 6 / w) as usize;
                    match j {
                        0 => [0, 33, 76],
                        1 => [255, 255, 255],
                        2 => [50, 0, 106],
                        _ => [19, 19, 19],
                    }
                };
                image::Rgba([c[0], c[1], c[2], 255])
            })
        }
        GenSpec::Noise { mono, animated } => {
            let seed = if *animated { (t * 30.0) as u32 } else { 7 };
            RgbaImage::from_fn(w, h, |x, y| {
                let base = hash32(
                    x.wrapping_mul(73_856_093)
                        ^ y.wrapping_mul(19_349_663)
                        ^ seed.wrapping_mul(83_492_791),
                );
                if *mono {
                    let v = (base & 0xff) as u8;
                    image::Rgba([v, v, v, 255])
                } else {
                    image::Rgba([
                        (base & 0xff) as u8,
                        (base >> 8) as u8,
                        (base >> 16) as u8,
                        255,
                    ])
                }
            })
        }
        GenSpec::TestPattern { pattern } => render_test_pattern(*pattern, w, h),
        GenSpec::NoiseTexture {
            a,
            b,
            scale,
            octaves,
            animated,
        } => render_noise_texture(*a, *b, *scale, *octaves, *animated, t, w, h),
        GenSpec::Text(ts) => render_text(ts, t, w, h, fonts),
        GenSpec::CreditRoll(cr) => render_credit_roll(cr, t, w, h, fonts),
        GenSpec::Ofx(r) => render_ofx_generator(r, t, w, h),
        GenSpec::Shape(sh) => render_shape(sh, w, h),
        GenSpec::Counter(ct) => render_counter(ct, t, w, h, fonts),
        GenSpec::BroadcastBars { standard } => render_broadcast_bars(*standard, w, h),
        GenSpec::ColorGradient(cg) => render_color_gradient(cg, w, h),
        GenSpec::ProNoise(pn) => render_pro_noise(pn, t, w, h),
    }
}

fn lerp_rgba(a: [f32; 4], b: [f32; 4], k: f32) -> [f32; 4] {
    let k = k.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * k,
        a[1] + (b[1] - a[1]) * k,
        a[2] + (b[2] - a[2]) * k,
        a[3] + (b[3] - a[3]) * k,
    ]
}

fn over_rgba(bg: [f32; 4], fg: [f32; 4], mask: f32) -> [f32; 4] {
    let a = (fg[3] * mask).clamp(0.0, 1.0);
    let out_a = a + bg[3] * (1.0 - a);
    if out_a <= 1e-6 {
        return [0.0; 4];
    }
    [
        (fg[0] * a + bg[0] * bg[3] * (1.0 - a)) / out_a,
        (fg[1] * a + bg[1] * bg[3] * (1.0 - a)) / out_a,
        (fg[2] * a + bg[2] * bg[3] * (1.0 - a)) / out_a,
        out_a,
    ]
}

/// Distância com sinal (SDF) para retângulo arredondado centrado na origem.
fn sdf_rounded_box(px: f32, py: f32, bx: f32, by: f32, r: f32) -> f32 {
    let r = r.min(bx).min(by).max(0.0);
    let qx = px.abs() - (bx - r);
    let qy = py.abs() - (by - r);
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

/// Distância com sinal para segmento de reta de `(ax, ay)` até `(bx, by)`.
fn sdf_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let denom = (bax * bax + bay * bay).max(1e-9);
    let h = ((pax * bax + pay * bay) / denom).clamp(0.0, 1.0);
    (pax - bax * h).hypot(pay - bay * h)
}

/// Renderiza formas geométricas vetoriais anti-serrilhadas (`GenSpec::Shape`).
fn render_shape(sh: &ShapeSpec, w: u32, h: u32) -> RgbaImage {
    let (wf, hf) = (w.max(1) as f32, h.max(1) as f32);
    let min_dim = wf.min(hf).max(1.0);
    let cx = if sh.x.is_finite() {
        sh.x.clamp(0.0, 1.0)
    } else {
        0.5
    } * wf;
    let cy = if sh.y.is_finite() {
        sh.y.clamp(0.0, 1.0)
    } else {
        0.5
    } * hf;
    let hw = (if sh.width.is_finite() {
        sh.width.clamp(0.02, 1.0)
    } else {
        0.4
    } * wf
        * 0.5)
        .max(1.0);
    let hh = (if sh.height.is_finite() {
        sh.height.clamp(0.02, 1.0)
    } else {
        0.3
    } * hf
        * 0.5)
        .max(1.0);
    let stroke_px = if sh.stroke_width.is_finite() {
        sh.stroke_width.clamp(0.0, 0.15) * min_dim
    } else {
        0.0
    };
    let corner_px = if sh.corner_radius.is_finite() {
        sh.corner_radius.clamp(0.0, 0.5) * hw.min(hh) * 2.0
    } else {
        0.0
    };
    let ang = if sh.rotation.is_finite() {
        sh.rotation.to_radians()
    } else {
        0.0
    };
    let (sa, ca) = ang.sin_cos();
    let sides = sh.sides.clamp(3, 12);

    RgbaImage::from_fn(w, h, |x, y| {
        let dx = x as f32 + 0.5 - cx;
        let dy = y as f32 + 0.5 - cy;
        let lx = dx * ca + dy * sa;
        let ly = -dx * sa + dy * ca;
        let d =
            match sh.kind {
                ShapeKind::Rect => sdf_rounded_box(lx, ly, hw, hh, 0.0),
                ShapeKind::RoundedRect => sdf_rounded_box(lx, ly, hw, hh, corner_px),
                ShapeKind::Ellipse => {
                    let nx = lx / hw;
                    let ny = ly / hh;
                    (nx.hypot(ny) - 1.0) * hw.min(hh)
                }
                ShapeKind::Line => sdf_segment(lx, ly, -hw, 0.0, hw, 0.0) - (hh * 0.18).max(1.5),
                ShapeKind::Arrow => {
                    let shaft_end = hw * 0.35;
                    let shaft = sdf_rounded_box(lx + hw * 0.325, ly, hw * 0.675, hh * 0.32, 0.0);
                    // Cabeça triangular de `shaft_end` até `+hw`
                    let head = if lx >= shaft_end && lx <= hw {
                        let t = (lx - shaft_end) / (hw - shaft_end).max(1.0);
                        ly.abs() - hh * (1.0 - t)
                    } else {
                        let e1 = sdf_segment(lx, ly, shaft_end, -hh, hw, 0.0);
                        let e2 = sdf_segment(lx, ly, shaft_end, hh, hw, 0.0);
                        let e3 = sdf_segment(lx, ly, shaft_end, -hh, shaft_end, hh);
                        e1.min(e2).min(e3)
                    };
                    shaft.min(head)
                }
                ShapeKind::Star | ShapeKind::Polygon => {
                    let r_outer = hw.min(hh).max(1.0);
                    let n = sides as f32;
                    let ang_p = ly.atan2(lx) + std::f32::consts::FRAC_PI_2;
                    let sector = std::f32::consts::TAU / n;
                    let a = (ang_p.rem_euclid(sector) - sector * 0.5).abs();
                    let dist = lx.hypot(ly);
                    if sh.kind == ShapeKind::Polygon {
                        dist * a.cos() - r_outer * (sector * 0.5).cos()
                    } else {
                        let r_inner = r_outer * 0.45;
                        let half = sector * 0.5;
                        let t = (a / half).clamp(0.0, 1.0);
                        let r_edge = r_outer * (1.0 - t) + r_inner * t;
                        dist - r_edge
                    }
                }
                ShapeKind::Callout => {
                    let body_h = hh * 0.72;
                    let body = sdf_rounded_box(lx, ly + hh * 0.22, hw, body_h, corner_px.max(4.0));
                    // Perna do balão apontando para baixo-esquerda
                    let tip_y = hh;
                    let base_y = body_h - hh * 0.22;
                    let tail =
                        if ly >= base_y - 2.0 && ly <= tip_y {
                            let t = ((ly - base_y) / (tip_y - base_y).max(1.0)).clamp(0.0, 1.0);
                            let left_x = -hw * 0.45 - hw * 0.10 * t;
                            let right_x = -hw * 0.15 - hw * 0.40 * t;
                            if lx >= left_x && lx <= right_x {
                                -2.0
                            } else {
                                (lx - left_x).abs().min((lx - right_x).abs())
                            }
                        } else {
                            sdf_segment(lx, ly, -hw * 0.45, base_y, -hw * 0.55, tip_y)
                                .min(sdf_segment(lx, ly, -hw * 0.15, base_y, -hw * 0.55, tip_y))
                        };
                    body.min(tail)
                }
            };
        let fill_cov = (0.5 - d).clamp(0.0, 1.0);
        let mut out = over_rgba(sh.background, sh.fill, fill_cov);
        if stroke_px > 0.5 {
            let stroke_cov = (stroke_px * 0.5 + 0.5 - d.abs()).clamp(0.0, 1.0);
            out = over_rgba(out, sh.stroke, stroke_cov);
        }
        image::Rgba(rgba8(out))
    })
}

/// Formata o valor do gerador `GenSpec::Counter` no instante `t`.
pub fn format_counter_text(ct: &CounterSpec, t: f64) -> String {
    let dur = if ct.duration.is_finite() && ct.duration > 0.01 {
        f64::from(ct.duration)
    } else {
        10.0
    };
    let start = if ct.start_value.is_finite() {
        f64::from(ct.start_value)
    } else {
        10.0
    };
    let end = if ct.end_value.is_finite() {
        f64::from(ct.end_value)
    } else {
        0.0
    };
    let prog = (t.max(0.0) / dur).clamp(0.0, 1.0);
    let val = start + (end - start) * prog;
    let body = match ct.format {
        CounterFormat::MmSs => {
            let s = val.abs().round() as u64;
            let sign = if val < -0.5 { "-" } else { "" };
            format!("{sign}{:02}:{:02}", s / 60, s % 60)
        }
        CounterFormat::HhMmSs => {
            let s = val.abs().round() as u64;
            let sign = if val < -0.5 { "-" } else { "" };
            format!("{sign}{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
        }
        CounterFormat::SecondsDec => format!("{val:.1}"),
        CounterFormat::Integer => format!("{}", val.round() as i64),
    };
    format!("{}{body}{}", ct.prefix, ct.suffix)
}

/// Renderiza o gerador Contador / Cronômetro reutilizando o motor tipográfico nativo.
fn render_counter(ct: &CounterSpec, t: f64, w: u32, h: u32, fonts: &Fonts) -> RgbaImage {
    let ts = TextSpec {
        text: format_counter_text(ct, t),
        font_path: ct.font_path.clone(),
        size: ct.size,
        color: ct.color,
        outline_color: ct.outline_color,
        outline: ct.outline,
        shadow: true,
        background: ct.background,
        align: TextAlign::Center,
        x: ct.x,
        y: ct.y,
        anim: TextAnim::None,
        ..TextSpec::default()
    };
    render_text(&ts, 0.0, w, h, fonts)
}

/// Renderiza barras de cor broadcast conforme padrões públicos SMPTE / EBU / ARIB.
fn render_broadcast_bars(standard: BroadcastBarsStandard, w: u32, h: u32) -> RgbaImage {
    const BARS_75: [[u8; 3]; 7] = [
        [191, 191, 191],
        [191, 191, 0],
        [0, 191, 191],
        [0, 191, 0],
        [191, 0, 191],
        [191, 0, 0],
        [0, 0, 191],
    ];
    const EBU_8: [[u8; 3]; 8] = [
        [235, 235, 235],
        [191, 191, 0],
        [0, 191, 191],
        [0, 191, 0],
        [191, 0, 191],
        [191, 0, 0],
        [0, 0, 191],
        [16, 16, 16],
    ];
    const CAST: [[u8; 3]; 7] = [
        [0, 0, 191],
        [19, 19, 19],
        [191, 0, 191],
        [19, 19, 19],
        [0, 191, 191],
        [19, 19, 19],
        [191, 191, 191],
    ];
    let (wf, hf) = (w.max(1) as f32, h.max(1) as f32);
    RgbaImage::from_fn(w, h, |x, y| {
        let nx = (x as f32 + 0.5) / wf;
        let ny = (y as f32 + 0.5) / hf;
        let rgb = match standard {
            BroadcastBarsStandard::Ebu75 => EBU_8[((nx * 8.0) as usize).min(7)],
            BroadcastBarsStandard::Smpte75 => {
                if ny < 0.67 {
                    BARS_75[((nx * 7.0) as usize).min(6)]
                } else if ny < 0.75 {
                    CAST[((nx * 7.0) as usize).min(6)]
                } else if nx < 5.0 / 28.0 {
                    [0, 33, 76] // -I
                } else if nx < 10.0 / 28.0 {
                    [255, 255, 255] // 100% White
                } else if nx < 15.0 / 28.0 {
                    [50, 0, 106] // +Q
                } else if nx < 20.0 / 28.0 {
                    [19, 19, 19] // Black
                } else if nx < 22.0 / 28.0 {
                    [9, 9, 9] // PLUGE -4%
                } else if nx < 24.0 / 28.0 {
                    [19, 19, 19] // PLUGE 0%
                } else if nx < 26.0 / 28.0 {
                    [29, 29, 29] // PLUGE +4%
                } else {
                    [19, 19, 19]
                }
            }
            BroadcastBarsStandard::AribStdB28 | BroadcastBarsStandard::SmpteRp219 => {
                let side_gray = if standard == BroadcastBarsStandard::AribStdB28 {
                    [104, 104, 104]
                } else {
                    [114, 114, 114]
                };
                if ny < 0.583 {
                    if !(0.125..0.875).contains(&nx) {
                        side_gray
                    } else {
                        let k = ((nx - 0.125) / 0.75 * 7.0) as usize;
                        BARS_75[k.min(6)]
                    }
                } else if ny < 0.667 {
                    if nx < 0.125 {
                        [0, 191, 191]
                    } else if nx < 0.875 {
                        let k = ((nx - 0.125) / 0.75 * 7.0) as usize;
                        if standard == BroadcastBarsStandard::AribStdB28 {
                            if k == 0 {
                                [235, 235, 235]
                            } else {
                                CAST[k.min(6)]
                            }
                        } else {
                            let c = ((nx - 0.125) / 0.75 * 235.0).clamp(16.0, 235.0) as u8;
                            [c, c, c]
                        }
                    } else {
                        [0, 0, 191]
                    }
                } else if ny < 0.75 {
                    if nx < 0.125 {
                        [191, 191, 0]
                    } else if nx < 0.875 {
                        let ramp = ((nx - 0.125) / 0.75 * 235.0).clamp(16.0, 235.0) as u8;
                        [ramp, ramp, ramp]
                    } else {
                        [191, 0, 0]
                    }
                } else if nx < 0.125 {
                    [38, 38, 38]
                } else if nx < 0.32 {
                    [16, 16, 16]
                } else if nx < 0.56 {
                    [235, 235, 235]
                } else if nx < 0.72 {
                    [16, 16, 16]
                } else if nx < 0.77 {
                    [8, 8, 8]
                } else if nx < 0.82 {
                    [16, 16, 16]
                } else if nx < 0.875 {
                    [26, 26, 26]
                } else {
                    [38, 38, 38]
                }
            }
        };
        image::Rgba([rgb[0], rgb[1], rgb[2], 255])
    })
}

/// Renderiza gradiente avançado multi-cor (`GenSpec::ColorGradient`).
fn render_color_gradient(cg: &ColorGradientSpec, w: u32, h: u32) -> RgbaImage {
    let (wf, hf) = (w.max(1) as f32, h.max(1) as f32);
    let cx = if cg.cx.is_finite() {
        cg.cx.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let cy = if cg.cy.is_finite() {
        cg.cy.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let ang = if cg.angle.is_finite() {
        cg.angle.to_radians()
    } else {
        0.0
    };
    let (sa, ca) = ang.sin_cos();
    let aspect = if cg.aspect.is_finite() {
        cg.aspect.clamp(0.2, 5.0)
    } else {
        1.0
    };
    let mid = if cg.mid_pos.is_finite() {
        cg.mid_pos.clamp(0.05, 0.95)
    } else {
        0.5
    };

    RgbaImage::from_fn(w, h, |x, y| {
        let nx = (x as f32 + 0.5) / wf;
        let ny = (y as f32 + 0.5) / hf;
        let dx = nx - cx;
        let dy = ny - cy;
        let rx = dx * ca + dy * sa;
        let ry = -dx * sa + dy * ca;
        let k = match cg.kind {
            GradientKind::Linear => (rx + 0.5).clamp(0.0, 1.0),
            GradientKind::Radial => (rx.hypot(ry) * 2.0).clamp(0.0, 1.0),
            GradientKind::Elliptical => ((rx / aspect).hypot(ry) * 2.0).clamp(0.0, 1.0),
            GradientKind::Rectangular => ((rx.abs() / aspect).max(ry.abs()) * 2.0).clamp(0.0, 1.0),
        };
        let c = if cg.use_mid {
            if k <= mid {
                lerp_rgba(cg.a, cg.b, k / mid)
            } else {
                lerp_rgba(cg.b, cg.c, (k - mid) / (1.0 - mid))
            }
        } else {
            lerp_rgba(cg.a, cg.c, k)
        };
        image::Rgba(rgba8(c))
    })
}

fn value_noise2(x: f32, y: f32, seed: u32) -> f32 {
    let x0 = x.floor();
    let y0 = y.floor();
    let sx = x - x0;
    let sy = y - y0;
    let tx = sx * sx * (3.0 - 2.0 * sx);
    let ty = sy * sy * (3.0 - 2.0 * sy);
    let ix = x0 as i32;
    let iy = y0 as i32;
    let lat = |cx: i32, cy: i32| -> f32 {
        let h = hash32(
            (cx as u32).wrapping_mul(73_856_093)
                ^ (cy as u32).wrapping_mul(19_349_663)
                ^ seed.wrapping_mul(83_492_791),
        );
        (h & 0xffff) as f32 / 65_535.0
    };
    let a0 = lat(ix, iy);
    let a1 = lat(ix + 1, iy);
    let b0 = lat(ix, iy + 1);
    let b1 = lat(ix + 1, iy + 1);
    let top = a0 + (a1 - a0) * tx;
    let bot = b0 + (b1 - b0) * tx;
    top + (bot - top) * ty
}

/// Renderiza texturas procedurais avançadas (`GenSpec::ProNoise`: Nuvens, Mármore, Madeira, Anéis, Plasma, Células).
fn render_pro_noise(pn: &ProNoiseSpec, t: f64, w: u32, h: u32) -> RgbaImage {
    let (wf, hf) = (w.max(1) as f32, h.max(1) as f32);
    let fx = if pn.freq_x.is_finite() {
        pn.freq_x.clamp(0.5, 32.0)
    } else {
        4.0
    };
    let fy = if pn.freq_y.is_finite() {
        pn.freq_y.clamp(0.5, 32.0)
    } else {
        4.0
    };
    let octs = pn.octaves.clamp(1, 8);
    let phase = if pn.animated {
        (t.max(0.0) as f32)
            * (if pn.speed.is_finite() {
                pn.speed.clamp(0.0, 10.0)
            } else {
                0.5
            })
    } else {
        0.0
    };

    let fbm = |u: f32, v: f32| -> f32 {
        let mut amp = 0.5_f32;
        let mut f = 1.0_f32;
        let mut sum = 0.0_f32;
        let mut norm = 0.0_f32;
        for o in 0..octs {
            sum += value_noise2(u * f, v * f, o.wrapping_mul(131)) * amp;
            norm += amp;
            amp *= 0.5;
            f *= 2.0;
        }
        if norm > 1e-6 {
            sum / norm
        } else {
            0.5
        }
    };

    RgbaImage::from_fn(w, h, |x, y| {
        let nx = (x as f32 + 0.5) / wf;
        let ny = (y as f32 + 0.5) / hf;
        let u = nx * fx + phase * 0.35;
        let v = ny * fy + phase * 0.20;
        let k = match pn.style {
            ProNoiseStyle::Clouds => fbm(u, v).powf(1.2),
            ProNoiseStyle::Marble => {
                let n = fbm(u, v);
                0.5 + 0.5 * ((u * 2.5 + n * 6.0) * std::f32::consts::PI).sin()
            }
            ProNoiseStyle::Wood => {
                let cx = (nx - 0.5) * fx;
                let cy = (ny - 0.5) * fy;
                let r = cx.hypot(cy) + fbm(u, v) * 0.65;
                (r * 4.0).fract()
            }
            ProNoiseStyle::Rings => {
                let cx = (nx - 0.5) * fx;
                let cy = (ny - 0.5) * fy;
                let r = cx.hypot(cy) - phase * 0.6;
                0.5 + 0.5 * (r * std::f32::consts::TAU).sin()
            }
            ProNoiseStyle::Plasma => {
                let p1 = (u * 1.8 + phase).sin();
                let p2 = (v * 1.8 - phase * 0.8).cos();
                let p3 = ((u + v) * 1.2 + phase * 0.5).sin();
                let p4 = ((nx - 0.5) * fx)
                    .hypot((ny - 0.5) * fy)
                    .mul_add(2.0, -phase)
                    .sin();
                (0.5 + 0.125 * (p1 + p2 + p3 + p4)).clamp(0.0, 1.0)
            }
            ProNoiseStyle::Cellular => {
                let gx = u.floor() as i32;
                let gy = v.floor() as i32;
                let mut best = 2.0_f32;
                for oy in -1..=1 {
                    for ox in -1..=1 {
                        let cx = gx + ox;
                        let cy = gy + oy;
                        let h1 = hash32(
                            (cx as u32).wrapping_mul(374_761_393)
                                ^ (cy as u32).wrapping_mul(668_265_263),
                        );
                        let h2 = hash32(h1 ^ 0x9E37_79B9);
                        let px = cx as f32
                            + (h1 & 0xFFFF) as f32 / 65536.0
                            + 0.15 * (phase + (h2 & 255) as f32).sin();
                        let py = cy as f32
                            + (h2 & 0xFFFF) as f32 / 65536.0
                            + 0.15 * (phase + (h1 & 255) as f32).cos();
                        best = best.min((u - px).hypot(v - py));
                    }
                }
                best.clamp(0.0, 1.0)
            }
        }
        .clamp(0.0, 1.0);
        let col = if k < 0.5 {
            lerp_rgba(pn.a, pn.b, k * 2.0)
        } else {
            lerp_rgba(pn.b, pn.c, (k - 0.5) * 2.0)
        };
        image::Rgba(rgba8(col))
    })
}

/// Padrões técnicos para conferir geometria, níveis e nitidez.
fn render_test_pattern(pattern: u32, w: u32, h: u32) -> RgbaImage {
    let (wf, hf) = (w as f32, h as f32);
    let cell = (hf / 12.0).max(2.0);
    RgbaImage::from_fn(w, h, |x, y| {
        let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
        let v: [u8; 3] = match pattern {
            // rampa de cinza em 11 degraus em cima e contínua embaixo
            1 => {
                let k = fx / wf;
                let k = if fy < hf * 0.5 {
                    (k * 11.0).floor() / 10.0
                } else {
                    k
                };
                let g = (k.clamp(0.0, 1.0) * 255.0).round() as u8;
                [g, g, g]
            }
            // placa de zona: anéis cada vez mais finos (mostra aliasing)
            2 => {
                let (dx, dy) = ((fx - wf * 0.5) / hf, (fy - hf * 0.5) / hf);
                let r2 = dx * dx + dy * dy;
                let g = (0.5 + 0.5 * (r2 * hf * 0.9 * std::f32::consts::PI).cos()) * 255.0;
                let g = g.round() as u8;
                [g, g, g]
            }
            // grade de pixels alternados (1 px)
            3 => {
                if (x + y) % 2 == 0 {
                    [255, 255, 255]
                } else {
                    [0, 0, 0]
                }
            }
            // grade de convergência com círculo central e cruz
            _ => {
                let on_grid = (fx % cell) < 1.0 || (fy % cell) < 1.0;
                let (dx, dy) = (fx - wf * 0.5, fy - hf * 0.5);
                let r = (dx * dx + dy * dy).sqrt();
                let circle = (r - hf * 0.42).abs() < 1.0;
                let cross = dx.abs() < 1.0 || dy.abs() < 1.0;
                if on_grid || circle || cross {
                    [235, 235, 235]
                } else {
                    [16, 16, 16]
                }
            }
        };
        image::Rgba([v[0], v[1], v[2], 255])
    })
}

/// Ruído de valor interpolado em várias oitavas (determinístico).
#[allow(clippy::too_many_arguments)]
fn render_noise_texture(
    a: [f32; 4],
    b: [f32; 4],
    scale: f32,
    octaves: u32,
    animated: bool,
    t: f64,
    w: u32,
    h: u32,
) -> RgbaImage {
    let scale = if scale.is_finite() {
        scale.clamp(0.01, 1.0)
    } else {
        0.2
    };
    let octaves = octaves.clamp(1, 8);
    let z = if animated && t.is_finite() {
        (t * 0.5).rem_euclid(4096.0) as f32
    } else {
        0.0
    };
    let lattice = |ix: i32, iy: i32, iz: i32| -> f32 {
        let h = hash32(
            (ix as u32).wrapping_mul(73_856_093)
                ^ (iy as u32).wrapping_mul(19_349_663)
                ^ (iz as u32).wrapping_mul(83_492_791),
        );
        (h & 0xffff) as f32 / 65_535.0
    };
    let smooth = |k: f32| k * k * (3.0 - 2.0 * k);
    let value = |x: f32, y: f32, zz: f32| -> f32 {
        let (x0, y0, z0) = (x.floor(), y.floor(), zz.floor());
        let (tx, ty, tz) = (smooth(x - x0), smooth(y - y0), smooth(zz - z0));
        let (ix, iy, iz) = (x0 as i32, y0 as i32, z0 as i32);
        let plane = |iz: i32| {
            let a0 = lattice(ix, iy, iz);
            let a1 = lattice(ix + 1, iy, iz);
            let b0 = lattice(ix, iy + 1, iz);
            let b1 = lattice(ix + 1, iy + 1, iz);
            let top = a0 + (a1 - a0) * tx;
            let bot = b0 + (b1 - b0) * tx;
            top + (bot - top) * ty
        };
        let p0 = plane(iz);
        p0 + (plane(iz + 1) - p0) * tz
    };
    let base = (h as f32 * scale).max(1.0);
    RgbaImage::from_fn(w, h, |x, y| {
        let (mut amp, mut freq, mut sum, mut norm) = (1.0f32, 1.0f32, 0.0f32, 0.0f32);
        for _ in 0..octaves {
            sum += amp * value(x as f32 / base * freq, y as f32 / base * freq, z + freq);
            norm += amp;
            amp *= 0.5;
            freq *= 2.0;
        }
        let k = (sum / norm.max(1e-6)).clamp(0.0, 1.0);
        let c = [
            a[0] + (b[0] - a[0]) * k,
            a[1] + (b[1] - a[1]) * k,
            a[2] + (b[2] - a[2]) * k,
            a[3] + (b[3] - a[3]) * k,
        ];
        image::Rgba(rgba8(c))
    })
}

fn render_ofx_generator(r: &crate::model::OfxFxRef, t: f64, w: u32, h: u32) -> RgbaImage {
    let n = (w as usize).saturating_mul(h as usize).saturating_mul(4);
    let mut px = vec![0.0f32; n];
    if let Some(host) = crate::plugin_host::default_host_exe() {
        let fps = 30.0;
        let frame_t = if t.is_finite() { t * fps } else { 0.0 };
        if crate::plugin_host::ofx_render(&host, r, w, h, frame_t, fps, &mut px).is_ok() {
            let mut raw = Vec::with_capacity(n);
            for &[cr, cg, cb, ca] in px.as_chunks::<4>().0 {
                let a = ca.clamp(0.0, 1.0);
                let (ur, ug, ub) = if a > 1e-6 {
                    (
                        (cr / a).clamp(0.0, 1.0),
                        (cg / a).clamp(0.0, 1.0),
                        (cb / a).clamp(0.0, 1.0),
                    )
                } else {
                    (0.0, 0.0, 0.0)
                };
                raw.push((ur * 255.0).round() as u8);
                raw.push((ug * 255.0).round() as u8);
                raw.push((ub * 255.0).round() as u8);
                raw.push((a * 255.0).round() as u8);
            }
            if let Some(img) = RgbaImage::from_raw(w, h, raw) {
                return img;
            }
        }
    }
    RgbaImage::from_pixel(w, h, image::Rgba([28, 32, 38, 255]))
}

struct Laid {
    mask: Vec<f32>,
    /// Só a palavra destacada (`TextSpec::highlight_word`).
    hl: Option<Vec<f32>>,
    w: usize,
    h: usize,
}

/// Formas de apresentação B Unicode (`[isolada, final, inicial, medial]`) para
/// letras árabes básicas (Clean Room conforme especificação pública Unicode U+0621..U+064A).
/// `inicial` e `medial` são `None` para letras que se conectam apenas à direita.
fn arabic_forms(c: char) -> Option<(char, char, Option<char>, Option<char>)> {
    Some(match c {
        '\u{0621}' => ('\u{FE80}', '\u{FE80}', None, None), // HAMZA
        '\u{0622}' => ('\u{FE81}', '\u{FE82}', None, None), // ALEF WITH MADDA
        '\u{0623}' => ('\u{FE83}', '\u{FE84}', None, None), // ALEF WITH HAMZA ABOVE
        '\u{0624}' => ('\u{FE85}', '\u{FE86}', None, None), // WAW WITH HAMZA ABOVE
        '\u{0625}' => ('\u{FE87}', '\u{FE88}', None, None), // ALEF WITH HAMZA BELOW
        '\u{0626}' => ('\u{FE89}', '\u{FE8A}', Some('\u{FE8B}'), Some('\u{FE8C}')), // YEH WITH HAMZA
        '\u{0627}' => ('\u{FE8D}', '\u{FE8E}', None, None),                         // ALEF
        '\u{0628}' => ('\u{FE8F}', '\u{FE90}', Some('\u{FE91}'), Some('\u{FE92}')), // BEH
        '\u{0629}' => ('\u{FE93}', '\u{FE94}', None, None),                         // TEH MARBUTA
        '\u{062A}' => ('\u{FE95}', '\u{FE96}', Some('\u{FE97}'), Some('\u{FE98}')), // TEH
        '\u{062B}' => ('\u{FE99}', '\u{FE9A}', Some('\u{FE9B}'), Some('\u{FE9C}')), // THEH
        '\u{062C}' => ('\u{FE9D}', '\u{FE9E}', Some('\u{FE9F}'), Some('\u{FEA0}')), // JEEM
        '\u{062D}' => ('\u{FEA1}', '\u{FEA2}', Some('\u{FEA3}'), Some('\u{FEA4}')), // HAH
        '\u{062E}' => ('\u{FEA5}', '\u{FEA6}', Some('\u{FEA7}'), Some('\u{FEA8}')), // KHAH
        '\u{062F}' => ('\u{FEA9}', '\u{FEAA}', None, None),                         // DAL
        '\u{0630}' => ('\u{FEAB}', '\u{FEAC}', None, None),                         // THAL
        '\u{0631}' => ('\u{FEAD}', '\u{FEAE}', None, None),                         // REH
        '\u{0632}' => ('\u{FEAF}', '\u{FEB0}', None, None),                         // ZAIN
        '\u{0633}' => ('\u{FEB1}', '\u{FEB2}', Some('\u{FEB3}'), Some('\u{FEB4}')), // SEEN
        '\u{0634}' => ('\u{FEB5}', '\u{FEB6}', Some('\u{FEB7}'), Some('\u{FEB8}')), // SHEEN
        '\u{0635}' => ('\u{FEB9}', '\u{FEBA}', Some('\u{FEBB}'), Some('\u{FEBC}')), // SAD
        '\u{0636}' => ('\u{FEBD}', '\u{FEBE}', Some('\u{FEBF}'), Some('\u{FEC0}')), // DAD
        '\u{0637}' => ('\u{FEC1}', '\u{FEC2}', Some('\u{FEC3}'), Some('\u{FEC4}')), // TAH
        '\u{0638}' => ('\u{FEC5}', '\u{FEC6}', Some('\u{FEC7}'), Some('\u{FEC8}')), // ZAH
        '\u{0639}' => ('\u{FEC9}', '\u{FECA}', Some('\u{FECB}'), Some('\u{FECC}')), // AIN
        '\u{063A}' => ('\u{FECD}', '\u{FECE}', Some('\u{FECF}'), Some('\u{FED0}')), // GHAIN
        '\u{0641}' => ('\u{FED1}', '\u{FED2}', Some('\u{FED3}'), Some('\u{FED4}')), // FEH
        '\u{0642}' => ('\u{FED5}', '\u{FED6}', Some('\u{FED7}'), Some('\u{FED8}')), // QAF
        '\u{0643}' => ('\u{FED9}', '\u{FEDA}', Some('\u{FEDB}'), Some('\u{FEDC}')), // KAF
        '\u{0644}' => ('\u{FEDD}', '\u{FEDE}', Some('\u{FEDF}'), Some('\u{FEE0}')), // LAM
        '\u{0645}' => ('\u{FEE1}', '\u{FEE2}', Some('\u{FEE3}'), Some('\u{FEE4}')), // MEEM
        '\u{0646}' => ('\u{FEE5}', '\u{FEE6}', Some('\u{FEE7}'), Some('\u{FEE8}')), // NOON
        '\u{0647}' => ('\u{FEE9}', '\u{FEEA}', Some('\u{FEEB}'), Some('\u{FEEC}')), // HEH
        '\u{0648}' => ('\u{FEED}', '\u{FEEE}', None, None),                         // WAW
        '\u{0649}' => ('\u{FEEF}', '\u{FEF0}', None, None),                         // ALEF MAKSURA
        '\u{064A}' => ('\u{FEF1}', '\u{FEF2}', Some('\u{FEF3}'), Some('\u{FEF4}')), // YEH
        _ => return None,
    })
}

fn is_arabic_transparent(c: char) -> bool {
    matches!(c as u32, 0x064B..=0x065F | 0x0670 | 0x06D6..=0x06ED)
}

fn joins_left(c: char) -> bool {
    c == '\u{0640}' // TATWEEL
        || arabic_forms(c).is_some_and(|(_, _, init, _)| init.is_some())
}

fn joins_right(c: char) -> bool {
    c == '\u{0640}' || (c != '\u{0621}' && arabic_forms(c).is_some())
}

fn lam_alef_ligature(alef: char, prev_joins_left: bool) -> Option<char> {
    Some(match (alef, prev_joins_left) {
        ('\u{0622}', false) => '\u{FEF5}',
        ('\u{0622}', true) => '\u{FEF6}',
        ('\u{0623}', false) => '\u{FEF7}',
        ('\u{0623}', true) => '\u{FEF8}',
        ('\u{0625}', false) => '\u{FEF9}',
        ('\u{0625}', true) => '\u{FEFA}',
        ('\u{0627}', false) => '\u{FEFB}',
        ('\u{0627}', true) => '\u{FEFC}',
        _ => return None,
    })
}

/// Aplica modelagem contextual (shaping) para caracteres árabes, incluindo ligaduras
/// `Lam-Alef`, preservando diacríticos e caracteres não-árabes inalterados.
pub fn shape_arabic_contextual(input: &str) -> String {
    if !input.chars().any(|c| matches!(c as u32, 0x0621..=0x064A)) {
        return input.to_string();
    }
    let chars: Vec<char> = input.chars().collect();
    let len = chars.len();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;

    while i < len {
        let Some(&c) = chars.get(i) else {
            break;
        };
        let prev_non_trans = (0..i).rev().find_map(|idx| {
            chars
                .get(idx)
                .copied()
                .filter(|&ch| !is_arabic_transparent(ch))
        });
        let prev_left = prev_non_trans.is_some_and(joins_left);

        // Ligadura obrigatória LAM + ALEF (ignorando marcas transparentes intermediárias)
        if c == '\u{0644}' {
            let mut next_idx = i + 1;
            while next_idx < len
                && chars
                    .get(next_idx)
                    .copied()
                    .is_some_and(is_arabic_transparent)
            {
                next_idx += 1;
            }
            if let Some(lig) = chars
                .get(next_idx)
                .copied()
                .and_then(|alef| lam_alef_ligature(alef, prev_left))
            {
                out.push(lig);
                for &t in chars.get(i + 1..next_idx).unwrap_or(&[]) {
                    out.push(t);
                }
                i = next_idx + 1;
                continue;
            }
        }

        if let Some((iso, fin, init, med)) = arabic_forms(c) {
            let next_non_trans = ((i + 1)..len).find_map(|idx| {
                chars
                    .get(idx)
                    .copied()
                    .filter(|&ch| !is_arabic_transparent(ch))
            });
            let next_right = next_non_trans.is_some_and(joins_right);
            let shaped = match (prev_left, next_right) {
                (true, true) => med.unwrap_or(fin),
                (true, false) => fin,
                (false, true) => init.unwrap_or(iso),
                (false, false) => iso,
            };
            out.push(shaped);
        } else {
            out.push(c);
        }
        i += 1;
    }
    out
}

/// Processa quebra de linha inteligente (UAX #14), shaping árabe e reordenação
/// bidirecional (UAX #9) com direção automática.
pub fn layout_text_lines(
    text: &str,
    font: &FontArc,
    scale: PxScale,
    tracking_px: f32,
    wrap: bool,
    max_line_width_px: f32,
) -> Vec<(String, f32)> {
    layout_text_lines_directed(
        text,
        font,
        scale,
        tracking_px,
        wrap,
        max_line_width_px,
        TextDirection::Auto,
    )
}

/// Processa quebra de linha inteligente (UAX #14), shaping árabe e reordenação
/// bidirecional (UAX #9) respeitando a direção base informada (`Auto`, `Ltr`, `Rtl`).
pub fn layout_text_lines_directed(
    text: &str,
    font: &FontArc,
    scale: PxScale,
    tracking_px: f32,
    wrap: bool,
    max_line_width_px: f32,
    direction: TextDirection,
) -> Vec<(String, f32)> {
    let sf = font.as_scaled(scale);
    let measure_str = |s: &str| -> f32 {
        let mut x = 0.0f32;
        let mut prev = None;
        for (count, c) in s.chars().enumerate() {
            let g = font.glyph_id(c);
            if let Some(p) = prev {
                x += sf.kern(p, g);
            }
            x += sf.h_advance(g);
            if count > 0 {
                x += tracking_px;
            }
            prev = Some(g);
        }
        x
    };

    let mut final_lines = Vec::new();

    // Divide primeiramente por quebras de linha explícitas
    for raw_line in text.split('\n') {
        let trimmed = raw_line.trim_end_matches('\r');
        if wrap && max_line_width_px > 10.0 {
            // Usa unicode-linebreak (UAX #14) para encontrar pontos de quebra válidos
            let mut current_start = 0;
            let mut last_break_idx = 0;

            for (break_idx, break_type) in unicode_linebreak::linebreaks(trimmed) {
                let candidate = &trimmed[current_start..break_idx];
                let w = measure_str(candidate.trim_end());
                if w > max_line_width_px && last_break_idx > current_start {
                    // Quebra na oportunidade anterior
                    let sub = trimmed[current_start..last_break_idx].trim_end();
                    if !sub.is_empty() {
                        final_lines.push(sub);
                    }
                    current_start = last_break_idx;
                }
                last_break_idx = break_idx;
                if break_type == unicode_linebreak::BreakOpportunity::Mandatory {
                    let sub = trimmed[current_start..break_idx].trim_end();
                    if !sub.is_empty() {
                        final_lines.push(sub);
                    }
                    current_start = break_idx;
                }
            }
            let rem = trimmed[current_start..].trim_end();
            if !rem.is_empty() || final_lines.is_empty() {
                final_lines.push(rem);
            }
        } else {
            final_lines.push(trimmed);
        }
    }

    // Aplica shaping contextual árabe + UAX #9 Bidirectional Algorithm (unicode-bidi)
    let default_level = match direction {
        TextDirection::Auto => None,
        TextDirection::Ltr => Some(unicode_bidi::Level::ltr()),
        TextDirection::Rtl => Some(unicode_bidi::Level::rtl()),
    };
    let mut out = Vec::with_capacity(final_lines.len());
    for line in final_lines {
        let shaped = shape_arabic_contextual(line);
        let bidi_info = unicode_bidi::BidiInfo::new(&shaped, default_level);
        let needs_reorder = bidi_info.has_rtl() || direction == TextDirection::Rtl;
        let visual_text = if needs_reorder {
            let mut reordered = String::with_capacity(shaped.len());
            for para in &bidi_info.paragraphs {
                let line_str = bidi_info.reorder_line(para, para.range.clone());
                reordered.push_str(&line_str);
            }
            reordered
        } else {
            shaped
        };
        let w = measure_str(&visual_text);
        out.push((visual_text, w));
    }

    out
}

/// Rasteriza linhas de texto numa máscara de cobertura do tamanho do quadro.
fn layout_mask(
    ts: &TextSpec,
    text: &str,
    font: &FontArc,
    w: u32,
    h: u32,
    offset: (f32, f32),
) -> Laid {
    let (wu, hu) = (w as usize, h as usize);
    let mut mask = vec![0f32; wu * hu];
    let want = ts.highlight_word.map(|n| n as usize);
    let mut hl = want.map(|_| vec![0f32; wu * hu]);
    // shortcut: conta palavras na ordem desenhada; em texto RTL a ordem pode
    // não bater com a fala, corrigir se legenda RTL animada for pedida
    let mut word = 0usize;
    let mut in_word = false;
    let px = (ts.size / 100.0 * h as f32).max(4.0);
    let scale = PxScale::from(px);
    let sf = font.as_scaled(scale);
    let tracking_px = ts.tracking * px;
    let max_wrap_w = (ts.wrap_width / 100.0 * w as f32).max(50.0);
    let line_h = (sf.ascent() - sf.descent() + sf.line_gap()) * ts.line_spacing.max(0.5);

    let laid_lines = layout_text_lines_directed(
        text,
        font,
        scale,
        tracking_px,
        ts.wrap,
        max_wrap_w,
        ts.direction,
    );
    let block_w = laid_lines.iter().map(|(_, w)| *w).fold(0.0, f32::max);
    let block_h = line_h * laid_lines.len() as f32;
    let cx = ts.x * w as f32 + offset.0;
    let cy = ts.y * h as f32 + offset.1;
    let top = cy - block_h / 2.0;

    for (li, (line, lw)) in laid_lines.iter().enumerate() {
        let x0 = match ts.align {
            TextAlign::Left => cx - block_w / 2.0,
            TextAlign::Center => cx - lw / 2.0,
            TextAlign::Right => cx + block_w / 2.0 - lw,
        };
        let baseline = top + li as f32 * line_h + sf.ascent();
        if baseline + line_h < 0.0 || baseline - line_h > h as f32 {
            continue;
        }
        let mut x = x0;
        let mut prev = None;
        if in_word {
            word += 1;
            in_word = false;
        }
        for (count, c) in line.chars().enumerate() {
            if c.is_whitespace() {
                if in_word {
                    word += 1;
                }
                in_word = false;
            } else {
                in_word = true;
            }
            let lit = want == Some(word) && in_word;
            let gid = font.glyph_id(c);
            if let Some(p) = prev {
                x += sf.kern(p, gid);
            }
            if count > 0 {
                x += tracking_px;
            }
            let glyph = gid.with_scale_and_position(scale, point(x, baseline));
            x += sf.h_advance(gid);
            prev = Some(gid);
            if let Some(og) = font.outline_glyph(glyph) {
                let b = og.px_bounds();
                og.draw(|gx, gy, cov| {
                    let px = b.min.x as i32 + gx as i32;
                    let py = b.min.y as i32 + gy as i32;
                    if px >= 0 && py >= 0 && (px as usize) < wu && (py as usize) < hu {
                        let i = py as usize * wu + px as usize;
                        let m = &mut mask[i];
                        *m = (*m + cov).min(1.0);
                        if lit {
                            if let Some(v) = hl.as_mut().and_then(|h| h.get_mut(i)) {
                                *v = (*v + cov).min(1.0);
                            }
                        }
                    }
                });
            }
        }
    }
    Laid {
        mask,
        hl,
        w: wu,
        h: hu,
    }
}

/// Dilatação (max) separável com raio r.
fn dilate(m: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    if r == 0 {
        return m.to_vec();
    }
    let mut tmp = vec![0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let a = x.saturating_sub(r);
            let b = (x + r).min(w - 1);
            let mut v = 0f32;
            for xx in a..=b {
                v = v.max(m[y * w + xx]);
            }
            tmp[y * w + x] = v;
        }
    }
    let mut out = vec![0f32; w * h];
    for y in 0..h {
        let a = y.saturating_sub(r);
        let b = (y + r).min(h - 1);
        for x in 0..w {
            let mut v = 0f32;
            for yy in a..=b {
                v = v.max(tmp[yy * w + x]);
            }
            out[y * w + x] = v;
        }
    }
    out
}

pub fn box_blur_mask(m: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    if r == 0 {
        return m.to_vec();
    }
    let norm = 1.0 / (2 * r + 1) as f32;
    let mut tmp = vec![0f32; w * h];
    for y in 0..h {
        let row = &m[y * w..(y + 1) * w];
        let mut acc = 0f32;
        acc += row.iter().take(r.min(w - 1) + 1).sum::<f32>();
        acc += row[0] * r as f32;
        for x in 0..w {
            tmp[y * w + x] = acc * norm;
            let add = row[(x + r + 1).min(w - 1)];
            let sub = row[x.saturating_sub(r)];
            acc += add - sub;
        }
    }
    let mut out = vec![0f32; w * h];
    for x in 0..w {
        let mut acc = 0f32;
        for i in 0..=r.min(h - 1) {
            acc += tmp[i * w + x];
        }
        acc += tmp[x] * r as f32;
        for y in 0..h {
            out[y * w + x] = acc * norm;
            let add = tmp[(y + r + 1).min(h - 1) * w + x];
            let sub = tmp[y.saturating_sub(r) * w + x];
            acc += add - sub;
        }
    }
    out
}

fn render_text(ts: &TextSpec, t: f64, w: u32, h: u32, fonts: &Fonts) -> RgbaImage {
    let mut img = RgbaImage::from_pixel(w, h, image::Rgba(rgba8(ts.background)));
    let Some(font) = fonts.get(&ts.font_path) else {
        return img;
    };
    let dur = ts.anim_duration.max(0.1) as f64;
    let prog = (t / dur).clamp(0.0, 1.0) as f32;
    let mut text = ts.text.clone();
    let mut offset = (0.0f32, 0.0f32);
    let mut alpha = 1.0f32;
    match ts.anim {
        TextAnim::None => {}
        TextAnim::ScrollUp => {
            let lines = ts.text.split('\n').count() as f32;
            let block = lines * ts.size / 100.0 * h as f32 * ts.line_spacing * 1.2;
            let travel = h as f32 + block;
            // começa abaixo do quadro e termina acima
            let start = h as f32 * (1.0 - ts.y) + block / 2.0;
            offset.1 = start - travel * prog;
        }
        TextAnim::CrawlLeft => {
            let approx_w = ts.text.chars().count() as f32 * ts.size / 100.0 * h as f32 * 0.55;
            let start = w as f32 * (1.0 - ts.x) + approx_w / 2.0;
            offset.0 = start - (w as f32 + approx_w) * prog;
        }
        TextAnim::Typewriter => {
            let n = ts.text.chars().count();
            let shown = ((prog / 0.8).min(1.0) * n as f32).round() as usize;
            text = ts.text.chars().take(shown).collect();
        }
        TextAnim::FadeInOut => {
            let edge = 0.2;
            alpha = if prog < edge {
                prog / edge
            } else if prog > 1.0 - edge {
                (1.0 - prog) / edge
            } else {
                1.0
            };
        }
        TextAnim::PopIn => {
            let k = (prog / 0.25).clamp(0.0, 1.0);
            let ease_out_back = 1.0 - (1.0 - k).powi(3);
            alpha = ease_out_back;
            offset.1 = (1.0 - ease_out_back) * (h as f32 * 0.08);
        }
        TextAnim::SlideUp => {
            let k = (prog / 0.3).clamp(0.0, 1.0);
            let ease = 1.0 - (1.0 - k).powi(3);
            alpha = ease;
            offset.1 = (1.0 - ease) * (h as f32 * 0.18);
        }
        TextAnim::SlideLeft => {
            let k = (prog / 0.3).clamp(0.0, 1.0);
            let ease = 1.0 - (1.0 - k).powi(3);
            alpha = ease;
            offset.0 = (1.0 - ease) * (w as f32 * 0.22);
        }
        TextAnim::ZoomIn => {
            let k = (prog / 0.3).clamp(0.0, 1.0);
            alpha = k;
        }
        TextAnim::Glitch => {
            let frame_seed = (t.max(0.0) * 24.0).floor() as u32;
            let burst = hash32(frame_seed ^ 0x51A3) % 100;
            if burst < 25 {
                let jitter = ((hash32(frame_seed ^ 0x9C11) & 0xFF) as f32 / 128.0 - 1.0)
                    * (w as f32 * 0.025);
                offset.0 = jitter;
            }
            alpha = if prog < 0.08 { prog / 0.08 } else { 1.0 };
        }
        TextAnim::LowerThirdBar => {
            let k = (prog / 0.28).clamp(0.0, 1.0);
            let ease = 1.0 - (1.0 - k).powi(3);
            alpha = ease;
            offset.0 = -(1.0 - ease) * (w as f32 * 0.06);
            // Desenha tarja animada de terço inferior no fundo antes do texto
            let bar_w = (w as f32 * 0.42 * ease) as u32;
            let bar_h = ((h as f32 * 0.14).max(12.0)) as u32;
            let cy = (ts.y.clamp(0.0, 1.0) * h as f32) as i32;
            let y0 = (cy - bar_h as i32 / 2).max(0) as u32;
            let y1 = (y0 + bar_h).min(h);
            let x0 = ((ts.x.clamp(0.0, 1.0) * w as f32) as u32).saturating_sub(bar_w / 2);
            let x1 = (x0 + bar_w).min(w);
            let accent_w = (w / 120).max(4);
            for yy in y0..y1 {
                for xx in x0..x1 {
                    let is_accent = xx < x0 + accent_w;
                    let px = if is_accent {
                        [45, 165, 255, (230.0 * ease) as u8]
                    } else {
                        [18, 22, 30, (195.0 * ease) as u8]
                    };
                    img.put_pixel(xx, yy, image::Rgba(px));
                }
            }
        }
    }
    let laid = layout_mask(ts, &text, &font, w, h, offset);
    let (wu, hu) = (laid.w, laid.h);
    let outline_px = (ts.outline / 100.0 * h as f32).round() as usize;
    let outline = if outline_px > 0 {
        Some(box_blur_mask(
            &dilate(&laid.mask, wu, hu, outline_px),
            wu,
            hu,
            1,
        ))
    } else {
        None
    };
    let shadow = if ts.shadow {
        let base = outline.as_ref().unwrap_or(&laid.mask);
        let r = ((h as f32) * 0.006).max(1.0) as usize;
        let blurred = box_blur_mask(base, wu, hu, r);
        let off = ((h as f32) * 0.006).max(1.0) as usize;
        let mut s = vec![0f32; wu * hu];
        for y in off..hu {
            for x in off..wu {
                s[y * wu + x] = blurred[(y - off) * wu + (x - off)];
            }
        }
        Some(s)
    } else {
        None
    };
    let fill = ts.color;
    let oc = ts.outline_color;
    for (i, px) in img.as_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let mut c = [
            px[0] as f32 / 255.0,
            px[1] as f32 / 255.0,
            px[2] as f32 / 255.0,
            px[3] as f32 / 255.0,
        ];
        let mut over = |col: [f32; 3], a: f32| {
            let a = a.clamp(0.0, 1.0) * alpha;
            if a <= 0.0 {
                return;
            }
            let out_a = a + c[3] * (1.0 - a);
            for k in 0..3 {
                c[k] = if out_a > 0.0 {
                    (col[k] * a + c[k] * c[3] * (1.0 - a)) / out_a
                } else {
                    0.0
                };
            }
            c[3] = out_a;
        };
        if let Some(s) = &shadow {
            over([0.0, 0.0, 0.0], s[i] * 0.65);
        }
        if let Some(o) = &outline {
            over([oc[0], oc[1], oc[2]], o[i] * oc[3]);
        }
        over([fill[0], fill[1], fill[2]], laid.mask[i] * fill[3]);
        if let Some(v) = laid.hl.as_ref().and_then(|h| h.get(i)) {
            let hc = ts.highlight_color;
            over([hc[0], hc[1], hc[2]], v * hc[3]);
        }
        px.copy_from_slice(&[to8(c[0]), to8(c[1]), to8(c[2]), to8(c[3])]);
    }
    img
}

/// Renderiza o gerador *Rolagem de Créditos* (`GenSpec::CreditRoll`):
/// título principal, cabeçalhos (`# Seção`), pares em duas colunas (`Função | Nome`) e linhas livres,
/// com rolagem vertical contínua ou letreiro horizontal (*crawl*).
fn render_credit_roll(
    cr: &crate::model::CreditRollSpec,
    t: f64,
    w: u32,
    h: u32,
    fonts: &Fonts,
) -> RgbaImage {
    let mut img = RgbaImage::from_pixel(w, h, image::Rgba(rgba8(cr.background)));
    let Some(font) = fonts.get(&cr.font_path) else {
        return img;
    };
    let dur = f64::from(cr.scroll_duration.max(0.5));
    let prog = (t / dur).clamp(0.0, 1.0) as f32;
    let base_px = (cr.font_size.clamp(1.5, 30.0) / 100.0 * h as f32).max(10.0);
    let line_h = base_px * cr.line_spacing.clamp(0.8, 4.0);

    let draw_str =
        |img: &mut RgbaImage, text: &str, scale_px: f32, x0: f32, baseline: f32, col: [f32; 4]| {
            if baseline + scale_px < -8.0 || baseline - scale_px > h as f32 + 8.0 {
                return;
            }
            let scale = PxScale::from(scale_px);
            let sf = font.as_scaled(scale);
            let mut x = x0;
            let mut prev = None;
            for ch in text.chars() {
                let gid = font.glyph_id(ch);
                if let Some(p) = prev {
                    x += sf.kern(p, gid);
                }
                let glyph = gid.with_scale_and_position(scale, point(x, baseline));
                x += sf.h_advance(gid);
                prev = Some(gid);
                if let Some(og) = font.outline_glyph(glyph) {
                    let b = og.px_bounds();
                    og.draw(|gx, gy, cov| {
                        let px = b.min.x as i32 + gx as i32;
                        let py = b.min.y as i32 + gy as i32;
                        if px >= 0 && py >= 0 && (px as u32) < w && (py as u32) < h {
                            let a = (cov * col[3]).clamp(0.0, 1.0);
                            if a <= 0.0 {
                                return;
                            }
                            let dst = img.get_pixel_mut(px as u32, py as u32);
                            let da = f32::from(dst[3]) / 255.0;
                            let out_a = a + da * (1.0 - a);
                            if out_a > 0.0 {
                                for k in 0..3 {
                                    let dc = f32::from(dst[k]) / 255.0;
                                    let nc = (col[k] * a + dc * da * (1.0 - a)) / out_a;
                                    dst[k] = to8(nc);
                                }
                                dst[3] = to8(out_a);
                            }
                        }
                    });
                }
            }
        };

    let measure_w = |text: &str, scale_px: f32| -> f32 {
        let scale = PxScale::from(scale_px);
        let sf = font.as_scaled(scale);
        let mut x = 0.0_f32;
        let mut prev = None;
        for ch in text.chars() {
            let gid = font.glyph_id(ch);
            if let Some(p) = prev {
                x += sf.kern(p, gid);
            }
            x += sf.h_advance(gid);
            prev = Some(gid);
        }
        x
    };

    if cr.crawl_horizontal {
        let mut flat = String::new();
        if !cr.title.trim().is_empty() {
            flat.push_str(cr.title.trim());
            flat.push_str("   •   ");
        }
        for line in cr.lines.lines() {
            let tr = line.trim().trim_start_matches('#').trim();
            if tr.is_empty() {
                continue;
            }
            flat.push_str(&tr.replace('|', " — "));
            flat.push_str("   •   ");
        }
        let tw = measure_w(&flat, base_px);
        let x0 = w as f32 - (w as f32 + tw) * prog;
        let y0 = h as f32 * 0.85;
        draw_str(&mut img, &flat, base_px, x0, y0, cr.color);
        return img;
    }

    enum Row<'a> {
        Title(&'a str),
        Header(&'a str),
        Pair(&'a str, &'a str),
        Plain(&'a str),
        Blank,
    }
    let mut rows: Vec<Row<'_>> = Vec::new();
    if !cr.title.trim().is_empty() {
        rows.push(Row::Title(cr.title.trim()));
        rows.push(Row::Blank);
    }
    for raw in cr.lines.lines() {
        let s = raw.trim();
        if s.is_empty() {
            rows.push(Row::Blank);
        } else if let Some(h_txt) = s.strip_prefix('#') {
            rows.push(Row::Header(h_txt.trim()));
        } else if let Some((l, r)) = s.split_once('|') {
            rows.push(Row::Pair(l.trim(), r.trim()));
        } else {
            rows.push(Row::Plain(s));
        }
    }

    let total_h = rows.len() as f32 * line_h + line_h * 1.5;
    let start_y = h as f32 + base_px;
    let y_base = start_y - (h as f32 + total_h) * prog;
    let mid_x = w as f32 * 0.5;
    let gap = (w as f32 * 0.025).max(12.0);

    for (i, row) in rows.iter().enumerate() {
        let y = y_base + i as f32 * line_h;
        match row {
            Row::Title(s) => {
                let sc = base_px * 1.45;
                let tw = measure_w(s, sc);
                draw_str(&mut img, s, sc, mid_x - tw * 0.5, y, cr.header_color);
            }
            Row::Header(s) => {
                let sc = base_px * 1.15;
                let tw = measure_w(s, sc);
                draw_str(&mut img, s, sc, mid_x - tw * 0.5, y, cr.header_color);
            }
            Row::Pair(role, person) => {
                let rw = measure_w(role, base_px);
                draw_str(
                    &mut img,
                    role,
                    base_px,
                    mid_x - gap - rw,
                    y,
                    cr.header_color,
                );
                draw_str(&mut img, person, base_px, mid_x + gap, y, cr.color);
            }
            Row::Plain(s) => {
                let tw = measure_w(s, base_px);
                draw_str(&mut img, s, base_px, mid_x - tw * 0.5, y, cr.color);
            }
            Row::Blank => {}
        }
    }
    img
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Legenda animada: só a palavra destacada sai na cor de destaque; sem
    /// destaque, nada sai nessa cor.
    #[test]
    fn destaque_pinta_so_a_palavra_escolhida() {
        let fonts = Fonts::default();
        let ts = TextSpec {
            text: "AAAA BBBB".into(),
            size: 30.0,
            shadow: false,
            highlight_word: Some(1),
            ..TextSpec::default()
        };
        let amarelo = |img: &RgbaImage, esquerda: bool| {
            img.enumerate_pixels()
                .filter(|(x, _, p)| (*x < 160) == esquerda && p[3] > 200 && p[0] > 200 && p[2] < 80)
                .count()
        };
        let img = render_text(&ts, 0.0, 320, 120, &fonts);
        assert_eq!(amarelo(&img, true), 0, "a primeira palavra fica branca");
        assert!(amarelo(&img, false) > 50, "a segunda palavra fica amarela");
        let sem = TextSpec {
            highlight_word: None,
            ..ts
        };
        let img = render_text(&sem, 0.0, 320, 120, &fonts);
        assert_eq!(amarelo(&img, false), 0);
    }

    #[test]
    fn layout_texto_tracking_bidi_e_quebra_de_linha() {
        let fonts = Fonts::default();
        let font = fonts.get("").expect("fonte padrão deve carregar");
        let scale = PxScale::from(24.0);

        // 1. Tracking aumenta a largura medida do texto
        let normal = layout_text_lines("NEOVEG", &font, scale, 0.0, false, 1000.0);
        let tracked = layout_text_lines("NEOVEG", &font, scale, 5.0, false, 1000.0);
        assert_eq!(normal.len(), 1);
        assert_eq!(tracked.len(), 1);
        assert!(tracked[0].1 > normal[0].1);

        // 2. Quebra de linha inteligente UAX #14 quebra texto longo em múltiplas linhas
        let long_text =
            "O rápido cachorro marrom pula sobre o cão preguiçoso na timeline do editor";
        let wrapped = layout_text_lines(long_text, &font, scale, 0.0, true, 200.0);
        assert!(wrapped.len() > 1, "deve quebrar em múltiplas linhas");

        // 3. Suporte Bidirecional UAX #9 para textos em árabe / hebraico
        let hebrew_text = "שלום עולם 123";
        let bidi_lines = layout_text_lines_directed(
            hebrew_text,
            &font,
            scale,
            0.0,
            false,
            1000.0,
            TextDirection::Rtl,
        );
        assert_eq!(bidi_lines.len(), 1);
        assert!(!bidi_lines[0].0.is_empty());
        assert!(bidi_lines[0].1 > 0.0);

        // 4. Shaping contextual árabe + ligadura Lam-Alef + texto não-árabe preservado
        assert_eq!(shape_arabic_contextual("Neoveg 2026"), "Neoveg 2026");
        assert_eq!(shape_arabic_contextual(""), "");
        let salam = shape_arabic_contextual("سلام");
        assert!(salam.contains('\u{FEFC}'));
        assert_eq!(shape_arabic_contextual("لا"), "\u{FEFB}");
        let arabic_lines = layout_text_lines_directed(
            "مرحبا بالعالم",
            &font,
            scale,
            0.0,
            false,
            1000.0,
            TextDirection::Rtl,
        );
        assert_eq!(arabic_lines.len(), 1);
        assert!(!arabic_lines[0].0.is_empty());
    }

    #[test]
    fn novos_geradores_vegas_renderizam_e_toleram_entradas_hostis() {
        let fonts = Fonts::default();
        // Todas as formas geométricas
        for kind in ShapeKind::ALL {
            let sh = ShapeSpec {
                kind,
                ..ShapeSpec::default()
            };
            let img = render(&GenSpec::Shape(sh), 0.0, 96, 54, &fonts);
            assert_eq!((img.width(), img.height()), (96, 54), "{kind:?}");
            assert!(img.pixels().any(|p| p.0[3] > 0), "{kind:?} vazio");
        }
        // Contador / cronômetro
        let ct = CounterSpec {
            start_value: 65.0,
            end_value: 0.0,
            duration: 65.0,
            format: CounterFormat::MmSs,
            ..CounterSpec::default()
        };
        assert_eq!(format_counter_text(&ct, 0.0), "01:05");
        assert_eq!(format_counter_text(&ct, 65.0), "00:00");
        let c_img = render(&GenSpec::Counter(ct), 10.0, 96, 54, &fonts);
        assert_eq!((c_img.width(), c_img.height()), (96, 54));

        // Barras broadcast
        for standard in BroadcastBarsStandard::ALL {
            let img = render(&GenSpec::BroadcastBars { standard }, 0.0, 96, 54, &fonts);
            assert_eq!((img.width(), img.height()), (96, 54), "{standard:?}");
        }

        // Gradientes avançados multi-cor
        for kind in GradientKind::ALL {
            let cg = ColorGradientSpec {
                kind,
                ..ColorGradientSpec::default()
            };
            let img = render(&GenSpec::ColorGradient(cg), 0.0, 64, 36, &fonts);
            assert_eq!((img.width(), img.height()), (64, 36), "{kind:?}");
        }

        // Ruídos procedurais avançados
        for style in ProNoiseStyle::ALL {
            let pn = ProNoiseSpec {
                style,
                ..ProNoiseSpec::default()
            };
            let img = render(&GenSpec::ProNoise(pn), 1.5, 64, 36, &fonts);
            assert_eq!((img.width(), img.height()), (64, 36), "{style:?}");
        }

        // Animações de texto novas (incluindo LowerThirdBar com tarja)
        for anim in TextAnim::ALL {
            let ts = TextSpec {
                text: "Teste".into(),
                anim,
                ..TextSpec::default()
            };
            let img = render(&GenSpec::Text(ts), 1.0, 96, 54, &fonts);
            assert_eq!((img.width(), img.height()), (96, 54), "{anim:?}");
        }

        // Entradas hostis (§0.4) nunca entram em pânico
        let bad_shape = ShapeSpec {
            x: f32::NAN,
            y: f32::INFINITY,
            width: -5.0,
            height: f32::NAN,
            rotation: f32::INFINITY,
            sides: 0,
            ..ShapeSpec::default()
        };
        let _ = render(&GenSpec::Shape(bad_shape), f64::NAN, 16, 16, &fonts);
    }
}
