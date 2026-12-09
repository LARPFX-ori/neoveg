//! Geradores de mídia (Media Generators): cor sólida, gradientes, xadrez,
//! barras de cor, ruído e títulos/texto com animação.

use crate::model::{GenSpec, TextAlign, TextAnim, TextDirection, TextSpec};
use ab_glyph::{point, Font, FontArc, FontVec, GlyphId, PxScale, ScaleFont};
use image::RgbaImage;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Fonte aberta `Noto Sans Regular` (`OFL-1.1`) embutida como fallback seguro
/// para renderização de títulos, legendas e créditos mesmo sem fontes no SO.
pub const EMBEDDED_NOTO_SANS_REGULAR: &[u8] =
    include_bytes!("../../../../assets/fonts/NotoSans-Regular.ttf");

/// Limite máximo aceito para leitura de arquivo de fonte em disco (64 MiB, AGENTS.md §0.4).
const MAX_FONT_FILE_BYTES: u64 = 64 * 1024 * 1024;
/// Profundidade máxima de varredura recursiva de pastas de fontes do sistema (§0.5).
const MAX_FONT_SCAN_DEPTH: usize = 4;
/// Quantidade máxima de arquivos de fonte retornados por `list_system_fonts` (§0.4).
const MAX_SYSTEM_FONTS: usize = 2048;
/// Número máximo de faces inspecionadas dentro de uma coleção `.ttc`.
const MAX_TTC_FACES: u32 = 64;

#[derive(Default)]
pub struct Fonts {
    cache: Mutex<HashMap<String, Option<FontArc>>>,
}

fn candidate_default_system_fonts() -> Vec<PathBuf> {
    let win_dir = std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("Fonts");
    vec![
        win_dir.join("segoeui.ttf"),
        win_dir.join("tahoma.ttf"),
        win_dir.join("arial.ttf"),
        PathBuf::from("/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf"),
        PathBuf::from("/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf"),
        PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
        PathBuf::from("/System/Library/Fonts/Supplemental/Arial.ttf"),
        PathBuf::from("/Library/Fonts/Arial.ttf"),
        PathBuf::from("/System/Library/Fonts/SFNS.ttf"),
    ]
}

fn read_bounded_font_bytes(path: &Path) -> Option<Vec<u8>> {
    let file = std::fs::File::open(path).ok()?;
    let meta_len = file.metadata().ok().map_or(0, |m| m.len());
    if meta_len == 0 || meta_len > MAX_FONT_FILE_BYTES {
        return None;
    }
    let cap = usize::try_from(meta_len).ok()?;
    let mut buf = Vec::with_capacity(cap);
    file.take(MAX_FONT_FILE_BYTES.saturating_add(1))
        .read_to_end(&mut buf)
        .ok()?;
    if buf.is_empty() || buf.len() as u64 > MAX_FONT_FILE_BYTES {
        return None;
    }
    Some(buf)
}

/// Devolve o número de faces declaradas em um `.ttc` (`ttcf`) limitado a `MAX_TTC_FACES`,
/// ou `1` para fontes simples `.ttf`/`.otf`.
pub(crate) fn ttc_face_count(bytes: &[u8]) -> u32 {
    if bytes.get(0..4) == Some(b"ttcf") {
        if let Some(raw) = bytes.get(8..12) {
            let n = u32::from_be_bytes([raw[0], raw[1], raw[2], raw[3]]);
            return n.clamp(1, MAX_TTC_FACES);
        }
    }
    1
}

fn has_basic_latin(font: &FontVec) -> bool {
    "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789"
        .chars()
        .all(|c| font.glyph_id(c).0 != 0)
}

fn load_font_arc_from_bytes(bytes: Vec<u8>, require_latin: bool) -> Option<FontArc> {
    let count = ttc_face_count(&bytes);
    if count == 1 {
        let fv = FontVec::try_from_vec_and_index(bytes, 0).ok()?;
        let valid_units = fv
            .units_per_em()
            .is_some_and(|u| (16.0..=16384.0).contains(&u));
        if valid_units && (!require_latin || has_basic_latin(&fv)) {
            return Some(FontArc::new(fv));
        }
        return None;
    }
    for idx in 0..count {
        let Ok(fv) = FontVec::try_from_vec_and_index(bytes.clone(), idx) else {
            continue;
        };
        let valid_units = fv
            .units_per_em()
            .is_some_and(|u| (16.0..=16384.0).contains(&u));
        if !valid_units {
            continue;
        }
        if require_latin && !has_basic_latin(&fv) {
            continue;
        }
        return Some(FontArc::new(fv));
    }
    None
}

/// Fonte embutida (`Noto Sans Regular`, `OFL-1.1`) usada como fallback garantido
/// quando nenhuma fonte do SO está disponível ou quando um glifo falta na fonte principal.
pub(crate) fn embedded_fallback_font() -> Option<FontArc> {
    static EMBEDDED: OnceLock<Option<FontArc>> = OnceLock::new();
    EMBEDDED
        .get_or_init(|| FontArc::try_from_slice(EMBEDDED_NOTO_SANS_REGULAR).ok())
        .clone()
}

/// Tenta localizar uma fonte pelo nome do arquivo (case-insensitive) quando um projeto
/// `.neoveg` salvo em outra máquina/SO aponta para um caminho que não existe localmente.
fn find_system_font_by_filename(path: &str) -> Option<PathBuf> {
    let target = Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())?
        .to_ascii_lowercase();
    if target.is_empty() {
        return None;
    }
    list_system_fonts().into_iter().find_map(|cand| {
        let cname = Path::new(&cand)
            .file_name()
            .and_then(|s| s.to_str())?
            .to_ascii_lowercase();
        (cname == target).then(|| PathBuf::from(cand))
    })
}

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
            read_bounded_font_bytes(Path::new(path))
                .and_then(|b| load_font_arc_from_bytes(b, false))
                .or_else(|| {
                    find_system_font_by_filename(path)
                        .and_then(|p| read_bounded_font_bytes(&p))
                        .and_then(|b| load_font_arc_from_bytes(b, false))
                })
                .or_else(default_font)
        };
        c.insert(path.to_string(), f.clone());
        f
    }
}

fn default_font() -> Option<FontArc> {
    system_font().or_else(embedded_fallback_font)
}

/// Carrega e mantém em cache uma fonte TrueType/OpenType do sistema operacional (§1.5),
/// validando cobertura latina básica (evita fontes de símbolos como Wingdings) e caindo
/// na fonte aberta `Noto Sans` embutida se nenhuma fonte do SO existir.
pub(crate) fn system_font() -> Option<FontArc> {
    static CACHED: OnceLock<Option<FontArc>> = OnceLock::new();
    CACHED
        .get_or_init(|| {
            for p in candidate_default_system_fonts() {
                if let Some(b) = read_bounded_font_bytes(&p) {
                    if let Some(f) = load_font_arc_from_bytes(b, true) {
                        return Some(f);
                    }
                }
            }
            for p in list_system_fonts() {
                if let Some(b) = read_bounded_font_bytes(Path::new(&p)) {
                    if let Some(f) = load_font_arc_from_bytes(b, true) {
                        return Some(f);
                    }
                }
            }
            embedded_fallback_font()
        })
        .clone()
}

fn scan_font_dir(dir: &Path, depth: usize, seen: &mut HashSet<PathBuf>, out: &mut Vec<String>) {
    if depth > MAX_FONT_SCAN_DEPTH || out.len() >= MAX_SYSTEM_FONTS {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        if out.len() >= MAX_SYSTEM_FONTS {
            break;
        }
        let Ok(ft) = e.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let p = e.path();
        if ft.is_dir() {
            scan_font_dir(&p, depth + 1, seen, out);
        } else if ft.is_file() {
            let ext = p
                .extension()
                .and_then(|x| x.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if matches!(ext.as_str(), "ttf" | "otf" | "ttc") && seen.insert(p.clone()) {
                out.push(p.to_string_lossy().to_string());
            }
        }
    }
}

/// Lista fontes TTF/OTF/TTC instaladas no sistema (incluindo fontes de usuário no
/// Windows 10/11 e subpastas no Linux/macOS), com limite de profundidade e quantidade.
pub fn list_system_fonts() -> Vec<String> {
    let mut dirs = Vec::new();
    let win_dir = std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("Fonts");
    dirs.push(win_dir);
    if let Some(local_app) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(
            PathBuf::from(local_app)
                .join("Microsoft")
                .join("Windows")
                .join("Fonts"),
        );
    }
    dirs.push(PathBuf::from("/usr/share/fonts"));
    dirs.push(PathBuf::from("/usr/local/share/fonts"));
    dirs.push(PathBuf::from("/System/Library/Fonts"));
    dirs.push(PathBuf::from("/Library/Fonts"));
    if let Some(home) = std::env::var_os("HOME") {
        let h = PathBuf::from(home);
        dirs.push(h.join(".local/share/fonts"));
        dirs.push(h.join(".fonts"));
        dirs.push(h.join("Library/Fonts"));
    }

    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for dir in dirs {
        scan_font_dir(&dir, 0, &mut seen, &mut out);
    }
    out.sort();
    out
}

fn read_u16_be(b: &[u8], off: usize) -> Option<u16> {
    let s = b.get(off..off.checked_add(2)?)?;
    Some(u16::from_be_bytes([s[0], s[1]]))
}

fn read_u32_be(b: &[u8], off: usize) -> Option<u32> {
    let s = b.get(off..off.checked_add(4)?)?;
    Some(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

/// Extrai o nome legível (Name ID 4 — Full Font Name, ou Family + Subfamily) da
/// tabela SFNT `name` de uma fonte `.ttf`, `.otf` ou `.ttc` sem pânico em entradas hostis.
pub fn parse_sfnt_display_name(bytes: &[u8]) -> Option<String> {
    let sfnt_off = if bytes.get(0..4) == Some(b"ttcf") {
        let count = read_u32_be(bytes, 8)?;
        if count == 0 {
            return None;
        }
        usize::try_from(read_u32_be(bytes, 12)?).ok()?
    } else {
        0usize
    };
    let num_tables = usize::from(read_u16_be(bytes, sfnt_off.checked_add(4)?)?);
    let mut name_off = None;
    let mut name_len = 0usize;
    let dir_base = sfnt_off.checked_add(12)?;
    for i in 0..num_tables.min(128) {
        let rec = dir_base.checked_add(i.checked_mul(16)?)?;
        if bytes.get(rec..rec.checked_add(4)?)? == b"name" {
            name_off = Some(usize::try_from(read_u32_be(bytes, rec.checked_add(8)?)?).ok()?);
            name_len = usize::try_from(read_u32_be(bytes, rec.checked_add(12)?)?).ok()?;
            break;
        }
    }
    let table_off = name_off?;
    let table = bytes.get(table_off..table_off.checked_add(name_len)?)?;
    let count = usize::from(read_u16_be(table, 2)?);
    let storage_off = usize::from(read_u16_be(table, 4)?);
    let storage = table.get(storage_off..)?;

    let mut full_win: Option<String> = None;
    let mut full_mac: Option<String> = None;
    let mut fam_win: Option<String> = None;
    let mut sub_win: Option<String> = None;

    for i in 0..count.min(256) {
        let rec = 6usize.checked_add(i.checked_mul(12)?)?;
        let platform_id = read_u16_be(table, rec)?;
        let encoding_id = read_u16_be(table, rec + 2)?;
        let name_id = read_u16_be(table, rec + 6)?;
        let str_len = usize::from(read_u16_be(table, rec + 8)?);
        let str_off = usize::from(read_u16_be(table, rec + 10)?);
        if !matches!(name_id, 1 | 2 | 4) || str_len == 0 || str_len > 512 {
            continue;
        }
        let Some(raw) = storage.get(str_off..str_off.saturating_add(str_len)) else {
            continue;
        };
        let decoded = if platform_id == 3 && matches!(encoding_id, 1 | 10) || platform_id == 0 {
            if !raw.len().is_multiple_of(2) {
                continue;
            }
            let units: Vec<u16> = raw
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&[hi, lo]| u16::from_be_bytes([hi, lo]))
                .collect();
            String::from_utf16_lossy(&units)
        } else if platform_id == 1 && encoding_id == 0 {
            raw.iter().map(|&b| char::from(b)).collect()
        } else {
            continue;
        };
        let clean: String = decoded
            .chars()
            .filter(|c| !c.is_control())
            .collect::<String>()
            .trim()
            .to_string();
        if clean.is_empty() {
            continue;
        }
        match (platform_id, name_id) {
            (3 | 0, 4) if full_win.is_none() => full_win = Some(clean),
            (1, 4) if full_mac.is_none() => full_mac = Some(clean),
            (3 | 0, 1) if fam_win.is_none() => fam_win = Some(clean),
            (3 | 0, 2) if sub_win.is_none() => sub_win = Some(clean),
            _ => {}
        }
    }

    full_win.or(full_mac).or_else(|| match (fam_win, sub_win) {
        (Some(f), Some(s)) if !s.eq_ignore_ascii_case("Regular") => Some(format!("{f} {s}")),
        (Some(f), _) => Some(f),
        _ => None,
    })
}

/// Retorna o nome amigável de uma fonte pelo seu caminho em disco (com cache em memória),
/// caindo no nome do arquivo caso a tabela `name` não esteja legível.
pub fn font_display_name(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    static NAMES: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    let cache = NAMES.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(hit) = cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(path)
        .cloned()
    {
        return hit;
    }
    let fallback = Path::new(path)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string());
    let resolved = read_bounded_font_bytes(Path::new(path))
        .and_then(|b| parse_sfnt_display_name(&b))
        .unwrap_or(fallback);
    cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(path.to_string(), resolved.clone());
    resolved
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

/// Resolve qual fonte desenha `c`: usa `primary` quando possui glifo real; caso contrário,
/// tenta a fonte de reserva (ex.: `Noto Sans` embutida) antes de cair em `.notdef`.
fn resolve_glyph<'a>(
    primary: &'a FontArc,
    fallback: Option<&'a FontArc>,
    c: char,
) -> (&'a FontArc, GlyphId) {
    let gid = primary.glyph_id(c);
    if gid.0 != 0 {
        return (primary, gid);
    }
    if let Some(fb) = fallback {
        let fgid = fb.glyph_id(c);
        if fgid.0 != 0 {
            return (fb, fgid);
        }
    }
    (primary, gid)
}

/// Aplica `shape_arabic_contextual` mantendo os caracteres originais caso a fonte (nem o
/// fallback) mapeie os codepoints legados de *Arabic Presentation Forms-B* (`U+FE80..U+FEFC`),
/// evitando quadros em branco / tofu em fontes OpenType modernas baseadas em `GSUB`.
fn shape_arabic_for_font(input: &str, primary: &FontArc, fallback: Option<&FontArc>) -> String {
    let shaped = shape_arabic_contextual(input);
    if shaped == input {
        return shaped;
    }
    let all_supported = shaped
        .chars()
        .filter(|&c| matches!(c as u32, 0xFE70..=0xFEFC))
        .all(|c| resolve_glyph(primary, fallback, c).1 .0 != 0);
    if all_supported {
        shaped
    } else {
        input.to_string()
    }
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
    let tracking_px = if tracking_px.is_finite() {
        tracking_px
    } else {
        0.0
    };
    let fallback = embedded_fallback_font();
    let measure_str = |s: &str| -> f32 {
        let mut x = 0.0f32;
        let mut prev: Option<(usize, GlyphId)> = None;
        for (count, c) in s.chars().enumerate() {
            let (f, g) = resolve_glyph(font, fallback.as_ref(), c);
            let sf = f.as_scaled(scale);
            let fptr = f as *const FontArc as usize;
            if let Some((pp, pg)) = prev {
                if pp == fptr {
                    x += sf.kern(pg, g);
                }
            }
            x += sf.h_advance(g);
            if count > 0 {
                x += tracking_px;
            }
            prev = Some((fptr, g));
        }
        x.max(0.0)
    };

    let mut final_lines = Vec::new();

    // Divide primeiramente por quebras de linha explícitas
    for raw_line in text.split('\n') {
        let trimmed = raw_line.trim_end_matches('\r');
        if wrap && max_line_width_px.is_finite() && max_line_width_px > 10.0 {
            // Usa unicode-linebreak (UAX #14) para encontrar pontos de quebra válidos
            let mut current_start = 0usize;
            let mut last_break_idx = 0usize;

            for (break_idx, break_type) in unicode_linebreak::linebreaks(trimmed) {
                let Some(candidate) = trimmed.get(current_start..break_idx) else {
                    continue;
                };
                let shaped_cand =
                    shape_arabic_for_font(candidate.trim_end(), font, fallback.as_ref());
                let w = measure_str(&shaped_cand);
                if w > max_line_width_px && last_break_idx > current_start {
                    if let Some(sub) = trimmed
                        .get(current_start..last_break_idx)
                        .map(str::trim_end)
                    {
                        if !sub.is_empty() {
                            final_lines.push(sub);
                        }
                    }
                    current_start = last_break_idx;
                }
                last_break_idx = break_idx;
                if break_type == unicode_linebreak::BreakOpportunity::Mandatory {
                    if let Some(sub) = trimmed.get(current_start..break_idx).map(str::trim_end) {
                        if !sub.is_empty() {
                            final_lines.push(sub);
                        }
                    }
                    current_start = break_idx;
                }
            }
            if let Some(rem) = trimmed.get(current_start..).map(str::trim_end) {
                if !rem.is_empty() || final_lines.is_empty() {
                    final_lines.push(rem);
                }
            }
        } else {
            final_lines.push(trimmed);
        }
    }

    // Aplica shaping contextual árabe (com fallback seguro) + UAX #9 Bidirectional Algorithm
    let default_level = match direction {
        TextDirection::Auto => None,
        TextDirection::Ltr => Some(unicode_bidi::Level::ltr()),
        TextDirection::Rtl => Some(unicode_bidi::Level::rtl()),
    };
    let mut out = Vec::with_capacity(final_lines.len());
    for line in final_lines {
        let shaped = shape_arabic_for_font(line, font, fallback.as_ref());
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
    let mut mask = vec![0f32; wu.saturating_mul(hu)];
    let size_pct = if ts.size.is_finite() {
        ts.size.clamp(0.5, 100.0)
    } else {
        8.0
    };
    let px = (size_pct / 100.0 * h as f32).max(4.0);
    let scale = PxScale::from(px);
    let sf = font.as_scaled(scale);
    let tracking = if ts.tracking.is_finite() {
        ts.tracking.clamp(-0.5, 4.0)
    } else {
        0.0
    };
    let tracking_px = tracking * px;
    let wrap_pct = if ts.wrap_width.is_finite() {
        ts.wrap_width.clamp(5.0, 100.0)
    } else {
        80.0
    };
    let max_wrap_w = (wrap_pct / 100.0 * w as f32).max(50.0);
    let line_spacing = if ts.line_spacing.is_finite() {
        ts.line_spacing.clamp(0.5, 5.0)
    } else {
        1.2
    };
    let line_h = ((sf.ascent() - sf.descent() + sf.line_gap()).max(px * 0.5)) * line_spacing;
    let fallback = embedded_fallback_font();

    let laid_lines = layout_text_lines_directed(
        text,
        font,
        scale,
        tracking_px,
        ts.wrap,
        max_wrap_w,
        ts.direction,
    );
    let block_w = laid_lines.iter().map(|(_, lw)| *lw).fold(0.0, f32::max);
    let block_h = line_h * laid_lines.len() as f32;
    let tx = if ts.x.is_finite() { ts.x } else { 0.5 };
    let ty = if ts.y.is_finite() { ts.y } else { 0.5 };
    let ox = if offset.0.is_finite() { offset.0 } else { 0.0 };
    let oy = if offset.1.is_finite() { offset.1 } else { 0.0 };
    let cx = tx * w as f32 + ox;
    let cy = ty * h as f32 + oy;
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
        let mut prev: Option<(usize, GlyphId)> = None;
        for (count, c) in line.chars().enumerate() {
            let (f, gid) = resolve_glyph(font, fallback.as_ref(), c);
            let f_scaled = f.as_scaled(scale);
            let fptr = f as *const FontArc as usize;
            if let Some((pp, pg)) = prev {
                if pp == fptr {
                    x += f_scaled.kern(pg, gid);
                }
            }
            if count > 0 {
                x += tracking_px;
            }
            let glyph = gid.with_scale_and_position(scale, point(x, baseline));
            x += f_scaled.h_advance(gid);
            prev = Some((fptr, gid));
            if let Some(og) = f.outline_glyph(glyph) {
                let b = og.px_bounds();
                og.draw(|gx, gy, cov| {
                    let px_x = b.min.x as i32 + gx as i32;
                    let px_y = b.min.y as i32 + gy as i32;
                    if px_x >= 0 && px_y >= 0 && (px_x as usize) < wu && (px_y as usize) < hu {
                        if let Some(m) = mask.get_mut(px_y as usize * wu + px_x as usize) {
                            *m = (*m + cov).min(1.0);
                        }
                    }
                });
            }
        }
    }
    Laid { mask, w: wu, h: hu }
}

/// Dilatação (max) separável com raio r.
fn dilate(m: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    let Some(total) = w.checked_mul(h) else {
        return Vec::new();
    };
    if w == 0 || h == 0 || m.len() < total {
        return Vec::new();
    }
    if r == 0 {
        return m[..total].to_vec();
    }
    let mut tmp = vec![0f32; total];
    for y in 0..h {
        let row_off = y * w;
        for x in 0..w {
            let a = x.saturating_sub(r);
            let b = x.saturating_add(r).min(w - 1);
            let mut v = 0f32;
            for xx in a..=b {
                if let Some(&val) = m.get(row_off + xx) {
                    v = v.max(val);
                }
            }
            if let Some(dst) = tmp.get_mut(row_off + x) {
                *dst = v;
            }
        }
    }
    let mut out = vec![0f32; total];
    for y in 0..h {
        let a = y.saturating_sub(r);
        let b = y.saturating_add(r).min(h - 1);
        for x in 0..w {
            let mut v = 0f32;
            for yy in a..=b {
                if let Some(&val) = tmp.get(yy * w + x) {
                    v = v.max(val);
                }
            }
            if let Some(dst) = out.get_mut(y * w + x) {
                *dst = v;
            }
        }
    }
    out
}

pub fn box_blur_mask(m: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    let Some(total) = w.checked_mul(h) else {
        return Vec::new();
    };
    if w == 0 || h == 0 || m.len() < total {
        return Vec::new();
    }
    if r == 0 {
        return m[..total].to_vec();
    }
    let r = r.min(w.max(h));
    let norm = 1.0 / (2 * r + 1) as f32;
    let mut tmp = vec![0f32; total];
    for y in 0..h {
        let Some(row) = m.get(y * w..(y + 1) * w) else {
            continue;
        };
        let first = row.first().copied().unwrap_or(0.0);
        let mut acc = 0f32;
        acc += row.iter().take(r.min(w - 1) + 1).sum::<f32>();
        acc += first * r as f32;
        for x in 0..w {
            if let Some(dst) = tmp.get_mut(y * w + x) {
                *dst = acc * norm;
            }
            let add = row
                .get(x.saturating_add(r).saturating_add(1).min(w - 1))
                .copied()
                .unwrap_or(0.0);
            let sub = row.get(x.saturating_sub(r)).copied().unwrap_or(0.0);
            acc += add - sub;
        }
    }
    let mut out = vec![0f32; total];
    for x in 0..w {
        let mut acc = 0f32;
        for i in 0..=r.min(h - 1) {
            acc += tmp.get(i * w + x).copied().unwrap_or(0.0);
        }
        acc += tmp.get(x).copied().unwrap_or(0.0) * r as f32;
        for y in 0..h {
            if let Some(dst) = out.get_mut(y * w + x) {
                *dst = acc * norm;
            }
            let add = tmp
                .get(y.saturating_add(r).saturating_add(1).min(h - 1) * w + x)
                .copied()
                .unwrap_or(0.0);
            let sub = tmp.get(y.saturating_sub(r) * w + x).copied().unwrap_or(0.0);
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
    let t = if t.is_finite() { t } else { 0.0 };
    let dur = if ts.anim_duration.is_finite() {
        f64::from(ts.anim_duration.max(0.1))
    } else {
        1.0
    };
    let prog = (t / dur).clamp(0.0, 1.0) as f32;
    let mut text = ts.text.clone();
    let mut offset = (0.0f32, 0.0f32);
    let mut alpha = 1.0f32;
    let safe_size = if ts.size.is_finite() {
        ts.size.clamp(0.5, 100.0)
    } else {
        8.0
    };
    let safe_ls = if ts.line_spacing.is_finite() {
        ts.line_spacing.clamp(0.5, 5.0)
    } else {
        1.2
    };
    let safe_x = if ts.x.is_finite() { ts.x } else { 0.5 };
    let safe_y = if ts.y.is_finite() { ts.y } else { 0.5 };
    match ts.anim {
        TextAnim::None => {}
        TextAnim::ScrollUp => {
            let lines = ts.text.split('\n').count() as f32;
            let block = lines * safe_size / 100.0 * h as f32 * safe_ls * 1.2;
            let travel = h as f32 + block;
            // começa abaixo do quadro e termina acima
            let start = h as f32 * (1.0 - safe_y) + block / 2.0;
            offset.1 = start - travel * prog;
        }
        TextAnim::CrawlLeft => {
            let approx_w = ts.text.chars().count() as f32 * safe_size / 100.0 * h as f32 * 0.55;
            let start = w as f32 * (1.0 - safe_x) + approx_w / 2.0;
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
    }
    let laid = layout_mask(ts, &text, &font, w, h, offset);
    let (wu, hu) = (laid.w, laid.h);
    let outline_pct = if ts.outline.is_finite() {
        ts.outline.clamp(0.0, 10.0)
    } else {
        0.0
    };
    let outline_px = ((outline_pct / 100.0 * h as f32).round() as usize).min(64);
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
    let fallback = embedded_fallback_font();
    let t = if t.is_finite() { t } else { 0.0 };
    let dur = if cr.scroll_duration.is_finite() {
        f64::from(cr.scroll_duration.max(0.5))
    } else {
        10.0
    };
    let prog = (t / dur).clamp(0.0, 1.0) as f32;
    let font_size = if cr.font_size.is_finite() {
        cr.font_size.clamp(1.5, 30.0)
    } else {
        5.5
    };
    let line_sp = if cr.line_spacing.is_finite() {
        cr.line_spacing.clamp(0.8, 4.0)
    } else {
        1.4
    };
    let base_px = (font_size / 100.0 * h as f32).max(10.0);
    let line_h = base_px * line_sp;

    let draw_str =
        |img: &mut RgbaImage, text: &str, scale_px: f32, x0: f32, baseline: f32, col: [f32; 4]| {
            if baseline + scale_px < -8.0 || baseline - scale_px > h as f32 + 8.0 {
                return;
            }
            let scale = PxScale::from(scale_px);
            let mut x = x0;
            let mut prev: Option<(usize, GlyphId)> = None;
            for ch in text.chars() {
                let (f, gid) = resolve_glyph(&font, fallback.as_ref(), ch);
                let sf = f.as_scaled(scale);
                let fptr = f as *const FontArc as usize;
                if let Some((pp, pg)) = prev {
                    if pp == fptr {
                        x += sf.kern(pg, gid);
                    }
                }
                let glyph = gid.with_scale_and_position(scale, point(x, baseline));
                x += sf.h_advance(gid);
                prev = Some((fptr, gid));
                if let Some(og) = f.outline_glyph(glyph) {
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
        let mut x = 0.0_f32;
        let mut prev: Option<(usize, GlyphId)> = None;
        for ch in text.chars() {
            let (f, gid) = resolve_glyph(&font, fallback.as_ref(), ch);
            let sf = f.as_scaled(scale);
            let fptr = f as *const FontArc as usize;
            if let Some((pp, pg)) = prev {
                if pp == fptr {
                    x += sf.kern(pg, gid);
                }
            }
            x += sf.h_advance(gid);
            prev = Some((fptr, gid));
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
    fn box_blur_mask_e_text_spec_hostis_nunca_entram_em_panico() {
        // Regressão: w == 0 ou h == 0 causava underflow `w - 1` / `h - 1` antes da correção.
        assert!(box_blur_mask(&[], 0, 0, 2).is_empty());
        assert!(box_blur_mask(&[], 0, 10, 2).is_empty());
        assert!(box_blur_mask(&[], 10, 0, 2).is_empty());
        assert!(box_blur_mask(&[1.0], 4, 4, 2).is_empty());
        assert!(dilate(&[], 0, 0, 2).is_empty());

        // TextSpec hostil (NaN, outline gigante, caminho inexistente) não entra em pânico
        // e cai na fonte embutida renderizando pixels de texto válidos.
        let fonts = Fonts::default();
        let hostile = TextSpec {
            text: "Neoveg".into(),
            font_path: "/caminho/inexistente/fonte_falsa.ttf".into(),
            size: f32::NAN,
            outline: 9999.0,
            tracking: f32::INFINITY,
            line_spacing: f32::NEG_INFINITY,
            wrap: true,
            wrap_width: f32::NAN,
            x: f32::NAN,
            y: f32::NAN,
            anim_duration: f32::NAN,
            ..TextSpec::default()
        };
        let img = render(&GenSpec::Text(hostile), f64::NAN, 160, 90, &fonts);
        assert_eq!(img.dimensions(), (160, 90));
    }

    #[test]
    fn fonte_embutida_e_nome_sfnt_funcionam_e_rejeitam_bytes_hostis() {
        let emb = embedded_fallback_font().expect("Noto Sans embutida deve abrir");
        assert_ne!(emb.glyph_id('A').0, 0);
        let name = parse_sfnt_display_name(EMBEDDED_NOTO_SANS_REGULAR)
            .expect("tabela name da Noto Sans embutida");
        assert!(
            name.contains("Noto"),
            "nome SFNT inesperado para Noto Sans: {name:?}"
        );
        // Entradas corrompidas na leitura de tabela name / ttc não entram em pânico.
        assert_eq!(parse_sfnt_display_name(&[]), None);
        assert_eq!(
            parse_sfnt_display_name(b"ttcf\0\x01\0\0\xff\xff\xff\xff"),
            None
        );
        assert_eq!(parse_sfnt_display_name(&vec![0xFF; 512]), None);
        assert_eq!(ttc_face_count(&[]), 1);
        assert_eq!(
            ttc_face_count(b"ttcf\0\x01\0\0\x00\x00\x00\x99"),
            MAX_TTC_FACES
        );
    }

    #[test]
    fn fallback_de_glifo_e_shaping_arabe_seguro_em_fonte_latina() {
        // A fonte Noto Sans Regular não tem formas de apresentação árabes nem caracteres
        // árabes: `shape_arabic_for_font` não deve destruir caracteres quando a fonte não
        // suporta Presentation Forms-B.
        let noto = embedded_fallback_font().expect("Noto Sans embutida");
        let preserved = shape_arabic_for_font("سلام", &noto, Some(&noto));
        assert_eq!(preserved, "سلام");
    }
}
