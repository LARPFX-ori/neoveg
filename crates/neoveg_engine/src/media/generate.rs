//! Geradores de mídia (Media Generators): cor sólida, gradientes, xadrez,
//! barras de cor, ruído e títulos/texto com animação.

use crate::model::{GenSpec, TextAlign, TextAnim, TextDirection, TextSpec};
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
    }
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

fn text_anim_state(ts: &TextSpec, t: f64, w: u32, h: u32) -> (String, (f32, f32), f32) {
    let wf = w.max(1) as f32;
    let hf = h.max(1) as f32;
    let size = if ts.size.is_finite() {
        ts.size.clamp(0.5, 100.0)
    } else {
        10.0
    };
    let line_spacing = if ts.line_spacing.is_finite() {
        ts.line_spacing.clamp(0.5, 5.0)
    } else {
        1.2
    };
    let x = if ts.x.is_finite() { ts.x } else { 0.5 };
    let y = if ts.y.is_finite() { ts.y } else { 0.5 };
    let dur = if ts.anim_duration.is_finite() {
        ts.anim_duration.max(0.1) as f64
    } else {
        5.0
    };
    let t = if t.is_finite() { t } else { 0.0 };
    let prog = (t / dur).clamp(0.0, 1.0) as f32;
    let mut text = ts.text.clone();
    let mut offset = (0.0f32, 0.0f32);
    let mut alpha = 1.0f32;
    match ts.anim {
        TextAnim::None => {}
        TextAnim::ScrollUp => {
            let lines = ts.text.split('\n').count() as f32;
            let block = lines * size / 100.0 * hf * line_spacing * 1.2;
            let travel = hf + block;
            // começa abaixo do quadro e termina acima
            let start = hf * (1.0 - y) + block / 2.0;
            offset.1 = start - travel * prog;
        }
        TextAnim::CrawlLeft => {
            let approx_w = ts.text.chars().count() as f32 * size / 100.0 * hf * 0.55;
            let start = wf * (1.0 - x) + approx_w / 2.0;
            offset.0 = start - (wf + approx_w) * prog;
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
    }
    (text, offset, alpha)
}

/// Calcula a caixa envolvente normalizada (`[x0, y0, x1, y1]` em `0..1` da imagem)
/// e o ponto central (`[cx, cy]`) do texto `ts` no instante `t`, seguindo o mesmo
/// layout usado por `render_text`. Usado pelos controles interativos na Prévia de Vídeo.
pub fn measure_text_bounds(
    ts: &TextSpec,
    t: f64,
    w: u32,
    h: u32,
    fonts: &Fonts,
) -> ([f32; 4], [f32; 2]) {
    let w = w.max(1);
    let h = h.max(1);
    let (wf, hf) = (w as f32, h as f32);
    let size = if ts.size.is_finite() {
        ts.size.clamp(0.5, 100.0)
    } else {
        10.0
    };
    let line_spacing = if ts.line_spacing.is_finite() {
        ts.line_spacing.clamp(0.5, 5.0)
    } else {
        1.2
    };
    let tracking = if ts.tracking.is_finite() {
        ts.tracking.clamp(-0.5, 2.0)
    } else {
        0.0
    };
    let wrap_width = if ts.wrap_width.is_finite() {
        ts.wrap_width.clamp(10.0, 100.0)
    } else {
        80.0
    };
    let x = if ts.x.is_finite() {
        ts.x.clamp(-10.0, 10.0)
    } else {
        0.5
    };
    let y = if ts.y.is_finite() {
        ts.y.clamp(-10.0, 10.0)
    } else {
        0.5
    };

    let (text, offset, _alpha) = text_anim_state(ts, t, w, h);
    let px = (size / 100.0 * hf).max(4.0);
    let max_wrap_w = (wrap_width / 100.0 * wf).max(50.0);

    let (block_w, block_h) = if let Some(font) = fonts.get(&ts.font_path) {
        let scale = PxScale::from(px);
        let sf = font.as_scaled(scale);
        let tracking_px = tracking * px;
        let line_h =
            (sf.ascent() - sf.descent() + sf.line_gap()).max(px * 0.5) * line_spacing.max(0.5);
        let laid_lines = layout_text_lines_directed(
            &text,
            &font,
            scale,
            tracking_px,
            ts.wrap,
            max_wrap_w,
            ts.direction,
        );
        let bw = laid_lines
            .iter()
            .map(|(_, lw)| *lw)
            .fold(0.0f32, f32::max)
            .max(px * 0.8);
        let bh = (line_h * laid_lines.len().max(1) as f32).max(px);
        (bw, bh)
    } else {
        let lines_count = text.split('\n').count().max(1) as f32;
        let max_chars = text
            .split('\n')
            .map(|l| l.chars().count())
            .max()
            .unwrap_or(1)
            .max(1) as f32;
        let raw_w = max_chars * px * 0.55;
        let bw = if ts.wrap {
            raw_w.min(max_wrap_w)
        } else {
            raw_w
        }
        .max(px * 0.8);
        let bh = (lines_count * px * line_spacing.max(0.5)).max(px);
        (bw, bh)
    };

    // Quando a quebra automática está ativa, a caixa cobre ao menos a largura de quebra
    // configurada para que as alças laterais correspondam 1:1 a `wrap_width`.
    let eff_w = if ts.wrap {
        block_w.max(max_wrap_w)
    } else {
        block_w
    };
    let cx = x * wf + offset.0;
    let cy = y * hf + offset.1;
    let bounds = [
        (cx - eff_w * 0.5) / wf,
        (cy - block_h * 0.5) / hf,
        (cx + eff_w * 0.5) / wf,
        (cy + block_h * 0.5) / hf,
    ];
    (bounds, [cx / wf, cy / hf])
}

fn render_text(ts: &TextSpec, t: f64, w: u32, h: u32, fonts: &Fonts) -> RgbaImage {
    let mut img = RgbaImage::from_pixel(w, h, image::Rgba(rgba8(ts.background)));
    let Some(font) = fonts.get(&ts.font_path) else {
        return img;
    };
    let (text, offset, alpha) = text_anim_state(ts, t, w, h);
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
    fn measure_text_bounds_acompanha_posicao_tamanho_quebra_e_entradas_hostis() {
        let fonts = Fonts::default();
        let ts = TextSpec {
            text: "Neoveg".into(),
            size: 12.0,
            x: 0.5,
            y: 0.5,
            wrap: false,
            ..TextSpec::default()
        };
        let (b, c) = measure_text_bounds(&ts, 0.0, 1280, 720, &fonts);
        assert!((c[0] - 0.5).abs() < 1e-4 && (c[1] - 0.5).abs() < 1e-4);
        assert!(b[0] < 0.5 && b[2] > 0.5 && b[1] < 0.5 && b[3] > 0.5);

        // Aumentar o tamanho amplia a caixa envolvente
        let bigger = TextSpec {
            size: 24.0,
            ..ts.clone()
        };
        let (b2, _) = measure_text_bounds(&bigger, 0.0, 1280, 720, &fonts);
        assert!((b2[2] - b2[0]) > (b[2] - b[0]));
        assert!((b2[3] - b2[1]) > (b[3] - b[1]));

        // Com wrap ligado, a largura da caixa cobre ao menos wrap_width
        let wrapped = TextSpec {
            wrap: true,
            wrap_width: 60.0,
            ..ts.clone()
        };
        let (bw, _) = measure_text_bounds(&wrapped, 0.0, 1280, 720, &fonts);
        assert!((bw[2] - bw[0]) >= 0.59);

        // Entradas hostis (NaN, 0x0, texto vazio) retornam valores finitos sem pânico
        let hostile = TextSpec {
            text: String::new(),
            size: f32::NAN,
            x: f32::INFINITY,
            y: f32::NEG_INFINITY,
            line_spacing: f32::NAN,
            tracking: f32::NAN,
            wrap_width: f32::NAN,
            anim_duration: f32::NAN,
            ..TextSpec::default()
        };
        let (bh, ch) = measure_text_bounds(&hostile, f64::NAN, 0, 0, &fonts);
        assert!(bh.iter().all(|v| v.is_finite()));
        assert!(ch.iter().all(|v| v.is_finite()));
        assert!(bh[2] > bh[0] && bh[3] > bh[1]);
    }
}
