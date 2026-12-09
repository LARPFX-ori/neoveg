//! Script de build do binário `neoveg` / `neoveg-setup` (Windows).
//!
//! Gera em Rust puro (sem dependências externas, sem `unsafe` e sem ferramentas
//! externas como `rc.exe`) um arquivo de recursos Win32 `.res` contendo dois
//! grupos de ícones multi-resolução (16, 32, 48, 64 e 256 px):
//! - Índice `0` (`RT_GROUP_ICON` #1): ícone do executável `neoveg.exe` e do
//!   instalador `neoveg-setup.exe` (emblema oficial do Neoveg).
//! - Índice `1` (`RT_GROUP_ICON` #2): ícone de documento dos projetos `.neoveg`
//!   (`Neoveg.Projeto\DefaultIcon = neoveg.exe,1`).

#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

use std::env;
use std::fs;
use std::path::PathBuf;

const LOGO_BORDER: [f32; 3] = [44.0, 94.0, 150.0];
const LOGO_FILL: [f32; 3] = [13.0, 20.0, 32.0];
const LOGO_WHITE: [f32; 3] = [246.0, 247.0, 249.0];
const LOGO_CYAN: [f32; 3] = [0.0, 182.0, 255.0];
const LOGO_ORANGE: [f32; 3] = [255.0, 116.0, 38.0];

const LOGO_BORDER_W: f32 = 0.055;
const LOGO_LEFT_X: f32 = 0.28;
const LOGO_RIGHT_X: f32 = 0.72;
const LOGO_TOP_Y: f32 = 0.29;
const LOGO_BOTTOM_Y: f32 = 0.75;
const LOGO_STROKE_R: f32 = 0.074;

const SIZES: [u32; 5] = [16, 32, 48, 64, 256];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_env != "msvc" {
        return;
    }
    let Ok(out_dir) = env::var("OUT_DIR") else {
        return;
    };
    let res_bytes = build_win32_icon_res();
    let res_path = PathBuf::from(out_dir).join("neoveg_icons.res");
    if fs::write(&res_path, &res_bytes).is_ok() {
        let p = res_path.display();
        println!("cargo:rustc-link-arg-bin=neoveg={p}");
        println!("cargo:rustc-link-arg-bin=neoveg-setup={p}");
    }
}

fn dist_to_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let dx = bx - ax;
    let dy = by - ay;
    let len_sq = dx * dx + dy * dy;
    if len_sq <= 1e-6 {
        return ((px - ax).powi(2) + (py - ay).powi(2)).sqrt();
    }
    let t = (((px - ax) * dx + (py - ay) * dy) / len_sq).clamp(0.0, 1.0);
    let cx = ax + t * dx;
    let cy = ay + t * dy;
    ((px - cx).powi(2) + (py - cy).powi(2)).sqrt()
}

fn sd_rounded_box(px: f32, py: f32, cx: f32, cy: f32, hx: f32, hy: f32, radius: f32) -> f32 {
    let qx = (px - cx).abs() - (hx - radius);
    let qy = (py - cy).abs() - (hy - radius);
    let out = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let inside = qx.max(qy).min(0.0);
    out + inside - radius
}

fn mix3(dst: [f32; 3], src: [f32; 3], cov: f32) -> [f32; 3] {
    [
        dst[0] + (src[0] - dst[0]) * cov,
        dst[1] + (src[1] - dst[1]) * cov,
        dst[2] + (src[2] - dst[2]) * cov,
    ]
}

fn f32_u8(v: f32) -> u8 {
    if v.is_finite() {
        v.round().clamp(0.0, 255.0) as u8
    } else {
        0
    }
}

/// Desenha o emblema oficial do Neoveg (`neoveg.exe,0`) em `side x side` RGBA.
fn render_app_icon(side: u32) -> Vec<u8> {
    let s = side as f32 / 32.0;
    let (half, corner) = (14.2_f32, 5.2_f32);
    let u = |frac: f32| 15.5 - half + frac * half * 2.0;
    let bw = LOGO_BORDER_W * half * 2.0;
    let rad = LOGO_STROKE_R * half * 2.0;
    let (xl, xr, yt, yb) = (
        u(LOGO_LEFT_X),
        u(LOGO_RIGHT_X),
        u(LOGO_TOP_Y),
        u(LOGO_BOTTOM_Y),
    );
    let diag_len2 = ((xr - xl).powi(2) + (yb - yt).powi(2)).max(1e-6);
    let mut rgba = Vec::with_capacity((side as usize) * (side as usize) * 4);
    for y in 0..side {
        let py = (y as f32 + 0.5) / s - 0.5;
        for x in 0..side {
            let px = (x as f32 + 0.5) / s - 0.5;
            let sd_box = sd_rounded_box(px, py, 15.5, 15.5, half, half, corner);
            let outer_cov = (0.75 - sd_box * s).clamp(0.0, 1.0);
            if outer_cov <= 0.0 {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
                continue;
            }
            let fill_cov = (0.5 - (sd_box + bw) * s).clamp(0.0, 1.0);
            let mut c = mix3(LOGO_BORDER, LOGO_FILL, fill_cov);
            let d_left = dist_to_segment(px, py, xl, yt, xl, yb) - rad;
            let d_right = dist_to_segment(px, py, xr, yt, xr, yb) - rad;
            let bar_cov = (0.75 - d_left.min(d_right) * s).clamp(0.0, 1.0);
            c = mix3(c, LOGO_WHITE, bar_cov);

            let d_diag = dist_to_segment(px, py, xl, yt, xr, yb) - rad;
            let shadow = (1.0 - d_diag / (rad * 0.9)).clamp(0.0, 1.0) * 0.35;
            c = mix3(c, [0.0, 0.0, 0.0], shadow * bar_cov);
            let t = (((px - xl) * (xr - xl) + (py - yt) * (yb - yt)) / diag_len2).clamp(0.0, 1.0);
            let diag_cov = (0.75 - d_diag * s).clamp(0.0, 1.0);
            c = mix3(c, mix3(LOGO_CYAN, LOGO_ORANGE, t), diag_cov);

            rgba.push(f32_u8(c[0]));
            rgba.push(f32_u8(c[1]));
            rgba.push(f32_u8(c[2]));
            rgba.push(f32_u8(outer_cov * 255.0));
        }
    }
    rgba
}

/// Desenha o ícone de documento de projeto `.neoveg` (`neoveg.exe,1`) em `side x side` RGBA:
/// folha escura/ardósia com canto dobrado, emblema Neoveg central e barra de timeline ciano→laranja.
fn render_project_icon(side: u32) -> Vec<u8> {
    let s = side as f32 / 32.0;
    let page_fill = [22.0_f32, 30.0, 44.0];
    let page_border = [68.0_f32, 122.0, 184.0];
    let fold_fill = [42.0_f32, 62.0, 92.0];
    let strip_bg = [11.0_f32, 16.0, 26.0];

    // Emblema "N" centralizado dentro da folha
    let (bx, by, bhalf, bcorner) = (15.5_f32, 14.5_f32, 7.6_f32, 2.5_f32);
    let bu = |frac: f32, base: f32| base - bhalf + frac * bhalf * 2.0;
    let (xl, xr, yt, yb) = (
        bu(LOGO_LEFT_X, bx),
        bu(LOGO_RIGHT_X, bx),
        bu(LOGO_TOP_Y, by),
        bu(LOGO_BOTTOM_Y, by),
    );
    let bbw = LOGO_BORDER_W * bhalf * 2.0;
    let brad = LOGO_STROKE_R * bhalf * 2.0;
    let diag_len2 = ((xr - xl).powi(2) + (yb - yt).powi(2)).max(1e-6);

    let mut rgba = Vec::with_capacity((side as usize) * (side as usize) * 4);
    for y in 0..side {
        let py = (y as f32 + 0.5) / s - 0.5;
        for x in 0..side {
            let px = (x as f32 + 0.5) / s - 0.5;
            // Folha retangular arredondada com recorte diagonal no canto superior direito (dog-ear)
            let sd_page = sd_rounded_box(px, py, 15.5, 15.5, 11.4, 14.0, 2.2);
            // Plano de corte do canto dobrado: x - y > 18.6 (x=20..27, y=1.5..8.5)
            let fold_cut = ((px - 20.2) - (py - 1.5)) * std::f32::consts::FRAC_1_SQRT_2;
            let sd_doc = sd_page.max(fold_cut);
            let outer_cov = (0.75 - sd_doc * s).clamp(0.0, 1.0);
            if outer_cov <= 0.0 {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
                continue;
            }
            let inner_cov = (0.5 - (sd_doc + 1.15) * s).clamp(0.0, 1.0);
            let mut c = mix3(page_border, page_fill, inner_cov);

            // Aba do canto dobrado
            let in_fold = px >= 20.2 && py <= 8.2 && fold_cut <= 0.0;
            if in_fold {
                c = fold_fill;
            }

            // Faixa de timeline inferior (ciano → laranja) com marcas de corte
            if (23.6..=27.2).contains(&py) && (5.6..=25.4).contains(&px) {
                let tf = ((px - 5.6) / 19.8).clamp(0.0, 1.0);
                let is_notch = (px - 12.2).abs() < 0.55 || (px - 19.4).abs() < 0.55;
                c = if is_notch {
                    strip_bg
                } else {
                    mix3(LOGO_CYAN, LOGO_ORANGE, tf)
                };
            }

            // Emblema Neoveg central
            let sd_badge = sd_rounded_box(px, py, bx, by, bhalf, bhalf, bcorner);
            let badge_cov = (0.75 - sd_badge * s).clamp(0.0, 1.0);
            if badge_cov > 0.0 {
                let bf_cov = (0.5 - (sd_badge + bbw) * s).clamp(0.0, 1.0);
                let mut bc = mix3(LOGO_BORDER, LOGO_FILL, bf_cov);
                let d_left = dist_to_segment(px, py, xl, yt, xl, yb) - brad;
                let d_right = dist_to_segment(px, py, xr, yt, xr, yb) - brad;
                let bar_cov = (0.75 - d_left.min(d_right) * s).clamp(0.0, 1.0);
                bc = mix3(bc, LOGO_WHITE, bar_cov);
                let d_diag = dist_to_segment(px, py, xl, yt, xr, yb) - brad;
                let t =
                    (((px - xl) * (xr - xl) + (py - yt) * (yb - yt)) / diag_len2).clamp(0.0, 1.0);
                let diag_cov = (0.75 - d_diag * s).clamp(0.0, 1.0);
                bc = mix3(bc, mix3(LOGO_CYAN, LOGO_ORANGE, t), diag_cov);
                c = mix3(c, bc, badge_cov);
            }

            rgba.push(f32_u8(c[0]));
            rgba.push(f32_u8(c[1]));
            rgba.push(f32_u8(c[2]));
            rgba.push(f32_u8(outer_cov * 255.0));
        }
    }
    rgba
}

/// Converte um bitmap RGBA (`side x side`) para o bloco DIB de 32 bits usado em `RT_ICON`.
fn rgba_to_icon_dib(side: u32, rgba: &[u8]) -> Vec<u8> {
    let w = side as usize;
    let xor_bytes = w * w * 4;
    let and_row_bytes = w.div_ceil(32) * 4;
    let and_bytes = and_row_bytes * w;
    let mut dib = Vec::with_capacity(40 + xor_bytes + and_bytes);

    // BITMAPINFOHEADER (40 bytes)
    dib.extend_from_slice(&40u32.to_le_bytes()); // biSize
    dib.extend_from_slice(&(side as i32).to_le_bytes()); // biWidth
    dib.extend_from_slice(&((side * 2) as i32).to_le_bytes()); // biHeight (XOR + AND)
    dib.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    dib.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    dib.extend_from_slice(&0u32.to_le_bytes()); // biCompression = BI_RGB
    dib.extend_from_slice(&(xor_bytes as u32).to_le_bytes()); // biSizeImage
    dib.extend_from_slice(&0i32.to_le_bytes()); // biXPelsPerMeter
    dib.extend_from_slice(&0i32.to_le_bytes()); // biYPelsPerMeter
    dib.extend_from_slice(&0u32.to_le_bytes()); // biClrUsed
    dib.extend_from_slice(&0u32.to_le_bytes()); // biClrImportant

    // XOR bitmap: bottom-up BGRA
    for y in (0..w).rev() {
        for x in 0..w {
            let idx = (y * w + x) * 4;
            let r = rgba.get(idx).copied().unwrap_or(0);
            let g = rgba.get(idx + 1).copied().unwrap_or(0);
            let b = rgba.get(idx + 2).copied().unwrap_or(0);
            let a = rgba.get(idx + 3).copied().unwrap_or(0);
            dib.extend_from_slice(&[b, g, r, a]);
        }
    }

    // AND mask: bottom-up, 1 bit/pixel (1 = transparente)
    for y in (0..w).rev() {
        let mut row = vec![0u8; and_row_bytes];
        for x in 0..w {
            let a = rgba.get((y * w + x) * 4 + 3).copied().unwrap_or(0);
            if a == 0 {
                if let Some(byte) = row.get_mut(x / 8) {
                    *byte |= 0x80 >> (x % 8);
                }
            }
        }
        dib.extend_from_slice(&row);
    }
    dib
}

fn push_res_entry(out: &mut Vec<u8>, res_type: u16, res_id: u16, data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_le_bytes()); // DataSize
    out.extend_from_slice(&32u32.to_le_bytes()); // HeaderSize
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&res_type.to_le_bytes());
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&res_id.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // DataVersion
    out.extend_from_slice(&0x1030u16.to_le_bytes()); // MemoryFlags
    out.extend_from_slice(&0x0409u16.to_le_bytes()); // LanguageId
    out.extend_from_slice(&0u32.to_le_bytes()); // Version
    out.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
    out.extend_from_slice(data);
    while (out.len() & 3) != 0 {
        out.push(0);
    }
}

fn build_group_icon(entries: &[(u32, u32, u16)]) -> Vec<u8> {
    let mut g = Vec::with_capacity(6 + entries.len() * 14);
    g.extend_from_slice(&0u16.to_le_bytes()); // idReserved
    g.extend_from_slice(&1u16.to_le_bytes()); // idType = ICON
    g.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    for &(side, bytes_in_res, icon_id) in entries {
        let dim = if side >= 256 { 0u8 } else { side as u8 };
        g.push(dim); // bWidth
        g.push(dim); // bHeight
        g.push(0); // bColorCount
        g.push(0); // bReserved
        g.extend_from_slice(&1u16.to_le_bytes()); // wPlanes
        g.extend_from_slice(&32u16.to_le_bytes()); // wBitCount
        g.extend_from_slice(&bytes_in_res.to_le_bytes()); // dwBytesInRes
        g.extend_from_slice(&icon_id.to_le_bytes()); // nID
    }
    g
}

fn build_win32_icon_res() -> Vec<u8> {
    const RT_ICON: u16 = 3;
    const RT_GROUP_ICON: u16 = 14;

    let mut out = Vec::with_capacity(700 * 1024);
    // Cabeçalho nulo obrigatório de 32 bytes do formato .res
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&32u32.to_le_bytes());
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    let mut next_id: u16 = 1;
    let mut app_entries = Vec::with_capacity(SIZES.len());
    for side in SIZES {
        let rgba = render_app_icon(side);
        let dib = rgba_to_icon_dib(side, &rgba);
        let id = next_id;
        next_id += 1;
        push_res_entry(&mut out, RT_ICON, id, &dib);
        app_entries.push((side, dib.len() as u32, id));
    }

    let mut proj_entries = Vec::with_capacity(SIZES.len());
    for side in SIZES {
        let rgba = render_project_icon(side);
        let dib = rgba_to_icon_dib(side, &rgba);
        let id = next_id;
        next_id += 1;
        push_res_entry(&mut out, RT_ICON, id, &dib);
        proj_entries.push((side, dib.len() as u32, id));
    }

    let app_group = build_group_icon(&app_entries);
    push_res_entry(&mut out, RT_GROUP_ICON, 1, &app_group);
    let proj_group = build_group_icon(&proj_entries);
    push_res_entry(&mut out, RT_GROUP_ICON, 2, &proj_group);
    out
}
