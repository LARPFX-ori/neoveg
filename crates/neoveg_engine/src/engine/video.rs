//! Composição de vídeo: eventos -> trilhas -> saída.
//!
//! A ordem segue o VEGAS: a trilha de cima na lista é composta por cima das
//! de baixo. Cada evento passa por Pan/Crop e Event FX; cada trilha por Track
//! FX, Fade-to-color, Track Motion e nível de composição/modo de mistura.

use super::{transition, vfx, Frame};
use crate::media::MediaCache;
use crate::model::*;
use image::RgbaImage;
use rayon::prelude::*;

/// Desenha uma imagem de origem no quadro de saída aplicando ajuste à tela
/// (letterbox) e o enquadramento do Pan/Crop.
pub fn draw_source(
    src: &RgbaImage,
    w: usize,
    h: usize,
    key: &PanCropKey,
    maintain_aspect: bool,
) -> Frame {
    draw_source_ex(src, w, h, key, maintain_aspect, true)
}

/// Variante completa de [`draw_source`] suportando *Esticar para preencher o
/// quadro* (`stretch_to_fill = false` mantém o tamanho nativo da imagem de
/// origem centralizada no quadro de saída sem esticar).
pub fn draw_source_ex(
    src: &RgbaImage,
    w: usize,
    h: usize,
    key: &PanCropKey,
    maintain_aspect: bool,
    stretch_to_fill: bool,
) -> Frame {
    if let Some(gpu_out) =
        super::gpu::try_draw_source_ex(src, w, h, key, maintain_aspect, stretch_to_fill)
    {
        return gpu_out;
    }
    let (sw, sh) = (src.width() as f32, src.height() as f32);
    let (wf, hf) = (w as f32, h as f32);
    let ratio = key.ratio_safe();
    let identity = key.size == 1.0
        && key.rot == 0.0
        && key.cx == 0.5
        && key.cy == 0.5
        && ratio == 1.0
        && !key.flip_h
        && !key.flip_v;
    let mut out = Frame::new(w, h);
    let raw = src.as_raw();
    let srcw = src.width() as usize;
    let to_f = |i: usize| -> [f32; 4] {
        let a = raw[i + 3] as f32 / 255.0;
        [
            raw[i] as f32 / 255.0 * a,
            raw[i + 1] as f32 / 255.0 * a,
            raw[i + 2] as f32 / 255.0 * a,
            a,
        ]
    };
    // caminho rápido: mesma resolução e sem pan/crop
    if identity && src.width() as usize == w && src.height() as usize == h {
        out.px
            .par_iter_mut()
            .enumerate()
            .for_each(|(i, p)| *p = to_f(i * 4));
        return out;
    }
    let (fw, fh) = if !stretch_to_fill {
        (sw.max(1.0), sh.max(1.0))
    } else if maintain_aspect {
        let s = (wf / sw).min(hf / sh);
        (sw * s, sh * s)
    } else {
        (wf, hf)
    };
    let fx0 = (wf - fw) / 2.0;
    let fy0 = (hf - fh) / 2.0;
    let (sx_scale, sy_scale) = (sw / fw, sh / fh);
    let (sn, cs) = key.rot.to_radians().sin_cos();
    let size = key.size.max(0.001);
    let size_x = if key.flip_h { -size } else { size };
    let size_y = size * ratio * if key.flip_v { -1.0 } else { 1.0 };
    let (ccx, ccy) = (key.cx * wf, key.cy * hf);
    // ao reduzir muito a imagem, usa uma amostragem com área (pré-redução)
    let downscale = (sx_scale * size).max(sy_scale * size * ratio);
    let sample_src = |x: f32, y: f32| -> [f32; 4] {
        // bilinear em u8
        let fx = x - 0.5;
        let fy = y - 0.5;
        let x0 = fx.floor();
        let y0 = fy.floor();
        let ax = fx - x0;
        let ay = fy - y0;
        let (x0, y0) = (x0 as isize, y0 as isize);
        let get = |xx: isize, yy: isize| -> [f32; 4] {
            if xx < 0 || yy < 0 || xx >= srcw as isize || yy >= src.height() as isize {
                [0.0; 4]
            } else {
                to_f((yy as usize * srcw + xx as usize) * 4)
            }
        };
        let (p00, p10, p01, p11) = (
            get(x0, y0),
            get(x0 + 1, y0),
            get(x0, y0 + 1),
            get(x0 + 1, y0 + 1),
        );
        let mut o = [0.0; 4];
        for k in 0..4 {
            let a = p00[k] + (p10[k] - p00[k]) * ax;
            let b = p01[k] + (p11[k] - p01[k]) * ax;
            o[k] = a + (b - a) * ay;
        }
        o
    };
    let taps: i32 = if downscale > 2.5 { 2 } else { 1 };
    out.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, p) in row.iter_mut().enumerate() {
            let mut acc = [0f32; 4];
            for ty in 0..taps {
                for tx in 0..taps {
                    let ox = (tx as f32 + 0.5) / taps as f32;
                    let oy = (ty as f32 + 0.5) / taps as f32;
                    // ponto no espaço "enquadrado"
                    let dx = (x as f32 + ox - wf / 2.0) * size_x;
                    let dy = (y as f32 + oy - hf / 2.0) * size_y;
                    let qx = dx * cs - dy * sn + ccx;
                    let qy = dx * sn + dy * cs + ccy;
                    let sx = (qx - fx0) * sx_scale;
                    let sy = (qy - fy0) * sy_scale;
                    if sx < -0.5 || sy < -0.5 || sx > sw + 0.5 || sy > sh + 0.5 {
                        continue;
                    }
                    let s = sample_src(sx, sy);
                    for k in 0..4 {
                        acc[k] += s[k];
                    }
                }
            }
            let n = (taps * taps) as f32;
            *p = [acc[0] / n, acc[1] / n, acc[2] / n, acc[3] / n];
        }
    });
    out
}

/// No modo 2D os campos de Z/X/Y de 3D não contam; rotação soma `rot + orient_z`.
fn motion_2d_is_identity(m: &MotionKey) -> bool {
    m.x == 0.0 && m.y == 0.0 && m.scale_x == 1.0 && m.scale_y == 1.0 && (m.rot + m.orient_z) == 0.0
}

/// Aplica Track Motion 2D (posição, escala, pivô e rotação + orientação Z) a uma camada.
fn apply_motion(f: &Frame, m: &MotionKey) -> Frame {
    let (w, h) = (f.w, f.h);
    if w == 0 || h == 0 {
        return f.clone();
    }
    let (wf, hf) = (w as f32, h as f32);
    let angle = if (m.rot + m.orient_z).is_finite() {
        m.rot + m.orient_z
    } else {
        0.0
    };
    let (sn, cs) = (-angle.to_radians()).sin_cos();
    let sx = if m.scale_x.is_finite() {
        m.scale_x.max(0.001)
    } else {
        1.0
    };
    let sy = if m.scale_y.is_finite() {
        m.scale_y.max(0.001)
    } else {
        1.0
    };
    let px = if m.pivot_x.is_finite() {
        m.pivot_x * wf
    } else {
        0.0
    };
    let py = if m.pivot_y.is_finite() {
        m.pivot_y * hf
    } else {
        0.0
    };
    let tx = if m.x.is_finite() { m.x * wf } else { 0.0 };
    let ty = if m.y.is_finite() { m.y * hf } else { 0.0 };
    let ox = wf / 2.0 + tx + px;
    let oy = hf / 2.0 + ty + py;
    let h_inv = [
        [cs / sx, -sn / sx, (-ox * cs + oy * sn + px) / sx],
        [sn / sy, cs / sy, (-ox * sn - oy * cs + py) / sy],
        [0.0, 0.0, 1.0],
    ];
    if let Some(gpu_out) =
        super::gpu::try_homography(f, w, h, h_inv, [1.0, 1.0], [wf / 2.0, hf / 2.0], 0)
    {
        return gpu_out;
    }
    let mut out = Frame::new(w, h);
    out.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, p) in row.iter_mut().enumerate() {
            // Inversa de T(pos + pivot) * R(angle) * T(-pivot) * S(sx, sy)
            let dx = x as f32 + 0.5 - wf / 2.0 - tx - px;
            let dy = y as f32 + 0.5 - hf / 2.0 - ty - py;
            let rx = dx * cs - dy * sn + px;
            let ry = dx * sn + dy * cs + py;
            let lx = rx / sx + wf / 2.0;
            let ly = ry / sy + hf / 2.0;
            *p = f.sample(lx, ly);
        }
    });
    out
}

/// Aplica *Sombra 2D* ou *Brilho 2D* do Movimento da Trilha (VEGAS Pro p. 412)
/// desfocando o canal alfa da camada, deslocando-o e compondo-o atrás dela.
pub fn apply_shadow_glow_2d(layer: &Frame, key: &ShadowGlowKey) -> Frame {
    let (w, h) = (layer.w, layer.h);
    if w == 0 || h == 0 {
        return layer.clone();
    }
    let intensity = if key.intensity.is_finite() {
        key.intensity.clamp(0.0, 2.0)
    } else {
        0.0
    };
    if intensity <= 1e-4 || key.color[3] <= 1e-4 {
        return layer.clone();
    }
    let ox = if key.offset_x.is_finite() {
        (key.offset_x * w as f32).round() as isize
    } else {
        0
    };
    let oy = if key.offset_y.is_finite() {
        (key.offset_y * h as f32).round() as isize
    } else {
        0
    };
    let mut alpha = vec![0.0f32; w * h];
    for y in 0..h {
        let sy = y as isize - oy;
        if sy < 0 || sy >= h as isize {
            continue;
        }
        let s_row = sy as usize * w;
        let d_row = y * w;
        for x in 0..w {
            let sx = x as isize - ox;
            if sx >= 0 && sx < w as isize {
                alpha[d_row + x] = layer.px[s_row + sx as usize][3];
            }
        }
    }
    let blur_n = if key.blur.is_finite() {
        key.blur.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let radius = ((blur_n * (w.min(h) as f32) * 0.08).round() as usize).min(48);
    if radius > 0 {
        // Duas passadas de desfoque em caixa separável (aproximação gaussiana rápida).
        let mut tmp = vec![0.0f32; w * h];
        for _ in 0..2 {
            // horizontal
            let win = (radius * 2 + 1) as f32;
            for y in 0..h {
                let row = &alpha[y * w..(y + 1) * w];
                let dst = &mut tmp[y * w..(y + 1) * w];
                let mut sum = 0.0f32;
                for dx in -(radius as isize)..=(radius as isize) {
                    let ix = dx.clamp(0, w as isize - 1) as usize;
                    sum += row[ix];
                }
                for (x, d) in dst.iter_mut().enumerate().take(w) {
                    *d = sum / win;
                    let sub_x = (x as isize - radius as isize).clamp(0, w as isize - 1) as usize;
                    let add_x =
                        (x as isize + radius as isize + 1).clamp(0, w as isize - 1) as usize;
                    sum += row[add_x] - row[sub_x];
                }
            }
            // vertical
            for x in 0..w {
                let mut sum = 0.0f32;
                for dy in -(radius as isize)..=(radius as isize) {
                    let iy = dy.clamp(0, h as isize - 1) as usize;
                    sum += tmp[iy * w + x];
                }
                for y in 0..h {
                    alpha[y * w + x] = sum / win;
                    let sub_y = (y as isize - radius as isize).clamp(0, h as isize - 1) as usize;
                    let add_y =
                        (y as isize + radius as isize + 1).clamp(0, h as isize - 1) as usize;
                    sum += tmp[add_y * w + x] - tmp[sub_y * w + x];
                }
            }
        }
    }

    let cr = key.color[0].clamp(0.0, 1.0);
    let cg = key.color[1].clamp(0.0, 1.0);
    let cb = key.color[2].clamp(0.0, 1.0);
    let ca = key.color[3].clamp(0.0, 1.0) * intensity;
    let mut out = Frame::new(w, h);
    out.px.par_iter_mut().enumerate().for_each(|(i, dst)| {
        let sa = (alpha[i] * ca).clamp(0.0, 1.0);
        let bg = [cr * sa, cg * sa, cb * sa, sa];
        let fg = layer.px[i];
        let ia = 1.0 - fg[3];
        *dst = [
            fg[0] + bg[0] * ia,
            fg[1] + bg[1] * ia,
            fg[2] + bg[2] * ia,
            fg[3] + bg[3] * ia,
        ];
    });
    out
}

#[inline]
fn blend_channel(mode: BlendMode, cb: f32, cs: f32) -> f32 {
    match mode {
        BlendMode::SourceAlpha => cs,
        BlendMode::Add => (cb + cs).min(1.0),
        BlendMode::Subtract => (cb - cs).max(0.0),
        BlendMode::Multiply => cb * cs,
        BlendMode::Screen => cb + cs - cb * cs,
        BlendMode::Overlay => blend_channel(BlendMode::HardLight, cs, cb),
        BlendMode::HardLight => {
            if cs <= 0.5 {
                cb * 2.0 * cs
            } else {
                let s = 2.0 * cs - 1.0;
                cb + s - cb * s
            }
        }
        BlendMode::Lighten => cb.max(cs),
        BlendMode::Darken => cb.min(cs),
        BlendMode::Difference => (cb - cs).abs(),
        BlendMode::Dodge => {
            if cs >= 1.0 {
                1.0
            } else {
                (cb / (1.0 - cs)).min(1.0)
            }
        }
        BlendMode::Burn => {
            if cs <= 0.0 {
                0.0
            } else {
                1.0 - ((1.0 - cb) / cs).min(1.0)
            }
        }
        BlendMode::DifferenceSquared => (cb - cs) * (cb - cs),
        // tratados em `blend`: não misturam cor pixel a pixel
        BlendMode::Cut | BlendMode::DisplacementMap | BlendMode::HeightMap | BlendMode::BumpMap => {
            cb
        }
    }
}

/// Mistura `top` (pré-multiplicado) sobre `dst` com opacidade e modo.
pub fn blend(dst: &mut Frame, top: &Frame, mode: BlendMode, opacity: f32) {
    let op = opacity.clamp(0.0, 1.0);
    if op <= 0.0 {
        return;
    }
    if mode.is_map() {
        apply_map(dst, top, mode, op);
        return;
    }
    if super::gpu::try_blend(dst, top, mode, op) {
        return;
    }
    dst.px
        .par_iter_mut()
        .zip(top.px.par_iter())
        .for_each(|(d, s)| {
            let s = [s[0] * op, s[1] * op, s[2] * op, s[3] * op];
            let sa = s[3];
            if sa <= 1e-6 {
                return;
            }
            if mode == BlendMode::SourceAlpha {
                let ia = 1.0 - sa;
                for k in 0..4 {
                    d[k] = s[k] + d[k] * ia;
                }
                return;
            }
            if mode == BlendMode::Cut {
                // a forma da origem vira transparência no fundo (pré-multiplicado)
                let ia = 1.0 - sa;
                for v in d.iter_mut() {
                    *v *= ia;
                }
                return;
            }
            let da = d[3];
            let mut o = [0f32; 4];
            for k in 0..3 {
                let cs = s[k] / sa;
                let cb = if da > 1e-6 { d[k] / da } else { 0.0 };
                let b = blend_channel(mode, cb, cs);
                o[k] = s[k] * (1.0 - da) + d[k] * (1.0 - sa) + sa * da * b;
            }
            o[3] = sa + da * (1.0 - sa);
            *d = o;
        });
}

/// Brilho (0..1) do mapa no pixel; onde o mapa é transparente vale cinza
/// médio (nada se move nem acende).
fn map_luma(top: &Frame, x: usize, y: usize) -> f32 {
    let x = x.min(top.w.saturating_sub(1));
    let y = y.min(top.h.saturating_sub(1));
    let Some(p) = top.px.get(y * top.w + x) else {
        return 0.5;
    };
    // pré-multiplicado: a luma já vem vezes alfa; o resto é cinza médio
    let l = 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
    let v = l + 0.5 * (1.0 - p[3]);
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.5
    }
}

/// Modos *Custom* do VEGAS (Displacement, Height e Bump Map): `top` é o mapa
/// e `dst` (os filhos, ou o fundo) é deformado ou iluminado por ele.
/// shortcut: intensidade fixa (5% da largura, luz no alto à esquerda) e
/// amostra do vizinho mais próximo; dar parâmetros quando alguém pedir.
fn apply_map(dst: &mut Frame, top: &Frame, mode: BlendMode, op: f32) {
    let (w, h) = (dst.w, dst.h);
    if w == 0 || h == 0 || top.w != w || top.h != h || dst.px.len() != w * h {
        return;
    }
    let src = dst.px.clone();
    let amount = 0.05 * w as f32 * op;
    let sample = |x: f32, y: f32| -> [f32; 4] {
        let cl = |v: f32, n: usize| {
            if v.is_finite() {
                v.round().clamp(0.0, (n - 1) as f32) as usize
            } else {
                0
            }
        };
        src.get(cl(y, h) * w + cl(x, w))
            .copied()
            .unwrap_or([0.0; 4])
    };
    dst.px.par_iter_mut().enumerate().for_each(|(i, d)| {
        let (x, y) = (i % w, i / w);
        // inclinação do relevo (diferença central)
        let gx = map_luma(top, x + 1, y) - map_luma(top, x.saturating_sub(1), y);
        let gy = map_luma(top, x, y + 1) - map_luma(top, x, y.saturating_sub(1));
        match mode {
            BlendMode::DisplacementMap => {
                // claro: a imagem sobe e vai à esquerda (pega o pixel da direita-baixo)
                let off = (map_luma(top, x, y) - 0.5) * 2.0 * amount;
                *d = sample(x as f32 + off, y as f32 + off);
            }
            BlendMode::HeightMap => {
                *d = sample(x as f32 + gx * amount * 4.0, y as f32 + gy * amount * 4.0);
            }
            _ => {
                // luz do alto à esquerda: rampa virada para ela acende
                let shade = (1.0 - (gx + gy) * 4.0 * op).clamp(0.0, 2.0);
                let a = d[3];
                for c in d.iter_mut().take(3) {
                    *c = (*c * shade).min(a);
                }
            }
        }
    });
}

/// Alfa de um evento considerando opacidade do evento, envelope de opacidade e fades,
/// com opção de ignorar fade de entrada/saída (quando substituído por uma transição).
fn event_alpha(e: &Event, t: Ticks, ignore_in: bool, ignore_out: bool) -> f32 {
    let mut g = if e.opacity.is_finite() {
        e.opacity.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let local = t - e.start;
    if let Some(env) = e.envelope(EnvKind::Opacity) {
        let ev_op = env.eval(local);
        if ev_op.is_finite() {
            g *= ev_op.clamp(0.0, 1.0);
        }
    }
    if !ignore_in && e.fade_in.len > Ticks::ZERO && local < e.fade_in.len {
        g *= e
            .fade_in
            .curve
            .shape(local.fraction_in(Ticks::ZERO, e.fade_in.len));
    }
    let rem = e.end() - t;
    if !ignore_out && e.fade_out.len > Ticks::ZERO && rem < e.fade_out.len {
        g *= e
            .fade_out
            .curve
            .shape(rem.fraction_in(Ticks::ZERO, e.fade_out.len));
    }
    g
}

pub fn event_layer(
    p: &Project,
    media: &MediaCache,
    e: &Event,
    t: Ticks,
    w: usize,
    h: usize,
) -> Option<Frame> {
    event_layer_opts(p, media, e, t, w, h, VideoRenderOpts::default())
}

/// Opções de renderização de prévia para um quadro composto.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoRenderOpts {
    pub prefer_proxy: bool,
    /// Ignora todos os efeitos de evento, trilha, ajuste e saída mestre (tela dividida "Antes").
    pub bypass_fx: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StereoEye {
    Center,
    Left,
    Right,
}

fn extract_stereo_eye(src: &RgbaImage, s3d: &Stereo3dClip, eye: StereoEye) -> Option<RgbaImage> {
    if eye == StereoEye::Center || s3d.layout == Stereo3dSourceLayout::Mono2D {
        return None;
    }
    let use_right = matches!(
        (eye, s3d.swap_lr),
        (StereoEye::Right, false) | (StereoEye::Left, true)
    );
    let (sw, sh) = (src.width(), src.height());
    match s3d.layout {
        Stereo3dSourceLayout::Mono2D => None,
        Stereo3dSourceLayout::SideBySideHalf | Stereo3dSourceLayout::SideBySideFull => {
            let half_w = (sw / 2).max(1);
            let x0 = if use_right {
                half_w.min(sw.saturating_sub(1))
            } else {
                0
            };
            let cw = if use_right {
                sw.saturating_sub(x0).max(1)
            } else {
                half_w
            };
            let mut out = RgbaImage::new(cw, sh.max(1));
            for y in 0..sh {
                for x in 0..cw {
                    let px = *src.get_pixel((x0 + x).min(sw - 1), y);
                    out.put_pixel(x, y, px);
                }
            }
            Some(out)
        }
        Stereo3dSourceLayout::TopBottomHalf => {
            let half_h = (sh / 2).max(1);
            let y0 = if use_right {
                half_h.min(sh.saturating_sub(1))
            } else {
                0
            };
            let ch = if use_right {
                sh.saturating_sub(y0).max(1)
            } else {
                half_h
            };
            let mut out = RgbaImage::new(sw.max(1), ch);
            for y in 0..ch {
                for x in 0..sw {
                    let px = *src.get_pixel(x, (y0 + y).min(sh - 1));
                    out.put_pixel(x, y, px);
                }
            }
            Some(out)
        }
    }
}

/// *Reduzir cintilação de entrelaçamento* (chave do evento no VEGAS Pro):
/// filtro vertical `[1, 2, 1] / 4`. Linhas de 1 pixel de altura ficam
/// divididas entre os dois campos e param de piscar na saída entrelaçada.
/// Quadros com menos de 3 linhas ou com `px` menor que `w × h` ficam como
/// estão (entrada hostil, §0.4).
pub(crate) fn reduce_interlace_flicker(f: &mut Frame) {
    let (w, h) = (f.w, f.h);
    if w == 0 || h < 3 || w.checked_mul(h).is_none_or(|n| f.px.len() < n) {
        return;
    }
    let src = f.px.clone();
    for y in 0..h {
        let up = y.saturating_sub(1);
        let dn = (y + 1).min(h - 1);
        for x in 0..w {
            let (Some(a), Some(b), Some(c)) =
                (src.get(up * w + x), src.get(y * w + x), src.get(dn * w + x))
            else {
                continue;
            };
            if let Some(o) = f.px.get_mut(y * w + x) {
                *o = std::array::from_fn(|ch| 0.25 * a[ch] + 0.5 * b[ch] + 0.25 * c[ch]);
            }
        }
    }
}

fn shift_frame_horizontal(src: &Frame, dx_px: f32) -> Frame {
    if dx_px.abs() < 0.25 {
        return src.clone();
    }
    let (w, h) = (src.w, src.h);
    let mut out = Frame::new(w, h);
    out.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, p) in row.iter_mut().enumerate() {
            *p = src.sample(x as f32 + 0.5 - dx_px, y as f32 + 0.5);
        }
    });
    out
}

fn apply_track_mask(dst: &mut Frame, mask: &Frame, mode: TrackMaskMode) {
    if super::gpu::try_track_mask(dst, mask, mode) {
        return;
    }
    dst.px
        .par_iter_mut()
        .zip(mask.px.par_iter())
        .for_each(|(d, m)| {
            let luma = (0.2126 * m[0] + 0.7152 * m[1] + 0.0722 * m[2]).clamp(0.0, 1.0);
            let alpha = m[3].clamp(0.0, 1.0);
            let k = match mode {
                TrackMaskMode::None => 1.0,
                TrackMaskMode::MultiplyMask => luma,
                TrackMaskMode::InvertedMultiplyMask => (1.0 - luma).clamp(0.0, 1.0),
                TrackMaskMode::AlphaMask => alpha,
                TrackMaskMode::InvertedAlphaMask => (1.0 - alpha).clamp(0.0, 1.0),
            };
            for c in d.iter_mut() {
                *c *= k;
            }
        });
}

fn compose_stereo_3d(left: &Frame, right: &Frame, mode: Stereo3dMode) -> Frame {
    let (w, h) = (left.w.max(1), left.h.max(1));
    let mut out = Frame::new(w, h);
    match mode {
        Stereo3dMode::Off | Stereo3dMode::LeftOnly => return left.clone(),
        Stereo3dMode::RightOnly => return right.clone(),
        Stereo3dMode::AnaglyphRedCyan => {
            if let Some(gpu_out) = super::gpu::try_anaglyph(left, right) {
                return gpu_out;
            }
            out.px
                .par_iter_mut()
                .zip(left.px.par_iter().zip(right.px.par_iter()))
                .for_each(|(o, (l, r))| {
                    *o = [l[0], r[1], r[2], l[3].max(r[3])];
                });
        }
        Stereo3dMode::SideBySideHalf | Stereo3dMode::SideBySideFull => {
            let half_w = (w / 2).max(1);
            let wf = w as f32;
            out.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
                let sy = y as f32 + 0.5;
                for (x, p) in row.iter_mut().enumerate() {
                    if x < half_w {
                        let sx = ((x as f32 + 0.5) / half_w as f32) * wf;
                        *p = left.sample(sx, sy);
                    } else {
                        let rx = (x - half_w) as f32 + 0.5;
                        let rw = (w - half_w).max(1) as f32;
                        let sx = (rx / rw) * wf;
                        *p = right.sample(sx, sy);
                    }
                }
            });
        }
        Stereo3dMode::TopBottomHalf => {
            let half_h = (h / 2).max(1);
            let hf = h as f32;
            out.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
                let (src, sy) = if y < half_h {
                    (left, ((y as f32 + 0.5) / half_h as f32) * hf)
                } else {
                    let ry = (y - half_h) as f32 + 0.5;
                    let rh = (h - half_h).max(1) as f32;
                    (right, (ry / rh) * hf)
                };
                for (x, p) in row.iter_mut().enumerate() {
                    *p = src.sample(x as f32 + 0.5, sy);
                }
            });
        }
    }
    out
}

fn event_layer_opts(
    p: &Project,
    media: &MediaCache,
    e: &Event,
    t: Ticks,
    w: usize,
    h: usize,
    opts: VideoRenderOpts,
) -> Option<Frame> {
    event_layer_eye(p, media, e, t, w, h, opts, StereoEye::Center)
}

/// Aplica efeitos de evento marcados como Pré Pan/Crop diretamente sobre o quadro
/// de origem antes da transformação de Pan/Crop (VEGAS Pro Pre/Post Pan/Crop chain).
fn apply_pre_pan_crop_fx(
    src: &RgbaImage,
    fx_chain: &[FxInstance],
    local: Ticks,
    fps: FrameRate,
    bypass_fx: bool,
) -> Option<RgbaImage> {
    if bypass_fx || !fx_chain.iter().any(|fx| fx.enabled && fx.pre_pan_crop) {
        return None;
    }
    let sw = src.width() as usize;
    let sh = src.height() as usize;
    if sw == 0 || sh == 0 {
        return None;
    }
    let mut frame = Frame::new(sw, sh);
    let raw = src.as_raw();
    for (dst, chunk) in frame.px.iter_mut().zip(raw.as_chunks::<4>().0) {
        *dst = [
            chunk[0] as f32 / 255.0,
            chunk[1] as f32 / 255.0,
            chunk[2] as f32 / 255.0,
            chunk[3] as f32 / 255.0,
        ];
    }
    for fx in fx_chain {
        if fx.enabled && fx.pre_pan_crop {
            vfx::apply(fx, &mut frame, local, fps);
        }
    }
    RgbaImage::from_raw(src.width(), src.height(), frame.to_rgba8())
}

#[allow(clippy::too_many_arguments)]
fn event_layer_eye(
    p: &Project,
    media: &MediaCache,
    e: &Event,
    t: Ticks,
    w: usize,
    h: usize,
    opts: VideoRenderOpts,
    eye: StereoEye,
) -> Option<Frame> {
    let m = p.media(e.media_id)?;
    if !m.has_video {
        return None;
    }
    let mt = e.media_time(t, m.duration)?;
    let local = t - e.start;
    let key = eval_pan_crop_smooth(&e.pan_crop, local);
    let src_fd = m
        .fps
        .unwrap_or(p.settings.fps)
        .ticks_per_frame()
        .max(Ticks::from_raw(1));
    let frame_idx = mt.0.div_euclid(src_fd.0);
    let frac = (mt.0 - frame_idx.saturating_mul(src_fd.0)) as f32 / src_fd.0 as f32;
    let need_interp = matches!(
        e.resample_mode,
        VideoResampleMode::OpticalFlow | VideoResampleMode::ForceBlend
    ) && frac > 0.02
        && frac < 0.98
        && !matches!(m.source, MediaSource::Generated(_));

    let mut f = if need_interp {
        let t0 = Ticks::from_raw(frame_idx.saturating_mul(src_fd.0).max(0));
        let t1 = t0 + src_fd;
        let src0 = media.video_frame_for_quality(m, t0, w as u32, h as u32, opts.prefer_proxy)?;
        let eye0 = extract_stereo_eye(&src0, &e.stereo_3d, eye);
        let pre0 = apply_pre_pan_crop_fx(
            eye0.as_ref().unwrap_or(&src0),
            &e.fx,
            local,
            p.settings.fps,
            opts.bypass_fx,
        );
        let f0 = draw_source_ex(
            pre0.as_ref().or(eye0.as_ref()).unwrap_or(&src0),
            w,
            h,
            &key,
            e.maintain_aspect,
            e.pan_crop_stretch_to_fill,
        );
        if let Some(src1) =
            media.video_frame_for_quality(m, t1, w as u32, h as u32, opts.prefer_proxy)
        {
            let eye1 = extract_stereo_eye(&src1, &e.stereo_3d, eye);
            let pre1 = apply_pre_pan_crop_fx(
                eye1.as_ref().unwrap_or(&src1),
                &e.fx,
                local,
                p.settings.fps,
                opts.bypass_fx,
            );
            let f1 = draw_source_ex(
                pre1.as_ref().or(eye1.as_ref()).unwrap_or(&src1),
                w,
                h,
                &key,
                e.maintain_aspect,
                e.pan_crop_stretch_to_fill,
            );
            if e.resample_mode == VideoResampleMode::OpticalFlow {
                super::transition::warp_flow(&f0, &f1, frac)
            } else {
                super::transition::dissolve_curves(&f0, &f1, 1.0 - frac, frac)
            }
        } else {
            f0
        }
    } else {
        let src = media.video_frame_for_quality(m, mt, w as u32, h as u32, opts.prefer_proxy)?;
        let eye_img = extract_stereo_eye(&src, &e.stereo_3d, eye);
        let src_base: &RgbaImage = eye_img.as_ref().unwrap_or(&src);
        let pre_img = apply_pre_pan_crop_fx(src_base, &e.fx, local, p.settings.fps, opts.bypass_fx);
        let src_ref: &RgbaImage = pre_img.as_ref().unwrap_or(src_base);
        draw_source_ex(
            src_ref,
            w,
            h,
            &key,
            e.maintain_aspect,
            e.pan_crop_stretch_to_fill,
        )
    };
    if e.reduce_flicker {
        reduce_interlace_flicker(&mut f);
    }
    let mask_apply_to_fx = e.pan_crop_mask_enabled
        && e.pan_crop_mask
            .as_deref()
            .is_some_and(|m| m.apply_to_fx && m.has_any_area(local));
    if e.pan_crop_mask_enabled && !mask_apply_to_fx {
        if let Some(mask_data) = e.pan_crop_mask.as_deref() {
            mask_data.apply_to_frame(&mut f, local);
        }
    }
    if eye != StereoEye::Center && e.stereo_3d.horizontal_offset.abs() > 1e-6 {
        let sign = if eye == StereoEye::Left { -0.5 } else { 0.5 };
        f = shift_frame_horizontal(&f, e.stereo_3d.horizontal_offset * (w as f32) * sign);
    }
    if opts.bypass_fx {
        return Some(f);
    }
    let media_fx = p.media_fx(m.id);
    if !media_fx.is_empty() {
        let media_fps = m.fps.unwrap_or(p.settings.fps);
        for fx in media_fx {
            vfx::apply(fx, &mut f, mt, media_fps);
        }
    }
    let fx_orig = (mask_apply_to_fx && e.fx.iter().any(|fx| fx.enabled && !fx.pre_pan_crop))
        .then(|| f.clone());
    for fx in &e.fx {
        if fx.pre_pan_crop {
            continue;
        }
        if fx.enabled && fx.kind == FxKind::Stabilization {
            let vals = fx.values(local);
            let smooth_k = (vals.first().copied().unwrap_or(65.0) / 100.0).clamp(0.0, 1.0);
            let border_zoom = vals.get(1).copied().unwrap_or(1.12);
            let rot_k = vals.get(2).copied().unwrap_or(0.35).clamp(0.0, 1.0);
            let (mut acc_dx, mut acc_dy, mut acc_ang, mut n_nbr) = (0.0f32, 0.0f32, 0.0f32, 0usize);
            if smooth_k > 1e-3 {
                let fd = e
                    .rate
                    .scale_ticks(p.settings.frame_dur())
                    .max(Ticks::from_millis_i64(1));
                if let Some(cur_s) = media.video_frame_for_quality(m, mt, 64, 36, true) {
                    for k in [-2i64, -1, 1, 2] {
                        let nbr_t = t + Ticks::from_raw(fd.0.saturating_mul(k));
                        if let Some(nbr_mt) = e.media_time(nbr_t, m.duration) {
                            if let Some(nbr_s) =
                                media.video_frame_for_quality(m, nbr_mt, 64, 36, true)
                            {
                                let (dx_n, dy_n, ang_n) =
                                    vfx::estimate_global_motion(&nbr_s, &cur_s);
                                acc_dx += dx_n;
                                acc_dy += dy_n;
                                acc_ang += ang_n;
                                n_nbr += 1;
                            }
                        }
                    }
                }
            }
            if n_nbr > 0 {
                let inv = 1.0 / (n_nbr as f32);
                vfx::apply_stabilization_transform(
                    &mut f,
                    -(acc_dx * inv) * (w as f32) * smooth_k,
                    -(acc_dy * inv) * (h as f32) * smooth_k,
                    -(acc_ang * inv) * rot_k * smooth_k,
                    border_zoom,
                );
            } else {
                vfx::apply_stabilization_transform(&mut f, 0.0, 0.0, 0.0, border_zoom);
            }
        } else {
            vfx::apply(fx, &mut f, local, p.settings.fps);
        }
    }
    if let (Some(orig), Some(mask_data)) = (fx_orig.as_ref(), e.pan_crop_mask.as_deref()) {
        mask_data.blend_fx_with_mask(orig, &mut f, local);
    }
    if let Some(quad) = super::planar_track::eval_planar_keys(&e.planar_pin, local) {
        f = super::planar_track::warp_frame_to_quad(&f, quad, w, h);
    }
    Some(f)
}

/// Renderiza um único evento isolado no instante `t` (usado na prévia A/B do modo expandido).
pub fn render_event_still(
    p: &Project,
    media: &MediaCache,
    ev_id: Id,
    t: Ticks,
    w: usize,
    h: usize,
    prefer_proxy: bool,
) -> Frame {
    let w = w.max(1);
    let h = h.max(1);
    let Some((ti, ei)) = p.find_event(ev_id) else {
        return Frame::filled(w, h, [0.0, 0.0, 0.0, 1.0]);
    };
    let e = &p.tracks[ti].events[ei];
    let clamped_t = t.clamp_safe(e.start, (e.end() - Ticks::from_raw(1)).max(e.start));
    let opts = VideoRenderOpts {
        prefer_proxy,
        bypass_fx: false,
    };
    event_layer_opts(p, media, e, clamped_t, w, h, opts)
        .unwrap_or_else(|| Frame::filled(w, h, [0.0, 0.0, 0.0, 1.0]))
}

/// Renderiza o quadro de um take específico de evento (usado na grade multicâmera).
#[allow(clippy::too_many_arguments)]
pub fn render_event_take_still(
    p: &Project,
    media: &MediaCache,
    ev_id: Id,
    take_idx: usize,
    t: Ticks,
    w: usize,
    h: usize,
    prefer_proxy: bool,
) -> Frame {
    let w = w.max(1);
    let h = h.max(1);
    let Some((ti, ei)) = p.find_event(ev_id) else {
        return Frame::filled(w, h, [0.0, 0.0, 0.0, 1.0]);
    };
    let mut ev = p.tracks[ti].events[ei].clone();
    let _ = crate::takes::set_active(&mut ev, take_idx);
    let clamped_t = t.clamp_safe(ev.start, (ev.end() - Ticks::from_raw(1)).max(ev.start));
    let opts = VideoRenderOpts {
        prefer_proxy,
        bypass_fx: false,
    };
    event_layer_opts(p, media, &ev, clamped_t, w, h, opts)
        .unwrap_or_else(|| Frame::filled(w, h, [0.0, 0.0, 0.0, 1.0]))
}

#[allow(clippy::too_many_arguments)]
fn render_track_eye(
    p: &Project,
    media: &MediaCache,
    track: &Track,
    t: Ticks,
    w: usize,
    h: usize,
    opts: VideoRenderOpts,
    eye: StereoEye,
) -> Option<Frame> {
    let mut active: Vec<&Event> = track
        .events
        .iter()
        .filter(|e| !e.mute && !e.is_adjustment && e.contains(t))
        .collect();
    if active.is_empty() {
        return None;
    }
    active.sort_by_key(|e| (e.start, e.end(), e.id));
    let n = active.len();
    // camadas mais antigas por baixo (sem transição)
    let mut base: Option<Frame> = None;
    for e in active.iter().take(n.saturating_sub(2)) {
        if let Some(mut f) = event_layer_eye(p, media, e, t, w, h, opts, eye) {
            f.scale_alpha(event_alpha(e, t, false, false));
            match &mut base {
                Some(b) => b.over(&f),
                None => base = Some(f),
            }
        }
    }
    let layer = if n >= 2 {
        let a = active[n - 2];
        let b = active[n - 1];
        if let Some(xf) = crate::crossfade::find_active_crossfade_pair(track, a.id, b.id) {
            let overlap = xf.len().max(Ticks::from_raw(1));
            let prog = t.fraction_in(xf.start, overlap);
            let fa = event_layer_eye(p, media, a, t, w, h, opts, eye).map(|mut f| {
                f.scale_alpha(event_alpha(a, t, false, true));
                f
            });
            let fb = event_layer_eye(p, media, b, t, w, h, opts, eye).map(|mut f| {
                f.scale_alpha(event_alpha(b, t, true, false));
                f
            });
            let fa = fa.unwrap_or_else(|| Frame::new(w, h));
            let fb = fb.unwrap_or_else(|| Frame::new(w, h));
            match &b.transition {
                Some(tr) if tr.kind != TransitionKind::Dissolve => {
                    let shaped = xf.in_curve.shape(prog);
                    Some(transition::apply(tr.kind, tr.softness, &fa, &fb, shaped))
                }
                _ => {
                    let wa = xf.out_curve.shape(1.0 - prog);
                    let wb = xf.in_curve.shape(prog);
                    Some(transition::dissolve_curves(&fa, &fb, wa, wb))
                }
            }
        } else {
            // Sobreposição sem crossfade ativo (corte seco ou evento contido):
            // `b` sobrepõe `a` respeitando apenas os fades/opacidade próprios.
            let mut out = event_layer_eye(p, media, a, t, w, h, opts, eye).map(|mut f| {
                f.scale_alpha(event_alpha(a, t, false, false));
                f
            });
            if let Some(mut fb) = event_layer_eye(p, media, b, t, w, h, opts, eye) {
                fb.scale_alpha(event_alpha(b, t, false, false));
                match &mut out {
                    Some(fa) => fa.over(&fb),
                    None => out = Some(fb),
                }
            }
            out
        }
    } else {
        let e = active[0];
        let local = t - e.start;
        match (
            &e.transition,
            e.fade_in.len > Ticks::ZERO && local < e.fade_in.len,
        ) {
            // transição sem evento anterior: entra a partir do transparente
            (Some(tr), true) => event_layer_eye(p, media, e, t, w, h, opts, eye).map(|mut f| {
                f.scale_alpha(event_alpha(e, t, true, false));
                let prog = e
                    .fade_in
                    .curve
                    .shape(local.fraction_in(Ticks::ZERO, e.fade_in.len));
                transition::apply(tr.kind, tr.softness, &Frame::new(w, h), &f, prog)
            }),
            _ => event_layer_eye(p, media, e, t, w, h, opts, eye).map(|mut f| {
                f.scale_alpha(event_alpha(e, t, false, false));
                f
            }),
        }
    };
    match (base, layer) {
        (Some(mut b), Some(l)) => {
            b.over(&l);
            Some(b)
        }
        (b, l) => l.or(b),
    }
}

/// Aplica eventos de ajuste (`Event.is_adjustment`) ativos na trilha no instante `t`
/// sobre a composição acumulada `out`, ponderados por opacidade × fades do evento.
fn apply_adjustment_events(track: &Track, out: &mut Frame, t: Ticks, fps: FrameRate) {
    let track_op = (track.opacity * track.env_value(EnvKind::Opacity, t)).clamp(0.0, 1.0);
    if !track_op.is_finite() || track_op <= 1e-4 {
        return;
    }
    let mut active: Vec<&Event> = track
        .events
        .iter()
        .filter(|e| e.is_adjustment && !e.mute && e.contains(t))
        .collect();
    if active.is_empty() {
        return;
    }
    active.sort_by_key(|e| (e.start, e.id));
    for ev in active {
        if !ev.fx.iter().any(|fx| fx.enabled) {
            continue;
        }
        let op = (event_alpha(ev, t, false, false) * track_op).clamp(0.0, 1.0);
        if !op.is_finite() || op <= 1e-4 {
            continue;
        }
        let local_t = t - ev.start;
        let mut adj = out.clone();
        for fx in &ev.fx {
            vfx::apply(fx, &mut adj, local_t, fps);
        }
        if op >= 1.0 - 1e-4 {
            *out = adj;
        } else if !super::gpu::try_mix_linear(out, &adj, op) {
            out.px
                .par_iter_mut()
                .zip(adj.px.par_iter())
                .for_each(|(o, a)| {
                    for c in 0..4 {
                        o[c] += (a[c] - o[c]) * op;
                    }
                });
        }
    }
}

/// Trilha de ajuste: aplica os FX da trilha sobre a composição acumulada das
/// trilhas abaixo e mistura o resultado pela opacidade × envelope (0..1).
fn apply_adjustment(track: &Track, out: &mut Frame, t: Ticks, fps: FrameRate) {
    let op = track.opacity * track.env_value(EnvKind::Opacity, t);
    // NaN ou intensidade nula não aplica nada (§0.4).
    if op.is_nan() || op <= 1e-4 || !track.fx.iter().any(|fx| fx.enabled) {
        return;
    }
    let op = op.min(1.0);
    let mut adj = out.clone();
    for fx in &track.fx {
        vfx::apply(fx, &mut adj, t, fps);
    }
    if op >= 1.0 {
        *out = adj;
        return;
    }
    if super::gpu::try_mix_linear(out, &adj, op) {
        return;
    }
    out.px
        .par_iter_mut()
        .zip(adj.px.par_iter())
        .for_each(|(o, a)| {
            for c in 0..4 {
                o[c] += (a[c] - o[c]) * op;
            }
        });
}

/// Renderiza o quadro do projeto no tempo exato `t` (ticks) na resolução w x h.
pub fn render_frame(p: &Project, media: &MediaCache, t: Ticks, w: usize, h: usize) -> Frame {
    render_frame_preview(p, media, t, w, h, false)
}

/// Renderiza o quadro do projeto com preferência opcional por proxies (§3.6).
pub fn render_frame_preview(
    p: &Project,
    media: &MediaCache,
    t: Ticks,
    w: usize,
    h: usize,
    prefer_proxy: bool,
) -> Frame {
    render_frame_with_opts(
        p,
        media,
        t,
        w,
        h,
        VideoRenderOpts {
            prefer_proxy,
            bypass_fx: false,
        },
    )
}

fn stereo_camera_params(p: &Project, w: usize, eye: StereoEye) -> (f32, f32) {
    let wf = w as f32;
    let inter = if p.settings.stereo_3d_interocular.is_finite() {
        p.settings.stereo_3d_interocular.clamp(0.0, 0.25)
    } else {
        0.035
    };
    let conv = if p.settings.stereo_3d_convergence.is_finite() {
        p.settings.stereo_3d_convergence.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let cam_x = match eye {
        StereoEye::Center => 0.0,
        StereoEye::Left => -inter * 0.5 * wf,
        StereoEye::Right => inter * 0.5 * wf,
    };
    (cam_x, conv * wf)
}

#[allow(clippy::too_many_arguments)]
fn render_track_processed(
    p: &Project,
    media: &MediaCache,
    track: &Track,
    t: Ticks,
    w: usize,
    h: usize,
    opts: VideoRenderOpts,
    eye: StereoEye,
    parent_3d: Option<&super::motion3d::Mat4>,
    bg: Option<&Frame>,
) -> Option<Frame> {
    let mut layer = render_track_eye(p, media, track, t, w, h, opts, eye)?;
    if !opts.bypass_fx {
        for fx in &track.fx {
            vfx::apply_with_aux(fx, &mut layer, bg, t, p.settings.fps);
        }
    }
    let ftc = track.env_value(EnvKind::FadeToColor, t);
    if ftc.abs() > 1e-4 {
        let target = if ftc > 0.0 { 1.0 } else { 0.0 };
        let k = ftc.abs().min(1.0);
        if !super::gpu::try_fade_to_color(&mut layer, target, k) {
            layer.px.par_iter_mut().for_each(|px| {
                for c in 0..3 {
                    px[c] += (target * px[3] - px[c]) * k;
                }
            });
        }
    }
    let mk = track.motion.eval(t);
    let (cam_x, conv_z) = stereo_camera_params(p, w, eye);
    if track.motion_3d || parent_3d.is_some() {
        let local_mat = super::motion3d::motion_to_mat4(&mk, w as f32, h as f32);
        let world_mat = match parent_3d {
            Some(pm) => super::motion3d::mat4_mul(pm, &local_mat),
            None => local_mat,
        };
        let needs_3d =
            parent_3d.is_some() || !super::motion3d::is_identity(&mk) || cam_x.abs() > 1e-5;
        if needs_3d {
            layer = super::motion3d::apply_motion_3d_mat(&layer, &world_mat, cam_x, conv_z);
        }
    } else if !motion_2d_is_identity(&mk) {
        layer = apply_motion(&layer, &mk);
    }
    if track.glow_2d_enabled {
        let gk = track.glow_2d.eval(t);
        layer = apply_shadow_glow_2d(&layer, &gk);
    }
    if track.shadow_2d_enabled {
        let sk = track.shadow_2d.eval(t);
        layer = apply_shadow_glow_2d(&layer, &sk);
    }
    Some(layer)
}

/// Ordena faixas 3D contíguas por profundidade Z do mundo (mais distantes atrás,
/// mais próximas na frente) preservando a ordem relativa de faixas 2D/máscaras.
fn sort_sibling_3d_runs<'a>(
    list: Vec<&'a Track>,
    t: Ticks,
    w: usize,
    h: usize,
    parent_3d: Option<&super::motion3d::Mat4>,
) -> Vec<&'a Track> {
    let mut out = Vec::with_capacity(list.len());
    let mut run: Vec<(&'a Track, f32)> = Vec::new();
    let flush = |run: &mut Vec<(&'a Track, f32)>, out: &mut Vec<&'a Track>| {
        if run.len() > 1 {
            // Z menor (mais negativo) fica atrás e é composto primeiro.
            run.sort_by(|a, b| a.1.total_cmp(&b.1));
        }
        out.extend(run.drain(..).map(|(tr, _)| tr));
    };
    for tr in list {
        if tr.kind == TrackKind::Video
            && tr.motion_3d
            && !tr.is_folder
            && !tr.is_adjustment()
            && tr.mask_mode == TrackMaskMode::None
        {
            let mk = tr.motion.eval(t);
            let lm = super::motion3d::motion_to_mat4(&mk, w as f32, h as f32);
            let wm = match parent_3d {
                Some(pm) => super::motion3d::mat4_mul(pm, &lm),
                None => lm,
            };
            run.push((tr, super::motion3d::world_center_z(&wm)));
        } else {
            flush(&mut run, &mut out);
            out.push(tr);
        }
    }
    flush(&mut run, &mut out);
    out
}

#[allow(clippy::too_many_arguments)]
fn compose_subtree(
    p: &Project,
    media: &MediaCache,
    track: &Track,
    t: Ticks,
    w: usize,
    h: usize,
    opts: VideoRenderOpts,
    eye: StereoEye,
    any_solo: bool,
    out: &mut Frame,
    depth: usize,
    parent_3d: Option<&super::motion3d::Mat4>,
) {
    if depth > MAX_TRACK_DEPTH {
        return;
    }
    if p.is_track_effectively_muted(track.id) {
        return;
    }
    let video_children: Vec<&Track> = p
        .tracks
        .iter()
        .filter(|c| {
            c.parent_track_id == Some(track.id)
                && (c.kind == TrackKind::Video || (track.is_folder && c.is_folder))
        })
        .collect();
    if track.is_folder {
        let ordered = sort_sibling_3d_runs(
            video_children.into_iter().rev().collect(),
            t,
            w,
            h,
            parent_3d,
        );
        for child in ordered {
            compose_subtree(
                p,
                media,
                child,
                t,
                w,
                h,
                opts,
                eye,
                any_solo,
                out,
                depth + 1,
                parent_3d,
            );
        }
        return;
    }
    if track.kind != TrackKind::Video {
        return;
    }
    let track_active = !any_solo || p.is_track_effectively_soloed(track.id);
    if track.is_adjustment() {
        if track_active && !opts.bypass_fx {
            apply_adjustment(track, out, t, p.settings.fps);
        }
        return;
    }
    if video_children.is_empty() {
        if !track_active {
            return;
        }
        if let Some(layer) =
            render_track_processed(p, media, track, t, w, h, opts, eye, parent_3d, Some(out))
        {
            if track.mask_mode != TrackMaskMode::None {
                apply_track_mask(out, &layer, track.mask_mode);
            } else {
                let op = track.opacity * track.env_value(EnvKind::Opacity, t);
                blend(out, &layer, track.blend_at(t), op);
            }
        }
        if !opts.bypass_fx {
            apply_adjustment_events(track, out, t, p.settings.fps);
        }
        return;
    }

    // Subárvore Pai/Filho (composição em grupo com máscara e movimento pai 2D ou 3D, VEGAS Pro pp. 740, 754).
    let pmk = track.parent_motion.eval(t);
    let own_parent_3d = track.parent_motion_3d.then(|| {
        let pm = super::motion3d::motion_to_mat4(&pmk, w as f32, h as f32);
        match parent_3d {
            Some(anc) => super::motion3d::mat4_mul(anc, &pm),
            None => pm,
        }
    });
    let child_parent_3d = own_parent_3d.as_ref().or(parent_3d);

    let mut group = Frame::new(w, h);
    let ordered_children = sort_sibling_3d_runs(
        video_children.into_iter().rev().collect(),
        t,
        w,
        h,
        child_parent_3d,
    );
    for child in ordered_children {
        if !p.is_track_effectively_muted(child.id) && child.mask_mode != TrackMaskMode::None {
            if !any_solo || p.is_track_effectively_soloed(child.id) {
                if let Some(mask) = render_track_processed(
                    p,
                    media,
                    child,
                    t,
                    w,
                    h,
                    opts,
                    eye,
                    child_parent_3d,
                    Some(&group),
                ) {
                    apply_track_mask(&mut group, &mask, child.mask_mode);
                }
            }
        } else {
            compose_subtree(
                p,
                media,
                child,
                t,
                w,
                h,
                opts,
                eye,
                any_solo,
                &mut group,
                depth + 1,
                child_parent_3d,
            );
        }
    }
    if track_active {
        if let Some(layer) = render_track_processed(
            p,
            media,
            track,
            t,
            w,
            h,
            opts,
            eye,
            child_parent_3d,
            Some(&group),
        ) {
            if track.mask_mode != TrackMaskMode::None {
                apply_track_mask(&mut group, &layer, track.mask_mode);
            } else {
                blend(&mut group, &layer, track.blend_at(t), 1.0);
            }
        }
    }
    if !track.parent_motion_3d && !motion_2d_is_identity(&pmk) {
        group = apply_motion(&group, &pmk);
    }
    let op = track.opacity * track.env_value(EnvKind::Opacity, t);
    blend(out, &group, BlendMode::SourceAlpha, op);
}

fn render_frame_eye(
    p: &Project,
    media: &MediaCache,
    t: Ticks,
    w: usize,
    h: usize,
    opts: VideoRenderOpts,
    eye: StereoEye,
) -> Frame {
    let bg = p.settings.background;
    let mut out = Frame::filled(w, h, [bg[0], bg[1], bg[2], 1.0]);
    let any_solo = p.any_solo(TrackKind::Video);
    let track_ids: std::collections::HashSet<Id> = p.tracks.iter().map(|t| t.id).collect();
    let top_level: Vec<&Track> = p
        .tracks
        .iter()
        .rev()
        .filter(|track| {
            !track
                .parent_track_id
                .is_some_and(|pid| pid != track.id && track_ids.contains(&pid))
        })
        .collect();
    let ordered = sort_sibling_3d_runs(top_level, t, w, h, None);
    for track in ordered {
        compose_subtree(
            p, media, track, t, w, h, opts, eye, any_solo, &mut out, 0, None,
        );
    }
    if !opts.bypass_fx {
        for fx in &p.master.video_fx {
            vfx::apply(fx, &mut out, t, p.settings.fps);
        }
        // Envelope de Desfoque de Movimento do Barramento de Vídeo (Ctrl+Shift+B)
        let mb = p.master.video_env_value(EnvKind::MotionBlur, t);
        if mb.is_finite() && mb > 1e-3 {
            let mut fx_mb = FxInstance::new(FxKind::MotionBlur);
            if let Some(p1) = fx_mb.params.get_mut(1) {
                p1.value = (mb.clamp(0.0, 1.0) * 6.0).clamp(0.0, 15.0);
            }
            vfx::apply(&fx_mb, &mut out, t, p.settings.fps);
        }
    }
    // Envelopes de Nível de Composição e Fade para Cor da Trilha do Barramento de Vídeo
    let master_op = p.master.video_env_value(EnvKind::Opacity, t);
    if master_op.is_finite() && master_op < 1.0 - 1e-4 {
        let k = master_op.clamp(0.0, 1.0);
        out.px.par_iter_mut().for_each(|px| {
            px[0] = bg[0] + (px[0] - bg[0]) * k;
            px[1] = bg[1] + (px[1] - bg[1]) * k;
            px[2] = bg[2] + (px[2] - bg[2]) * k;
        });
    }
    let master_ftc = p.master.video_env_value(EnvKind::FadeToColor, t);
    if master_ftc.is_finite() && master_ftc.abs() > 1e-4 {
        let target = if master_ftc > 0.0 { 1.0 } else { 0.0 };
        let k = master_ftc.abs().min(1.0);
        out.px.par_iter_mut().for_each(|px| {
            for c in 0..3 {
                px[c] += (target * px[3] - px[c]) * k;
            }
        });
    }
    // garante saída opaca
    out.px.par_iter_mut().for_each(|px| {
        let ia = 1.0 - px[3];
        if ia > 0.0 {
            px[0] += bg[0] * ia;
            px[1] += bg[1] * ia;
            px[2] += bg[2] * ia;
            px[3] = 1.0;
        }
    });
    out
}

/// Aplica a rotação de saída do projeto (`OutputRotation`) ao quadro renderizado.
pub fn rotate_frame(src: &Frame, rot: OutputRotation) -> Frame {
    let (sw, sh) = (src.w, src.h);
    if sw == 0 || sh == 0 || rot == OutputRotation::Deg0 {
        return src.clone();
    }
    match rot {
        OutputRotation::Deg0 => src.clone(),
        OutputRotation::Deg180 => {
            let mut dst = Frame::new(sw, sh);
            let total = sw.saturating_mul(sh);
            for i in 0..total.min(src.px.len()) {
                dst.px[total - 1 - i] = src.px[i];
            }
            dst
        }
        OutputRotation::Cw90 => {
            // (x, y) em sw×sh -> (sh - 1 - y, x) em sh×sw
            let (dw, dh) = (sh, sw);
            let mut dst = Frame::new(dw, dh);
            for y in 0..sh {
                for x in 0..sw {
                    let dx = sh - 1 - y;
                    let dy = x;
                    dst.px[dy * dw + dx] = src.px[y * sw + x];
                }
            }
            dst
        }
        OutputRotation::Ccw90 => {
            // (x, y) em sw×sh -> (y, sw - 1 - x) em sh×sw
            let (dw, dh) = (sh, sw);
            let mut dst = Frame::new(dw, dh);
            for y in 0..sh {
                for x in 0..sw {
                    let dx = y;
                    let dy = sw - 1 - x;
                    dst.px[dy * dw + dx] = src.px[y * sw + x];
                }
            }
            dst
        }
    }
}

/// Renderiza o quadro do projeto com controle explícito de proxies e bypass de efeitos.
pub fn render_frame_with_opts(
    p: &Project,
    media: &MediaCache,
    t: Ticks,
    w: usize,
    h: usize,
    opts: VideoRenderOpts,
) -> Frame {
    let rot = p.settings.output_rotation;
    let (rw, rh) = if rot.swaps_axes() { (h, w) } else { (w, h) };
    let mode = p.settings.stereo_3d;
    let base = match mode {
        Stereo3dMode::Off => render_frame_eye(p, media, t, rw, rh, opts, StereoEye::Center),
        Stereo3dMode::LeftOnly => render_frame_eye(p, media, t, rw, rh, opts, StereoEye::Left),
        Stereo3dMode::RightOnly => render_frame_eye(p, media, t, rw, rh, opts, StereoEye::Right),
        Stereo3dMode::AnaglyphRedCyan
        | Stereo3dMode::SideBySideHalf
        | Stereo3dMode::SideBySideFull
        | Stereo3dMode::TopBottomHalf => {
            let left = render_frame_eye(p, media, t, rw, rh, opts, StereoEye::Left);
            let right = render_frame_eye(p, media, t, rw, rh, opts, StereoEye::Right);
            compose_stereo_3d(&left, &right, mode)
        }
    };
    if rot == OutputRotation::Deg0 {
        base
    } else {
        rotate_frame(&base, rot)
    }
}

/// Reamostra o retângulo `(sx, sy, sw, sh)` de `src` para o retângulo
/// `(dx, dy, dw, dh)` dentro de um quadro de dimensões `(w, h)` sobre fundo preto opaco.
#[allow(clippy::too_many_arguments)]
pub fn resample_rect(
    src: &Frame,
    sx: f32,
    sy: f32,
    sw: f32,
    sh: f32,
    w: usize,
    h: usize,
    dx: f32,
    dy: f32,
    dw: f32,
    dh: f32,
) -> Frame {
    let w = w.max(1);
    let h = h.max(1);
    let mut out = Frame::filled(w, h, [0.0, 0.0, 0.0, 1.0]);
    if src.w == 0 || src.h == 0 || sw <= 0.0 || sh <= 0.0 || dw <= 0.0 || dh <= 0.0 {
        return out;
    }
    let rx = sw / dw;
    let ry = sh / dh;
    let d_x0 = dx.floor().max(0.0) as usize;
    let d_y0 = dy.floor().max(0.0) as usize;
    let d_x1 = (dx + dw).ceil().clamp(0.0, w as f32) as usize;
    let d_y1 = (dy + dh).ceil().clamp(0.0, h as f32) as usize;
    out.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        if y < d_y0 || y >= d_y1 {
            return;
        }
        let src_y = sy + (y as f32 + 0.5 - dy) * ry;
        if src_y < 0.0 || src_y > src.h as f32 {
            return;
        }
        for (x, p) in row.iter_mut().enumerate().take(d_x1).skip(d_x0) {
            let src_x = sx + (x as f32 + 0.5 - dx) * rx;
            if src_x < 0.0 || src_x > src.w as f32 {
                continue;
            }
            let c = src.sample(src_x, src_y);
            let ia = (1.0 - c[3]).clamp(0.0, 1.0);
            *p = [c[0], c[1], c[2], (c[3] + ia).clamp(0.0, 1.0)];
        }
    });
    out
}

/// Redimensiona proporcionalmente `src` para caber em `(w, h)` mantendo proporção.
pub fn scale_frame_fit(src: &Frame, w: usize, h: usize) -> Frame {
    let (w, h) = (w.max(1), h.max(1));
    if src.w == w && src.h == h {
        return src.clone();
    }
    if src.w == 0 || src.h == 0 {
        return Frame::filled(w, h, [0.0, 0.0, 0.0, 1.0]);
    }
    let scale = (w as f32 / src.w as f32).min(h as f32 / src.h as f32);
    let dw = src.w as f32 * scale;
    let dh = src.h as f32 * scale;
    resample_rect(
        src,
        0.0,
        0.0,
        src.w as f32,
        src.h as f32,
        w,
        h,
        (w as f32 - dw) * 0.5,
        (h as f32 - dh) * 0.5,
        dw,
        dh,
    )
}

#[cfg(test)]
mod blend_modes_tests {
    use super::*;

    fn px(c: f32, a: f32) -> Frame {
        let mut f = Frame::new(1, 1);
        f.px[0] = [c * a, c * a, c * a, a];
        f
    }

    /// Modos de composição que faltavam (VEGAS Pro): Dodge, Burn, Diferença ao
    /// quadrado e Recortar, sobre um fundo opaco.
    #[test]
    fn modos_dodge_burn_diferenca_quadrado_e_recortar() {
        let run = |mode, bg: f32, top: f32| {
            let mut d = px(bg, 1.0);
            blend(&mut d, &px(top, 1.0), mode, 1.0);
            d.px[0]
        };
        let near = |a: f32, b: f32| (a - b).abs() < 1e-5;
        // dodge: 0,25 / (1 - 0,5) = 0,5; origem branca satura
        assert!(near(run(BlendMode::Dodge, 0.25, 0.5)[0], 0.5));
        assert!(near(run(BlendMode::Dodge, 0.25, 1.0)[0], 1.0));
        // burn: 1 - (1 - 0,75) / 0,5 = 0,5; origem preta zera
        assert!(near(run(BlendMode::Burn, 0.75, 0.5)[0], 0.5));
        assert!(near(run(BlendMode::Burn, 0.75, 0.0)[0], 0.0));
        // diferença ao quadrado: (0,8 - 0,3)² = 0,25
        assert!(near(run(BlendMode::DifferenceSquared, 0.8, 0.3)[0], 0.25));
        // recortar: origem opaca deixa o fundo transparente; meio alfa, meio fundo
        assert_eq!(run(BlendMode::Cut, 0.6, 0.9), [0.0; 4]);
        let mut d = px(0.6, 1.0);
        blend(&mut d, &px(0.9, 0.5), BlendMode::Cut, 1.0);
        assert!(near(d.px[0][3], 0.5) && near(d.px[0][0], 0.3));
        // nomes salvos voltam ao mesmo modo
        for m in BlendMode::ALL {
            assert_eq!(BlendMode::from_id(m.id()), m);
        }
    }
}

#[cfg(test)]
mod map_tests {
    use super::*;

    fn ramp(w: usize, h: usize) -> Frame {
        let mut f = Frame::new(w, h);
        for (i, p) in f.px.iter_mut().enumerate() {
            let v = (i % w) as f32 / (w - 1) as f32;
            *p = [v, v, v, 1.0];
        }
        f
    }

    fn flat(w: usize, h: usize, v: f32, a: f32) -> Frame {
        let mut f = Frame::new(w, h);
        for p in f.px.iter_mut() {
            *p = [v * a, v * a, v * a, a];
        }
        f
    }

    /// Custom Map do VEGAS: cinza médio ou mapa transparente não mexe; claro
    /// puxa a imagem; o relevo escurece a rampa virada contra a luz.
    #[test]
    fn mapas_de_deslocamento_altura_e_relevo() {
        let (w, h) = (40, 4);
        for mode in [
            BlendMode::DisplacementMap,
            BlendMode::HeightMap,
            BlendMode::BumpMap,
        ] {
            for map in [flat(w, h, 0.5, 1.0), flat(w, h, 0.9, 0.0)] {
                let mut d = ramp(w, h);
                blend(&mut d, &map, mode, 1.0);
                assert_eq!(d.px, ramp(w, h).px, "{mode:?} com mapa neutro");
            }
        }
        // branco: cada pixel pega o de 2 px (5% de 40) à direita e abaixo
        let mut d = ramp(w, h);
        blend(
            &mut d,
            &flat(w, h, 1.0, 1.0),
            BlendMode::DisplacementMap,
            1.0,
        );
        assert_eq!(d.px[10], ramp(w, h).px[2 * w + 12]);
        // relevo que sobe para a direita fica contra a luz da esquerda
        let mut d = flat(w, h, 0.5, 1.0);
        blend(&mut d, &ramp(w, h), BlendMode::BumpMap, 1.0);
        assert!(d.px[w + 10][0] < 0.5 && d.px[w + 10][3] == 1.0);
        // mapa de outro tamanho não mexe nem entra em pânico
        let mut d = ramp(w, h);
        blend(&mut d, &flat(3, 3, 1.0, 1.0), BlendMode::HeightMap, 1.0);
        assert_eq!(d.px, ramp(w, h).px);
    }
}

#[cfg(test)]
mod adjustment_tests {
    use super::*;
    use crate::commands::{run_command, HeadlessHost};
    use crate::session::EditorSession;

    fn project_with_adjustment(fx: Option<FxKind>) -> Project {
        let mut p = Project::default();
        let mut t = Track::new(TrackKind::Video, "Ajuste 1");
        t.adjustment = true;
        if let Some(k) = fx {
            t.fx.push(FxInstance::new(k));
        }
        p.tracks.push(t);
        p
    }

    fn first_red(p: &Project) -> f32 {
        let cache = MediaCache::default();
        let f = render_frame(p, &cache, Ticks::ZERO, 4, 4);
        f.px[0][0]
    }

    #[test]
    fn adjustment_track_applies_fx_to_composite_below() {
        // fundo preto invertido vira branco
        let p = project_with_adjustment(Some(FxKind::Invert));
        assert!((first_red(&p) - 1.0).abs() < 1e-4);
    }

    #[test]
    fn adjustment_track_mixes_by_opacity() {
        let mut p = project_with_adjustment(Some(FxKind::Invert));
        p.tracks[0].opacity = 0.5;
        assert!((first_red(&p) - 0.5).abs() < 1e-4);
    }

    #[test]
    fn adjustment_track_muted_or_empty_does_nothing() {
        let mut p = project_with_adjustment(Some(FxKind::Invert));
        p.tracks[0].mute = true;
        assert!(first_red(&p).abs() < 1e-4);
        let p = project_with_adjustment(None);
        assert!(first_red(&p).abs() < 1e-4);
    }

    #[test]
    fn adjustment_track_nan_opacity_is_ignored() {
        let mut p = project_with_adjustment(Some(FxKind::Invert));
        p.tracks[0].opacity = f32::NAN;
        assert!(first_red(&p).abs() < 1e-4);
    }

    #[test]
    fn video_event_opacity_scales_rendered_alpha() {
        let mut p = Project::new_default();
        let m = MediaItem {
            id: new_id(),
            name: "branco".into(),
            source: MediaSource::Generated(GenSpec::SolidColor {
                color: [1.0, 1.0, 1.0, 1.0],
            }),
            duration: Some(Ticks::from_secs_i64(10)),
            has_video: true,
            has_audio: false,
            width: 8,
            height: 8,
            fps: Some(FrameRate::FPS_30),
            info: String::new(),
            proxy_path: None,
        };
        let mid = m.id;
        p.media.push(m);
        let mut ev = Event::new(
            p.media(mid).expect("mídia presente"),
            Ticks::ZERO,
            Ticks::from_secs_i64(5),
        );
        ev.opacity = 0.5;
        p.tracks[0].events.push(ev);
        let cache = MediaCache::default();
        let f = render_frame_preview(&p, &cache, Ticks::from_secs_i64(1), 8, 8, false);
        let px = f.px[0];
        assert!(
            px[0] > 0.45 && px[0] < 0.55,
            "opacidade 0.5 do evento deve reduzir a luminância pela metade: {px:?}"
        );
        p.tracks[0].events[0].opacity = 0.0;
        let f0 = render_frame_preview(&p, &cache, Ticks::from_secs_i64(1), 8, 8, false);
        assert!(
            f0.px[0][0] < 0.02,
            "opacidade 0.0 do evento deve ficar transparente: {:?}",
            f0.px[0]
        );
    }

    #[test]
    fn old_project_without_field_loads_as_normal_track() {
        let json = r#"{"settings": {"width": 8, "height": 8, "fps": 30.0, "sample_rate": 48000},
            "media": [],
            "tracks": [{"id": 1, "name": "V", "kind": "Video", "events": []}]}"#;
        let (p, _) = Project::from_json(json).expect("projeto válido");
        assert!(!p.tracks[0].adjustment);
        assert!(!p.tracks[0].is_adjustment());
    }

    #[test]
    fn insert_adjustment_command_creates_video_adjustment_track() {
        let mut s = EditorSession::new(Project::new_default());
        let before = s.project.tracks.len();
        run_command("insert.track_adjustment", &mut s, &mut HeadlessHost).expect("comando executa");
        assert_eq!(s.project.tracks.len(), before + 1);
        let adj: Vec<_> = s
            .project
            .tracks
            .iter()
            .filter(|t| t.is_adjustment())
            .collect();
        assert_eq!(adj.len(), 1);
        assert_eq!(adj[0].kind, TrackKind::Video);
        assert_eq!(adj[0].name, "Ajuste 1");
    }

    #[test]
    fn adjustment_track_does_not_accept_events() {
        let mut t = Track::new(TrackKind::Video, "A");
        assert!(t.accepts(TrackKind::Video));
        t.adjustment = true;
        assert!(!t.accepts(TrackKind::Video));
        assert!(!t.accepts(TrackKind::Audio));
    }

    #[test]
    fn bypass_fx_ignora_efeitos_de_evento_trilha_e_master() {
        let mut p = Project::default();
        p.settings.background = [0.0, 0.0, 0.0];
        p.master.video_fx.push(FxInstance::new(FxKind::Invert));
        let cache = MediaCache::default();
        let normal = render_frame_with_opts(
            &p,
            &cache,
            Ticks::ZERO,
            4,
            4,
            VideoRenderOpts {
                prefer_proxy: false,
                bypass_fx: false,
            },
        );
        let bypassed = render_frame_with_opts(
            &p,
            &cache,
            Ticks::ZERO,
            4,
            4,
            VideoRenderOpts {
                prefer_proxy: false,
                bypass_fx: true,
            },
        );
        assert!((normal.px[0][0] - 1.0).abs() < 1e-4);
        assert!(bypassed.px[0][0].abs() < 1e-4);
    }

    #[test]
    fn pai_filho_mascara_e_estereoscopico_3d() {
        let mut p = Project::default();
        p.settings.background = [0.0, 0.0, 0.0];
        let mut parent = Track::new(TrackKind::Video, "Pai");
        let mut child = Track::new(TrackKind::Video, "Filho");
        let mut mask_tr = Track::new(TrackKind::Video, "Máscara");

        let green_m = MediaItem {
            id: new_id(),
            name: "Verde".into(),
            source: MediaSource::Generated(GenSpec::SolidColor {
                color: [0.0, 1.0, 0.0, 1.0],
            }),
            duration: None,
            width: 32,
            height: 32,
            fps: None,
            has_video: true,
            has_audio: false,
            info: String::new(),
            proxy_path: None,
        };
        let half_black = MediaItem {
            id: new_id(),
            name: "Escuro".into(),
            source: MediaSource::Generated(GenSpec::SolidColor {
                color: [0.5, 0.5, 0.5, 1.0],
            }),
            duration: None,
            width: 32,
            height: 32,
            fps: None,
            has_video: true,
            has_audio: false,
            info: String::new(),
            proxy_path: None,
        };
        p.media = vec![green_m.clone(), half_black.clone()];
        let ev_c = Event::new(&green_m, Ticks::ZERO, Ticks::from_secs_i64(2));
        child.events.push(ev_c);
        child.parent_track_id = Some(parent.id);

        let ev_m = Event::new(&half_black, Ticks::ZERO, Ticks::from_secs_i64(2));
        mask_tr.events.push(ev_m);
        mask_tr.parent_track_id = Some(parent.id);
        mask_tr.mask_mode = TrackMaskMode::MultiplyMask;

        // Movimento no Pai desloca o grupo para fora da borda esquerda em parte do quadro
        parent.parent_motion.keys[0].value.x = 0.5;
        p.tracks = vec![parent, mask_tr, child];

        let cache = MediaCache::default();
        let f = render_frame(&p, &cache, Ticks::ZERO, 20, 20);
        // Lado esquerdo fica preto pelo deslocamento Pai/Filho, lado direito mascarado em ~0.5
        assert!(f.px[10 * 20 + 2][1] < 0.05);
        assert!((f.px[10 * 20 + 18][1] - 0.5).abs() < 0.08);

        // Estereoscópico 3D: Anáglifo vermelho/ciano + lado a lado com offset horizontal
        let mut p3d = Project::default();
        p3d.settings.background = [0.0, 0.0, 0.0];
        p3d.settings.stereo_3d = Stereo3dMode::AnaglyphRedCyan;
        let white_m = MediaItem {
            id: new_id(),
            name: "Branco".into(),
            source: MediaSource::Generated(GenSpec::SolidColor {
                color: [1.0, 1.0, 1.0, 1.0],
            }),
            duration: None,
            width: 20,
            height: 20,
            fps: None,
            has_video: true,
            has_audio: false,
            info: String::new(),
            proxy_path: None,
        };
        p3d.media = vec![white_m.clone()];
        let mut tr3d = Track::new(TrackKind::Video, "3D");
        tr3d.motion.keys[0].value.scale_x = 0.4;
        let mut ev3d = Event::new(&white_m, Ticks::ZERO, Ticks::from_secs_i64(2));
        ev3d.stereo_3d = Stereo3dClip {
            layout: Stereo3dSourceLayout::Mono2D,
            swap_lr: false,
            horizontal_offset: 0.2,
        };
        tr3d.events.push(ev3d);
        p3d.tracks = vec![tr3d];
        let ana = render_frame(&p3d, &cache, Ticks::ZERO, 40, 20);
        // Faixa escalada 0.4× ao redor de x=20: esquerda cobre ~12..26,4 e direita ~13,6..28
        let left_px = ana.px[10 * 40 + 12];
        let right_px = ana.px[10 * 40 + 27];
        assert!(left_px[0] > 0.5 && left_px[1] < 0.2 && left_px[2] < 0.2);
        assert!(right_px[0] < 0.2 && right_px[1] > 0.5 && right_px[2] > 0.5);

        p3d.settings.stereo_3d = Stereo3dMode::SideBySideHalf;
        let sbs = render_frame(&p3d, &cache, Ticks::ZERO, 40, 20);
        assert_eq!((sbs.w, sbs.h), (40, 20));
    }
}

#[cfg(test)]
mod pan_crop_tests {
    use super::*;

    /// Imagem 4x4: coluna da esquerda vermelha, linha de cima azul.
    fn src() -> RgbaImage {
        let mut img = RgbaImage::new(4, 4);
        for (x, y, p) in img.enumerate_pixels_mut() {
            let r = if x == 0 { 255 } else { 0 };
            let b = if y == 0 { 255 } else { 0 };
            *p = image::Rgba([r, 0, b, 255]);
        }
        img
    }

    #[test]
    fn espelhar_na_horizontal_traz_a_coluna_da_direita_para_a_esquerda() {
        let key = PanCropKey {
            flip_h: true,
            ..PanCropKey::default()
        };
        let f = draw_source(&src(), 4, 4, &key, false);
        // pixel (0,1): sem espelhar seria vermelho; espelhado vem da coluna 3
        assert!(f.px[4][0] < 0.1, "{:?}", f.px[4]);
        assert!(f.px[4 + 3][0] > 0.9, "{:?}", f.px[4 + 3]);
    }

    #[test]
    fn espelhar_na_vertical_traz_a_linha_de_baixo_para_cima() {
        let key = PanCropKey {
            flip_v: true,
            ..PanCropKey::default()
        };
        let f = draw_source(&src(), 4, 4, &key, false);
        assert!(f.px[1][2] < 0.1, "{:?}", f.px[1]);
        assert!(f.px[3 * 4 + 1][2] > 0.9, "{:?}", f.px[3 * 4 + 1]);
    }

    #[test]
    fn proporcao_maior_mostra_mais_altura_da_origem() {
        // ratio 2: o enquadramento cobre o dobro da altura do quadro, então
        // a imagem aparece achatada na vertical e sobra área vazia em cima
        let key = PanCropKey {
            ratio: 2.0,
            ..PanCropKey::default()
        };
        let f = draw_source(&src(), 4, 4, &key, false);
        assert!(
            f.px[0][3] < 0.1,
            "linha 0 fica fora da origem: {:?}",
            f.px[0]
        );
        assert!(f.px[4 * 2 + 2][3] > 0.9);
    }

    #[test]
    fn proporcao_hostil_nao_trava() {
        for r in [f32::NAN, f32::INFINITY, -5.0, 0.0, 1e30] {
            let key = PanCropKey {
                ratio: r,
                ..PanCropKey::default()
            };
            let f = draw_source(&src(), 4, 4, &key, false);
            assert_eq!(f.px.len(), 16);
        }
    }

    #[test]
    fn projeto_antigo_sem_os_campos_novos_abre_igual() {
        let k: PanCropKey =
            serde_json::from_str(r#"{"cx":0.4,"cy":0.6,"size":0.5,"rot":10.0}"#).unwrap();
        assert_eq!(k.ratio, 1.0);
        assert!(!k.flip_h && !k.flip_v);
        assert_eq!(k.size, 0.5);
        assert_eq!(k.smoothness, 0.0);
    }

    #[test]
    fn stretch_to_fill_false_mantem_pixels_nativos_sem_esticar() {
        let mut small = RgbaImage::new(4, 4);
        for px in small.pixels_mut() {
            *px = image::Rgba([255, 0, 0, 255]);
        }
        let f = draw_source_ex(&small, 16, 16, &PanCropKey::default(), true, false);
        // Centro tem vermelho opaco; borda permanece transparente porque não esticou 4x4 para 16x16
        assert!(f.px[8 * 16 + 8][0] > 0.9);
        assert!(f.px[0][3] < 0.05);
    }

    #[test]
    fn sombra_2d_desenha_halo_fora_do_bloco_central() {
        let mut layer = Frame::new(24, 24);
        for y in 8..16 {
            for x in 8..16 {
                layer.px[y * 24 + x] = [1.0, 1.0, 1.0, 1.0];
            }
        }
        let sk = ShadowGlowKey {
            offset_x: 0.12,
            offset_y: 0.12,
            blur: 0.4,
            intensity: 0.9,
            color: [0.0, 0.0, 1.0, 1.0],
        };
        let out = apply_shadow_glow_2d(&layer, &sk);
        // Pixel deslocado fora do quadrado central deve receber alfa azul da sombra
        assert!(out.px[17 * 24 + 17][3] > 0.05);
        assert!(out.px[17 * 24 + 17][2] > 0.02);
        // Centro continua branco opaco na frente da sombra
        assert!(out.px[12 * 24 + 12][0] > 0.95);
    }

    #[test]
    fn ordenacao_z_entre_trilhas_3d_traz_mais_proxima_a_frente() {
        let mut p = Project::new_default();
        p.tracks.clear();
        let imp_r = crate::media::import_generated(GenSpec::SolidColor {
            color: [1.0, 0.0, 0.0, 1.0],
        });
        let imp_b = crate::media::import_generated(GenSpec::SolidColor {
            color: [0.0, 0.0, 1.0, 1.0],
        });
        let media = MediaCache::default();
        media.insert(imp_r.item.id, imp_r.entry);
        media.insert(imp_b.item.id, imp_b.entry);
        p.media.push(imp_r.item.clone());
        p.media.push(imp_b.item.clone());

        // Trilha superior (índice 0) está mais LONGE (Z = -0.3, vermelha)
        let mut t_top = Track::new(TrackKind::Video, "Longe");
        t_top.motion_3d = true;
        t_top.motion.keys[0].value.z = -0.3;
        t_top.events.push(Event::new(
            &imp_r.item,
            Ticks::ZERO,
            Ticks::from_secs_i64(2),
        ));

        // Trilha inferior (índice 1) está mais PERTO (Z = +0.2, azul)
        let mut t_bot = Track::new(TrackKind::Video, "Perto");
        t_bot.motion_3d = true;
        t_bot.motion.keys[0].value.z = 0.2;
        t_bot.events.push(Event::new(
            &imp_b.item,
            Ticks::ZERO,
            Ticks::from_secs_i64(2),
        ));

        p.tracks.push(t_top);
        p.tracks.push(t_bot);

        let frame = render_frame(&p, &media, Ticks::ZERO, 16, 16);
        let center = frame.px[8 * 16 + 8];
        assert!(
            center[2] > 0.9 && center[0] < 0.1,
            "trilha 3D mais próxima deve ficar à frente: {center:?}"
        );
    }

    #[test]
    fn apply_motion_quadro_vazio_e_parametros_hostis_nao_entram_em_panico() {
        let empty = Frame::new(0, 0);
        let hostile = MotionKey {
            x: f32::NAN,
            y: f32::INFINITY,
            z: f32::NEG_INFINITY,
            scale_x: 0.0,
            scale_y: f32::NAN,
            rot: f32::INFINITY,
            orient_z: f32::NAN,
            pivot_x: f32::INFINITY,
            pivot_y: f32::NAN,
            ..MotionKey::default()
        };
        let out_empty = apply_motion(&empty, &hostile);
        assert_eq!(out_empty.w, 0);
        assert_eq!(out_empty.h, 0);

        let small = Frame::filled(8, 8, [0.5, 0.2, 0.8, 1.0]);
        let out_small = apply_motion(&small, &hostile);
        assert_eq!(out_small.px.len(), 64);
    }

    #[test]
    fn crossfade_de_video_aplica_curvas_independentes_e_corte_seco_quando_desativado() {
        let mut p = Project::new_default();
        p.tracks.clear();
        let imp_r = crate::media::import_generated(GenSpec::SolidColor {
            color: [1.0, 0.0, 0.0, 1.0],
        });
        let imp_b = crate::media::import_generated(GenSpec::SolidColor {
            color: [0.0, 0.0, 1.0, 1.0],
        });
        let media = MediaCache::default();
        media.insert(imp_r.item.id, imp_r.entry);
        media.insert(imp_b.item.id, imp_b.entry);
        p.media.push(imp_r.item.clone());
        p.media.push(imp_b.item.clone());

        let mut tr = Track::new(TrackKind::Video, "V1");
        tr.events.push(Event::new(
            &imp_r.item,
            Ticks::ZERO,
            Ticks::from_secs_i64(2),
        ));
        tr.events.push(Event::new(
            &imp_b.item,
            Ticks::from_secs_i64(1),
            Ticks::from_secs_i64(2),
        ));
        p.tracks.push(tr);

        let mid = Ticks::from_millis_i64(1500);

        // Padrão de vídeo (Linear / Linear): 50% vermelho + 50% azul no meio
        let f_lin = render_frame(&p, &media, mid, 8, 8);
        let px_lin = f_lin.px[4 * 8 + 4];
        assert!((px_lin[0] - 0.5).abs() < 0.05 && (px_lin[2] - 0.5).abs() < 0.05);

        // Curvas Slow / Slow mergulham a opacidade no meio (0.125 + 0.125 = 0.25)
        p.tracks[0].events[0].crossfade_out_curve = Some(Curve::Slow);
        p.tracks[0].events[1].crossfade_in_curve = Some(Curve::Slow);
        let f_dip = render_frame(&p, &media, mid, 8, 8);
        let px_dip = f_dip.px[4 * 8 + 4];
        assert!(
            px_dip[0] < 0.20 && px_dip[2] < 0.20,
            "Slow/Slow deve mergulhar no meio: {px_dip:?}"
        );

        // Curvas Fast / Slow mantêm o evento de saída dominante (0.875 vs 0.125)
        p.tracks[0].events[0].crossfade_out_curve = Some(Curve::Fast);
        p.tracks[0].events[1].crossfade_in_curve = Some(Curve::Slow);
        let f_asym = render_frame(&p, &media, mid, 8, 8);
        let px_asym = f_asym.px[4 * 8 + 4];
        assert!(
            px_asym[0] > 0.75 && px_asym[2] < 0.20,
            "Fast/Slow deve manter saída dominante: {px_asym:?}"
        );

        // Crossfade desativado (`no_crossfade_in = true`): corte seco (100% azul, 0% vermelho)
        p.tracks[0].events[1].no_crossfade_in = true;
        let f_cut = render_frame(&p, &media, mid, 8, 8);
        let px_cut = f_cut.px[4 * 8 + 4];
        assert!(
            px_cut[2] > 0.95 && px_cut[0] < 0.05,
            "corte seco deve mostrar só o evento de entrada: {px_cut:?}"
        );
    }

    #[test]
    fn rotacao_de_saida_do_projeto_gira_pixels_corretamente() {
        let mut f = Frame::new(2, 3);
        // Pixel (0, 0) = vermelho, restante preto
        f.px[0] = [1.0, 0.0, 0.0, 1.0];
        let cw = rotate_frame(&f, OutputRotation::Cw90);
        assert_eq!((cw.w, cw.h), (3, 2));
        // (0, 0) em 2x3 -> (2, 0) em 3x2
        assert!(cw.px[2][0] > 0.99);

        let ccw = rotate_frame(&f, OutputRotation::Ccw90);
        assert_eq!((ccw.w, ccw.h), (3, 2));
        // (0, 0) em 2x3 -> (0, 1) em 3x2
        assert!(ccw.px[3][0] > 0.99);

        let r180 = rotate_frame(&f, OutputRotation::Deg180);
        assert_eq!((r180.w, r180.h), (2, 3));
        assert!(r180.px[5][0] > 0.99);
    }

    #[test]
    fn evento_de_ajuste_envelope_velocidade_e_video_bus_track() {
        // 1. Evento de ajuste aplica Invert somente durante seu intervalo [1s, 2s]
        let mut p = Project::new_default();
        p.tracks.clear();
        let m = MediaItem {
            id: new_id(),
            name: "branco".into(),
            source: MediaSource::Generated(GenSpec::SolidColor {
                color: [1.0, 1.0, 1.0, 1.0],
            }),
            duration: Some(Ticks::from_secs_i64(4)),
            has_video: true,
            has_audio: false,
            width: 8,
            height: 8,
            fps: None,
            info: String::new(),
            proxy_path: None,
        };
        let mut t_adj = Track::new(TrackKind::Video, "V1 Ajuste");
        let mut ev_adj =
            Event::new_adjustment("Ajuste", Ticks::from_secs_i64(1), Ticks::from_secs_i64(1));
        ev_adj.fx.push(FxInstance::new(FxKind::Invert));
        t_adj.events.push(ev_adj);

        let mut t_base = Track::new(TrackKind::Video, "V2 Base");
        t_base
            .events
            .push(Event::new(&m, Ticks::ZERO, Ticks::from_secs_i64(4)));
        p.media.push(m.clone());
        p.tracks.push(t_adj);
        p.tracks.push(t_base);

        let media = MediaCache::default();
        let f_before = render_frame(&p, &media, Ticks::from_millis_i64(500), 8, 8);
        let f_during = render_frame(&p, &media, Ticks::from_millis_i64(1500), 8, 8);
        let f_after = render_frame(&p, &media, Ticks::from_millis_i64(2500), 8, 8);
        assert!(f_before.px[0][0] > 0.95);
        assert!(
            f_during.px[0][0] < 0.05,
            "evento de ajuste deve inverter em [1s, 2s]"
        );
        assert!(f_after.px[0][0] > 0.95);

        // 2. Envelope de Velocidade: 0% congela tempo da mídia, 200% dobra
        let mut ev_vel = Event::new(&m, Ticks::ZERO, Ticks::from_secs_i64(4));
        ev_vel.envelopes.push(Envelope {
            kind: EnvKind::Velocity,
            points: vec![
                EnvPoint {
                    t: Ticks::ZERO,
                    v: 2.0,
                    curve: Curve::Hold,
                    smoothness: 0.0,
                },
                EnvPoint {
                    t: Ticks::from_secs_i64(1),
                    v: 0.0,
                    curve: Curve::Hold,
                    smoothness: 0.0,
                },
            ],
            visible: true,
        });
        let mt_1s = ev_vel
            .media_time(Ticks::from_secs_i64(1), Some(Ticks::from_secs_i64(10)))
            .expect("media_time 1s");
        let mt_2s = ev_vel
            .media_time(Ticks::from_secs_i64(2), Some(Ticks::from_secs_i64(10)))
            .expect("media_time 2s");
        assert!(
            mt_1s.abs_diff(Ticks::from_secs_i64(2)) <= Ticks::from_millis_i64(10),
            "200% durante 1s -> 2s de mídia (obtido {:?})",
            mt_1s
        );
        assert!(
            mt_2s.abs_diff(mt_1s) <= Ticks::from_millis_i64(10),
            "0% congela quadro entre 1s e 2s"
        );

        // 3. Video Bus Track (FadeToColor = -1.0 -> preto no Master)
        p.master.video_envelopes.push(Envelope {
            kind: EnvKind::FadeToColor,
            points: vec![EnvPoint {
                t: Ticks::ZERO,
                v: -1.0,
                curve: Curve::Linear,
                smoothness: 0.0,
            }],
            visible: true,
        });
        let f_black = render_frame(&p, &media, Ticks::from_millis_i64(500), 8, 8);
        assert!(
            f_black.px[0][0] < 0.05 && f_black.px[0][1] < 0.05 && f_black.px[0][2] < 0.05,
            "Video Bus FadeToColor -1 deve escurecer saída: {:?}",
            f_black.px[0]
        );
    }
}

#[cfg(test)]
mod flicker_tests {
    use super::*;

    #[test]
    fn linhas_finas_alternadas_viram_cinza_medio() {
        let (w, h) = (4, 6);
        let mut f = Frame::new(w, h);
        for y in 0..h {
            let v = if y % 2 == 0 { 1.0 } else { 0.0 };
            for x in 0..w {
                f.px[y * w + x] = [v, v, v, 1.0];
            }
        }
        reduce_interlace_flicker(&mut f);
        // linhas internas: metade da própria + um quarto de cada vizinha
        for y in 1..h - 1 {
            let p = f.px[y * w];
            assert!((p[0] - 0.5).abs() < 1e-6, "linha {y}: {p:?}");
            assert!((p[3] - 1.0).abs() < 1e-6, "alfa preservado");
        }
    }

    #[test]
    fn imagem_lisa_nao_muda_e_quadros_hostis_nao_travam() {
        let mut f = Frame::new(3, 3);
        f.px.fill([0.2, 0.4, 0.6, 1.0]);
        let before = f.px.clone();
        reduce_interlace_flicker(&mut f);
        assert_eq!(f.px, before);
        let mut tiny = Frame::new(5, 2);
        reduce_interlace_flicker(&mut tiny);
        let mut broken = Frame {
            w: 10,
            h: 10,
            px: vec![[1.0; 4]; 3],
        };
        reduce_interlace_flicker(&mut broken);
        assert_eq!(broken.px.len(), 3);
    }

    #[test]
    fn mascara_aplicar_a_fx_e_varias_mascaras_no_evento() {
        let mut p = Project::new_default();
        p.tracks.clear();
        let m = MediaItem {
            id: new_id(),
            name: "vermelho".into(),
            source: MediaSource::Generated(GenSpec::SolidColor {
                color: [1.0, 0.0, 0.0, 1.0],
            }),
            duration: Some(Ticks::from_secs_i64(4)),
            has_video: true,
            has_audio: false,
            width: 20,
            height: 20,
            fps: None,
            info: String::new(),
            proxy_path: None,
        };
        let mut ev = Event::new(&m, Ticks::ZERO, Ticks::from_secs_i64(4));
        ev.fx.push(FxInstance::new(FxKind::Invert));
        ev.pan_crop_mask_enabled = true;
        // Máscara 1 (positiva): retângulo central [0.2..0.8]
        // Máscara 2 (negativa): buraco interno [0.4..0.6]
        let mut mask = crate::mask::BezierMaskData {
            default_path: crate::mask::MaskPath::rect([0.2, 0.2], [0.8, 0.8]),
            apply_to_fx: true,
            ..crate::mask::BezierMaskData::default()
        };
        mask.add_mask(crate::mask::MaskLayer {
            path: crate::mask::MaskPath::rect([0.4, 0.4], [0.6, 0.6]),
            invert: true,
            ..crate::mask::MaskLayer::empty()
        });
        ev.pan_crop_mask = Some(Box::new(mask));

        let mut tr = Track::new(TrackKind::Video, "V1");
        tr.events.push(ev);
        p.media.push(m);
        p.tracks.push(tr);

        let media = MediaCache::default();
        let f_fx = render_frame(&p, &media, Ticks::from_secs_i64(1), 20, 20);
        // Fora das máscaras (1, 1): vídeo original vermelho preservado (sem recorte de alfa nem Invert)
        let p_out = f_fx.px[20 + 1];
        assert!(
            p_out[0] > 0.95 && p_out[1] < 0.05 && p_out[3] > 0.95,
            "fora da máscara com Aplicar a FX deve manter original: {p_out:?}"
        );
        // Dentro da máscara positiva e fora da negativa (5, 5 -> 0.275): Invert aplicado (ciano)
        let p_ring = f_fx.px[5 * 20 + 5];
        assert!(
            p_ring[0] < 0.05 && p_ring[1] > 0.95 && p_ring[2] > 0.95 && p_ring[3] > 0.95,
            "dentro do anel deve receber Invert: {p_ring:?}"
        );
        // Dentro do buraco negativo (10, 10 -> 0.525): vídeo original vermelho preservado
        let p_hole = f_fx.px[10 * 20 + 10];
        assert!(
            p_hole[0] > 0.95 && p_hole[1] < 0.05 && p_hole[3] > 0.95,
            "buraco negativo não deve receber FX: {p_hole:?}"
        );

        // Com apply_to_fx = false, fora da máscara fica transparente (preto no compositor sobre fundo preto)
        if let Some(md) = p.tracks[0].events[0].pan_crop_mask.as_deref_mut() {
            md.apply_to_fx = false;
        }
        let f_cut = render_frame(&p, &media, Ticks::from_secs_i64(1), 20, 20);
        let p_cut_out = f_cut.px[20 + 1];
        assert!(
            p_cut_out[0] < 0.05 && p_cut_out[1] < 0.05 && p_cut_out[2] < 0.05,
            "sem Aplicar a FX, fora da máscara recorta o evento: {p_cut_out:?}"
        );
    }

    #[test]
    fn media_fx_timecode_e_aplicado_ao_renderizar_evento() {
        let mut p = Project::new_default();
        p.tracks.clear();
        p.settings.width = 160;
        p.settings.height = 90;
        let m = MediaItem {
            id: new_id(),
            name: "preto".into(),
            source: MediaSource::Generated(GenSpec::SolidColor {
                color: [0.0, 0.0, 0.0, 1.0],
            }),
            duration: Some(Ticks::from_secs_i64(5)),
            has_video: true,
            has_audio: false,
            width: 160,
            height: 90,
            fps: None,
            info: String::new(),
            proxy_path: None,
        };
        let mid = m.id;
        let mut tr = Track::new(TrackKind::Video, "V1");
        tr.events
            .push(Event::new(&m, Ticks::ZERO, Ticks::from_secs_i64(5)));
        p.media.push(m);
        p.set_media_fx(mid, vec![FxInstance::new(FxKind::Timecode)]);
        p.tracks.push(tr);

        let cache = MediaCache::default();
        let f0 = render_frame(&p, &cache, Ticks::from_secs_i64(1), 160, 90);
        let f1 = render_frame(&p, &cache, Ticks::from_secs_i64(2), 160, 90);
        let f_bypass = render_frame_with_opts(
            &p,
            &cache,
            Ticks::from_secs_i64(1),
            160,
            90,
            VideoRenderOpts {
                prefer_proxy: false,
                bypass_fx: true,
            },
        );
        let lit = |f: &Frame| {
            f.px.iter()
                .filter(|px| px[0] > 0.5 && px[1] > 0.5 && px[2] > 0.5)
                .count()
        };
        assert!(
            lit(&f0) > 20,
            "Timecode de mídia deve desenhar dígitos visíveis"
        );
        assert_ne!(f0.px, f1.px, "Timecode deve mudar com o tempo da mídia");
        assert_eq!(lit(&f_bypass), 0, "bypass_fx deve ignorar efeitos de mídia");
    }

    #[test]
    fn corner_pin_planar_deforma_evento_no_compositor() {
        let mut p = Project::new_default();
        let m = MediaItem {
            id: new_id(),
            name: "solido".into(),
            source: MediaSource::Generated(GenSpec::SolidColor {
                color: [1.0, 0.2, 0.1, 1.0],
            }),
            duration: Some(Ticks::from_secs_i64(4)),
            has_video: true,
            has_audio: false,
            width: 64,
            height: 48,
            fps: Some(FrameRate::FPS_30),
            info: String::new(),
            proxy_path: None,
        };
        let mut ev = Event::new(&m, Ticks::ZERO, Ticks::from_secs_i64(4));
        ev.resample_mode = VideoResampleMode::OpticalFlow;
        ev.planar_pin = vec![crate::engine::planar_track::PlanarTrackKey {
            t: Ticks::ZERO,
            quad: crate::engine::planar_track::PlanarQuad::default(),
        }];
        let mut tr = Track::new(TrackKind::Video, "V1");
        tr.events.push(ev);
        p.media.push(m);
        p.tracks.push(tr);

        let cache = MediaCache::default();
        let frame = render_frame(&p, &cache, Ticks::from_secs_i64(1), 64, 48);
        assert!(frame.px[24 * 64 + 32][0] > 0.9, "centro do quad preenchido");
        assert!(frame.px[0][0] < 0.05, "canto fora do quad fica preto");
    }

    #[test]
    fn evento_fx_pre_vs_pos_pan_crop_muda_ordem_de_composicao() {
        let make_proj = |pre_pan_crop: bool| {
            let mut p = Project::new_default();
            let m = MediaItem {
                id: new_id(),
                name: "azul".into(),
                source: MediaSource::Generated(GenSpec::SolidColor {
                    color: [0.05, 0.25, 0.85, 1.0],
                }),
                duration: Some(Ticks::from_secs_i64(4)),
                has_video: true,
                has_audio: false,
                width: 64,
                height: 48,
                fps: Some(FrameRate::FPS_30),
                info: String::new(),
                proxy_path: None,
            };
            let mut ev = Event::new(&m, Ticks::ZERO, Ticks::from_secs_i64(4));
            // Zoom 2x centralizado no Pan/Crop: recorta as bordas do quadro de origem.
            if let Some(k) = ev.pan_crop.keys.first_mut() {
                k.value.size = 0.5;
            }
            let mut border = FxInstance::new(FxKind::Border);
            border.pre_pan_crop = pre_pan_crop;
            // Borda vermelha fina (10% da borda): visível na saída se Pós Pan/Crop,
            // recortada pelo zoom 2x se Pré Pan/Crop.
            for (i, v) in [10.0, 1.0, 0.0, 0.0, 0.0].into_iter().enumerate() {
                if let Some(param) = border.params.get_mut(i) {
                    param.value = v;
                }
            }
            ev.fx.push(border);
            let mut tr = Track::new(TrackKind::Video, "V1");
            tr.events.push(ev);
            p.media.push(m);
            p.tracks.push(tr);
            p
        };

        let cache = MediaCache::default();
        let f_post = render_frame(&make_proj(false), &cache, Ticks::from_secs_i64(1), 64, 48);
        let f_pre = render_frame(&make_proj(true), &cache, Ticks::from_secs_i64(1), 64, 48);

        // Pós Pan/Crop: canto (0,0) recebe a borda vermelha
        assert!(
            f_post.px[0][0] > 0.8 && f_post.px[0][2] < 0.2,
            "Pós Pan/Crop deve desenhar borda no quadro final"
        );
        // Pré Pan/Crop: borda de 10% no quadro de origem é removida pelo zoom 2x central
        assert!(
            f_pre.px[0][2] > 0.7 && f_pre.px[0][0] < 0.2,
            "Pré Pan/Crop deve aplicar borda antes do recorte de zoom do Pan/Crop"
        );
    }
}
