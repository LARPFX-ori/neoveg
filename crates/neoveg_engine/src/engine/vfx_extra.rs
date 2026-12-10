//! Efeitos de vídeo nativos complementares (cor, desfoque, distorção, luz,
//! estilo e composição), escritos do zero a partir do comportamento descrito
//! nos manuais públicos do VEGAS Pro (capítulo de plug-ins de vídeo).
//!
//! Todos operam em RGBA pré-multiplicado e toleram quadros vazios e
//! parâmetros extremos sem entrar em pânico (§0).

use rayon::prelude::*;

use super::vfx::{gaussian, hash, map_color, mix3, saturate};
use super::{luma, smoothstep, Frame};
use crate::model::{FrameRate, FxKind, Ticks};
use neoveg_common::time::{format_ticks, TimeFormat};

/// Valor do parâmetro `i` (os valores já vêm limitados pela especificação).
#[inline]
fn g(v: &[f32], i: usize, d: f32) -> f32 {
    v.get(i).copied().filter(|x| x.is_finite()).unwrap_or(d)
}

/// Reamostra o quadro: para cada pixel de saída, `map(x, y)` devolve a
/// coordenada de origem em pixels (centro em +0,5) ou `None` (transparente).
fn remap<F>(f: &mut Frame, map: F)
where
    F: Fn(f32, f32) -> Option<(f32, f32)> + Sync,
{
    let w = f.w;
    if w == 0 || f.h == 0 {
        return;
    }
    let src = f.clone();
    f.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, p) in row.iter_mut().enumerate() {
            *p = match map(x as f32 + 0.5, y as f32 + 0.5) {
                Some((sx, sy)) if sx.is_finite() && sy.is_finite() => src.sample(sx, sy),
                _ => [0.0; 4],
            };
        }
    });
}

/// Ruído determinístico em [0, 1) por pixel e semente.
#[inline]
fn noise01(x: usize, y: usize, seed: u32, salt: u32) -> f32 {
    let h = hash(
        (x as u32).wrapping_mul(7919)
            ^ (y as u32).wrapping_mul(104_729)
            ^ seed.wrapping_mul(1_299_709)
            ^ salt.wrapping_mul(2_654_435_761),
    );
    (h & 0x00ff_ffff) as f32 / 16_777_216.0
}

fn seed_of(t: Ticks) -> u32 {
    t.div_i64(crate::time::TICKS_PER_MS).0 as u32
}

/// Filtro de vizinhança quadrada (mediana, mínimo ou máximo) por canal.
fn rank_filter(f: &mut Frame, r: usize, mode: Rank) {
    let (w, h) = (f.w, f.h);
    if w == 0 || h == 0 || r == 0 {
        return;
    }
    let src = f.clone();
    f.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let mut win: Vec<[f32; 4]> = Vec::with_capacity((2 * r + 1) * (2 * r + 1));
        for (x, p) in row.iter_mut().enumerate() {
            win.clear();
            for dy in -(r as isize)..=(r as isize) {
                for dx in -(r as isize)..=(r as isize) {
                    win.push(src.get_clamped(x as isize + dx, y as isize + dy));
                }
            }
            let mut o = [0.0f32; 4];
            for (k, ok) in o.iter_mut().enumerate() {
                *ok = match mode {
                    Rank::Min => win.iter().map(|q| q[k]).fold(f32::INFINITY, f32::min),
                    Rank::Max => win.iter().map(|q| q[k]).fold(f32::NEG_INFINITY, f32::max),
                    Rank::Median => {
                        let mut c: Vec<f32> = win.iter().map(|q| q[k]).collect();
                        c.sort_by(|a, b| a.total_cmp(b));
                        c.get(c.len() / 2).copied().unwrap_or(0.0)
                    }
                };
            }
            *p = o;
        }
    });
}

#[derive(Clone, Copy)]
enum Rank {
    Min,
    Max,
    Median,
}

/// Desfoque direcional: média de `n` amostras ao longo de `(dx, dy)` por passo.
fn directional_blur<F>(f: &mut Frame, steps: usize, offset: F)
where
    F: Fn(f32, f32, f32) -> (f32, f32) + Sync,
{
    let w = f.w;
    if w == 0 || f.h == 0 || steps < 2 {
        return;
    }
    let src = f.clone();
    let n = steps as f32;
    f.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, p) in row.iter_mut().enumerate() {
            let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
            let mut acc = [0.0f32; 4];
            for i in 0..steps {
                let s = i as f32 / (n - 1.0) - 0.5;
                let (sx, sy) = offset(cx, cy, s);
                let q = src.sample(sx.clamp(0.0, src.w as f32), sy.clamp(0.0, src.h as f32));
                for k in 0..4 {
                    acc[k] += q[k];
                }
            }
            for k in 0..4 {
                p[k] = acc[k] / n;
            }
        }
    });
}

/// Distorção radial dentro de um círculo de raio `rad` (fração da metade
/// da menor dimensão) centrado no quadro; `warp(d)` devolve a nova distância
/// normalizada de origem (0..1) e `rot(d)` uma rotação em radianos.
fn radial_warp<W, R>(f: &mut Frame, rad: f32, warp: W, rot: R)
where
    W: Fn(f32) -> f32 + Sync,
    R: Fn(f32) -> f32 + Sync,
{
    let (w, h) = (f.w as f32, f.h as f32);
    let (cx, cy) = (w * 0.5, h * 0.5);
    let radius = (w.min(h) * 0.5 * rad).max(1.0);
    remap(f, |x, y| {
        let (dx, dy) = (x - cx, y - cy);
        let d = (dx * dx + dy * dy).sqrt() / radius;
        if d >= 1.0 || d <= 1e-6 {
            return Some((x, y));
        }
        let nd = warp(d);
        let a = rot(d);
        let (s, c) = a.sin_cos();
        let k = nd / d;
        let (ux, uy) = (dx * k, dy * k);
        Some((cx + ux * c - uy * s, cy + ux * s + uy * c))
    });
}

/// Aplica um dos efeitos complementares (usa 30 qps quando a taxa não é informada).
#[cfg(test)]
pub(crate) fn apply(kind: FxKind, v: &[f32], f: &mut Frame, t: Ticks) -> bool {
    apply_with_fps(kind, v, f, t, FrameRate::FPS_30)
}

/// Aplica um dos efeitos complementares com taxa de quadros explícita. Devolve
/// `false` se `kind` não for um deles (o chamador ignora).
pub(crate) fn apply_with_fps(
    kind: FxKind,
    v: &[f32],
    f: &mut Frame,
    t: Ticks,
    fps: FrameRate,
) -> bool {
    let (w, h) = (f.w, f.h);
    if w == 0 || h == 0 {
        return is_extra(kind);
    }
    let (wf, hf) = (w as f32, h as f32);
    match kind {
        // ---------------------------------------------------------------- cor
        FxKind::WhiteBalance => {
            let neutral = [g(v, 0, 1.0), g(v, 1, 1.0), g(v, 2, 1.0)];
            let a = g(v, 3, 1.0);
            let l = luma(neutral).max(1e-3);
            let gain = [
                l / neutral[0].max(1e-3),
                l / neutral[1].max(1e-3),
                l / neutral[2].max(1e-3),
            ];
            let mut gp = [[0.0f32; 4]; 16];
            gp[1] = [gain[0], gain[1], gain[2], a];
            if super::gpu::try_color_op(f, 9, gp, None) {
                return true;
            }
            map_color(f, |x| {
                let c = [x[0] * gain[0], x[1] * gain[1], x[2] * gain[2]];
                mix3(x, c, a)
            });
        }
        FxKind::ColorBalance => {
            let (cr, mg, yb) = (g(v, 0, 0.0), g(v, 1, 0.0), g(v, 2, 0.0));
            let keep = g(v, 3, 1.0) > 0.5;
            let mut gp = [[0.0f32; 4]; 16];
            gp[1] = [
                cr * 0.25,
                mg * 0.25,
                yb * 0.25,
                if keep { 1.0 } else { 0.0 },
            ];
            if super::gpu::try_color_op(f, 10, gp, None) {
                return true;
            }
            map_color(f, |x| {
                let mut c = [x[0] + cr * 0.25, x[1] + mg * 0.25, x[2] + yb * 0.25];
                if keep {
                    let d = luma(x) - luma(c);
                    c = [c[0] + d, c[1] + d, c[2] + d];
                }
                c
            });
        }
        FxKind::SaturationAdjust => {
            let (all, lo, hi) = (g(v, 0, 1.0), g(v, 1, 1.0), g(v, 2, 1.0));
            let mut gp = [[0.0f32; 4]; 16];
            gp[1] = [all, lo, hi, 0.0];
            if super::gpu::try_color_op(f, 11, gp, None) {
                return true;
            }
            map_color(f, |x| {
                let l = luma(x).clamp(0.0, 1.0);
                let s = all * (lo + (hi - lo) * smoothstep(0.0, 1.0, l));
                saturate(x, s)
            });
        }
        FxKind::ChannelBlend => {
            let m = [
                [g(v, 0, 1.0), g(v, 1, 0.0), g(v, 2, 0.0)],
                [g(v, 3, 0.0), g(v, 4, 1.0), g(v, 5, 0.0)],
                [g(v, 6, 0.0), g(v, 7, 0.0), g(v, 8, 1.0)],
            ];
            let mut gp = [[0.0f32; 4]; 16];
            gp[1] = [m[0][0], m[0][1], m[0][2], 0.0];
            gp[2] = [m[1][0], m[1][1], m[1][2], 0.0];
            gp[3] = [m[2][0], m[2][1], m[2][2], 0.0];
            if super::gpu::try_color_op(f, 12, gp, None) {
                return true;
            }
            map_color(f, |x| {
                [
                    m[0][0] * x[0] + m[0][1] * x[1] + m[0][2] * x[2],
                    m[1][0] * x[0] + m[1][1] * x[1] + m[1][2] * x[2],
                    m[2][0] * x[0] + m[2][1] * x[1] + m[2][2] * x[2],
                ]
            });
        }
        FxKind::GradientMap => {
            let dark = [g(v, 0, 0.0), g(v, 1, 0.0), g(v, 2, 0.3)];
            let light = [g(v, 3, 1.0), g(v, 4, 0.9), g(v, 5, 0.6)];
            let a = g(v, 6, 1.0);
            let mut gp = [[0.0f32; 4]; 16];
            gp[1] = [dark[0], dark[1], dark[2], 0.0];
            gp[2] = [light[0], light[1], light[2], 0.0];
            gp[3] = [a, 0.0, 0.0, 0.0];
            if super::gpu::try_color_op(f, 13, gp, None) {
                return true;
            }
            map_color(f, |x| {
                let l = luma(x).clamp(0.0, 1.0);
                mix3(x, mix3(dark, light, l), a)
            });
        }
        FxKind::Threshold => {
            let (thr, soft) = (g(v, 0, 0.5), g(v, 1, 0.02));
            let mut gp = [[0.0f32; 4]; 16];
            gp[1] = [thr, soft, 0.0, 0.0];
            if super::gpu::try_color_op(f, 14, gp, None) {
                return true;
            }
            map_color(f, |x| {
                let k = smoothstep(thr - soft, thr + soft, luma(x));
                [k; 3]
            });
        }
        // ------------------------------------------------- desfoque/nitidez
        FxKind::UnsharpMask => {
            let (amt, rad, thr) = (g(v, 0, 1.0), g(v, 1, 0.5), g(v, 2, 0.0));
            let r = (rad / 100.0 * hf).max(0.5);
            let mut blur = f.clone();
            gaussian(&mut blur, r, r);
            if super::gpu::try_fx_combine(f, &blur, 10, [amt, thr, 0.0, 0.0]) {
                return true;
            }
            f.px.par_iter_mut()
                .zip(blur.px.par_iter())
                .for_each(|(p, b)| {
                    for k in 0..3 {
                        let d = p[k] - b[k];
                        if d.abs() >= thr * p[3] {
                            p[k] = crate::util::clampf(p[k] + amt * d, 0.0, p[3]);
                        }
                    }
                });
        }
        FxKind::LinearBlur => {
            let dist = g(v, 0, 2.0) / 100.0 * hf;
            let (s, c) = g(v, 1, 0.0).to_radians().sin_cos();
            let steps = (dist.round() as usize).clamp(2, 64);
            if dist >= 0.5 {
                directional_blur(f, steps, |x, y, k| (x + c * dist * k, y + s * dist * k));
            }
        }
        FxKind::RadialBlur => {
            let amt = g(v, 0, 0.2);
            let (cx, cy) = (g(v, 1, 0.5) * wf, g(v, 2, 0.5) * hf);
            let steps = ((amt * wf.max(hf) * 0.25).round() as usize).clamp(2, 48);
            if amt > 1e-3 {
                directional_blur(f, steps, |x, y, k| {
                    let s = 1.0 + amt * k;
                    (cx + (x - cx) * s, cy + (y - cy) * s)
                });
            }
        }
        FxKind::Median => {
            let r = g(v, 0, 1.0).round().clamp(1.0, 5.0) as usize;
            rank_filter(f, r, Rank::Median);
        }
        FxKind::MinMax => {
            let mode = if g(v, 0, 0.0) > 0.5 {
                Rank::Max
            } else {
                Rank::Min
            };
            let r = g(v, 1, 2.0).round().clamp(1.0, 10.0) as usize;
            rank_filter(f, r, mode);
        }
        // -------------------------------------------------------- distorção
        FxKind::Wave => {
            let amp = g(v, 0, 2.0) / 100.0 * hf;
            let len = (g(v, 1, 20.0) / 100.0 * hf).max(1.0);
            let ph = g(v, 2, 0.0).to_radians();
            let horiz = g(v, 3, 1.0) > 0.5;
            let tau = std::f32::consts::TAU;
            remap(f, |x, y| {
                if horiz {
                    Some((x + amp * (y / len * tau + ph).sin(), y))
                } else {
                    Some((x, y + amp * (x / len * tau + ph).sin()))
                }
            });
        }
        FxKind::Swirl => {
            let ang = g(v, 0, 180.0).to_radians();
            let rad = g(v, 1, 0.5);
            radial_warp(f, rad, |d| d, |d| ang * (1.0 - d) * (1.0 - d));
        }
        FxKind::Spherize => {
            let amt = g(v, 0, 0.5);
            let rad = g(v, 1, 0.5);
            radial_warp(
                f,
                rad,
                |d| {
                    // esfera: a origem se aproxima do centro (lupa) quando amt > 0
                    let bulge = (d * std::f32::consts::FRAC_PI_2).sin();
                    let pinch = d * d;
                    if amt >= 0.0 {
                        d + (pinch - d) * amt
                    } else {
                        d + (bulge - d) * -amt
                    }
                },
                |_| 0.0,
            );
        }
        FxKind::PinchPunch => {
            let amt = g(v, 0, 0.5);
            let rad = g(v, 1, 0.5);
            let e = 2f32.powf(amt * 1.5);
            radial_warp(f, rad, |d| d.powf(1.0 / e), |_| 0.0);
        }
        FxKind::OffsetWrap => {
            let (ox, oy) = (g(v, 0, 0.0) / 100.0 * wf, g(v, 1, 0.0) / 100.0 * hf);
            let wrap = g(v, 2, 1.0) > 0.5;
            remap(f, |x, y| {
                let (sx, sy) = (x - ox, y - oy);
                if wrap {
                    Some((sx.rem_euclid(wf), sy.rem_euclid(hf)))
                } else if (0.0..wf).contains(&sx) && (0.0..hf).contains(&sy) {
                    Some((sx, sy))
                } else {
                    None
                }
            });
        }
        // ------------------------------------------------------------- luz
        FxKind::LensFlare => {
            let (px, py) = (g(v, 0, 0.3) * wf, g(v, 1, 0.3) * hf);
            let inten = g(v, 2, 1.0);
            let size = g(v, 3, 0.2) * wf.min(hf);
            let (cx, cy) = (wf * 0.5, hf * 0.5);
            // halos ao longo da linha fonte → centro → lado oposto
            let ghosts: [(f32, f32, [f32; 3]); 4] = [
                (0.5, 0.25, [0.9, 0.6, 0.3]),
                (1.2, 0.15, [0.3, 0.8, 0.5]),
                (1.6, 0.35, [0.4, 0.5, 1.0]),
                (2.0, 0.1, [1.0, 0.4, 0.7]),
            ];
            f.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
                let fy = y as f32 + 0.5;
                for (x, p) in row.iter_mut().enumerate() {
                    let fx = x as f32 + 0.5;
                    let d = ((fx - px).powi(2) + (fy - py).powi(2)).sqrt() / size.max(1.0);
                    let core = (-d * d * 4.0).exp() + 0.25 * (-d * 0.8).exp();
                    let mut add = [core; 3];
                    for (pos, r, col) in ghosts {
                        let gx = px + (cx - px) * pos;
                        let gy = py + (cy - py) * pos;
                        let gd =
                            ((fx - gx).powi(2) + (fy - gy).powi(2)).sqrt() / (size * r).max(1.0);
                        let ring = (1.0 - smoothstep(0.7, 1.0, gd)) * 0.18;
                        for k in 0..3 {
                            add[k] += ring * col[k];
                        }
                    }
                    for k in 0..3 {
                        p[k] = (p[k] + add[k] * inten).min(1.0);
                    }
                    p[3] = p[3].max(p[0]).max(p[1]).max(p[2]);
                }
            });
        }
        FxKind::LightRays => {
            let (cx, cy) = (g(v, 0, 0.5) * wf, g(v, 1, 0.5) * hf);
            let len = g(v, 2, 0.4);
            let inten = g(v, 3, 0.8);
            let thr = g(v, 4, 0.6);
            let mut bright = f.clone();
            bright.px.par_iter_mut().for_each(|p| {
                let a = p[3].max(1e-6);
                let k = smoothstep(
                    thr,
                    (thr + 0.1).min(1.0),
                    luma([p[0] / a, p[1] / a, p[2] / a]),
                );
                for c in p.iter_mut() {
                    *c *= k;
                }
            });
            let steps = ((len * 40.0).round() as usize).clamp(2, 40);
            if len > 1e-3 {
                // raios saindo do centro: média das amostras em direção a ele
                directional_blur(&mut bright, steps, |x, y, k| {
                    let s = 1.0 - len * (k + 0.5);
                    (cx + (x - cx) * s, cy + (y - cy) * s)
                });
            }
            f.px.par_iter_mut()
                .zip(bright.px.par_iter())
                .for_each(|(p, b)| {
                    for k in 0..3 {
                        p[k] = (p[k] + b[k] * inten * 1.5).min(1.0);
                    }
                    p[3] = p[3].max(p[0]).max(p[1]).max(p[2]);
                });
        }
        // ---------------------------------------------------------- estilo
        FxKind::AddNoise => {
            let amt = g(v, 0, 0.2);
            let mono = g(v, 1, 0.0) > 0.5;
            let seed = if g(v, 2, 1.0) > 0.5 { seed_of(t) } else { 0 };
            f.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
                for (x, p) in row.iter_mut().enumerate() {
                    // soma de 2 uniformes ≈ distribuição triangular (mais natural)
                    let n = |s: u32| {
                        noise01(x, y, seed, s) + noise01(x, y, seed, s.wrapping_add(97)) - 1.0
                    };
                    let (a, b, c) = if mono {
                        let m = n(1);
                        (m, m, m)
                    } else {
                        (n(1), n(2), n(3))
                    };
                    for (k, d) in [a, b, c].into_iter().enumerate() {
                        p[k] = crate::util::clampf(p[k] + d * amt * p[3], 0.0, p[3]);
                    }
                }
            });
        }
        FxKind::TvSimulator => {
            let (lines, noise, shift, vig) =
                (g(v, 0, 0.5), g(v, 1, 0.1), g(v, 2, 0.2), g(v, 3, 0.3));
            let seed = seed_of(t);
            let dx = shift / 100.0 * wf;
            let src = f.clone();
            f.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
                let fy = y as f32 + 0.5;
                let scan = 1.0 - lines * 0.5 * (1.0 + (fy * std::f32::consts::PI).cos()) * 0.5;
                let ny = fy / hf - 0.5;
                for (x, p) in row.iter_mut().enumerate() {
                    let fx = x as f32 + 0.5;
                    let r = src.sample((fx + dx).min(wf), fy);
                    let gch = src.sample(fx, fy);
                    let b = src.sample((fx - dx).max(0.0), fy);
                    let nx = fx / wf - 0.5;
                    let vg = 1.0 - vig * smoothstep(0.3, 0.75, (nx * nx + ny * ny).sqrt());
                    let nz = (noise01(x, y, seed, 5) - 0.5) * noise;
                    let a = gch[3].max(r[3]).max(b[3]);
                    let k = scan * vg;
                    p[0] = crate::util::clampf(r[0] * k + nz * a, 0.0, a);
                    p[1] = crate::util::clampf(gch[1] * k + nz * a, 0.0, a);
                    p[2] = crate::util::clampf(b[2] * k + nz * a, 0.0, a);
                    p[3] = a;
                }
            });
        }
        FxKind::FilmEffects => {
            let (age, scratch, flicker, dust) =
                (g(v, 0, 0.5), g(v, 1, 0.3), g(v, 2, 0.2), g(v, 3, 0.2));
            let seed = seed_of(t) / 40; // muda ~25 vezes por segundo
            let fl = 1.0 + (noise01(0, 0, seed, 11) - 0.5) * flicker * 0.6;
            // até 3 arranhões verticais por quadro
            let cols: Vec<f32> = (0..3u32)
                .filter(|i| noise01(0, 0, seed, 20 + i) < scratch)
                .map(|i| noise01(1, 0, seed, 30 + i) * wf)
                .collect();
            f.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
                for (x, p) in row.iter_mut().enumerate() {
                    let a = p[3];
                    if a <= 1e-6 {
                        continue;
                    }
                    let inv = 1.0 / a;
                    let c = [p[0] * inv, p[1] * inv, p[2] * inv];
                    let sep = [
                        0.393 * c[0] + 0.769 * c[1] + 0.189 * c[2],
                        0.349 * c[0] + 0.686 * c[1] + 0.168 * c[2],
                        0.272 * c[0] + 0.534 * c[1] + 0.131 * c[2],
                    ];
                    let mut o = mix3(c, sep, age);
                    for k in o.iter_mut() {
                        *k *= fl;
                    }
                    let fx = x as f32 + 0.5;
                    if cols.iter().any(|cx| (fx - cx).abs() < 0.8) {
                        o = mix3(o, [0.9; 3], 0.6);
                    }
                    if noise01(x / 2, y / 2, seed, 40) < dust * 0.004 {
                        o = [0.05; 3];
                    }
                    for k in 0..3 {
                        p[k] = o[k].clamp(0.0, 1.0) * a;
                    }
                }
            });
        }
        FxKind::Newsprint => {
            let cell = (g(v, 0, 1.0) / 100.0 * hf).max(2.0);
            let (s, c) = g(v, 1, 45.0).to_radians().sin_cos();
            let color = g(v, 2, 0.0) > 0.5;
            map_frame_xy(f, |x, y, col| {
                // coordenadas na grade girada
                let (u, w2) = ((x * c + y * s) / cell, (-x * s + y * c) / cell);
                let (fu, fw) = (u - u.floor() - 0.5, w2 - w2.floor() - 0.5);
                let d = (fu * fu + fw * fw).sqrt() * std::f32::consts::SQRT_2;
                let dot = |ink: f32| 1.0 - smoothstep(ink - 0.08, ink + 0.08, d);
                if color {
                    [
                        1.0 - dot((1.0 - col[0]).sqrt()),
                        1.0 - dot((1.0 - col[1]).sqrt()),
                        1.0 - dot((1.0 - col[2]).sqrt()),
                    ]
                } else {
                    let k = 1.0 - dot((1.0 - luma(col)).clamp(0.0, 1.0).sqrt());
                    [k; 3]
                }
            });
        }
        // ------------------------------------------------------- composição
        FxKind::Border => {
            let th = g(v, 0, 3.0) / 100.0 * hf;
            let col = [g(v, 1, 1.0), g(v, 2, 1.0), g(v, 3, 1.0)];
            let soft = (g(v, 4, 0.0) / 100.0 * hf).max(1e-3);
            f.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
                let fy = y as f32 + 0.5;
                for (x, p) in row.iter_mut().enumerate() {
                    let fx = x as f32 + 0.5;
                    let edge = fx.min(wf - fx).min(fy).min(hf - fy);
                    let k = 1.0 - smoothstep(th, th + soft, edge);
                    if k > 0.0 {
                        for i in 0..3 {
                            p[i] = p[i] * (1.0 - k) + col[i] * k;
                        }
                        p[3] = p[3] * (1.0 - k) + k;
                    }
                }
            });
        }
        FxKind::BlackBarFill => {
            let blur = g(v, 0, 3.0) / 100.0 * hf;
            let dim = g(v, 1, 0.8);
            let thr = g(v, 2, 0.03);
            let Some((x0, y0, x1, y1)) = content_box(f, thr) else {
                return true;
            };
            let (bw, bh) = ((x1 - x0) as f32, (y1 - y0) as f32);
            if bw >= wf - 0.5 && bh >= hf - 0.5 {
                return true;
            }
            // fundo: o conteúdo ampliado para cobrir o quadro, desfocado e escurecido
            let s = (wf / bw).max(hf / bh);
            let (ccx, ccy) = ((x0 + x1) as f32 * 0.5, (y0 + y1) as f32 * 0.5);
            let mut bg = f.clone();
            remap(&mut bg, |x, y| {
                Some((
                    (ccx + (x - wf * 0.5) / s).clamp(x0 as f32, x1 as f32),
                    (ccy + (y - hf * 0.5) / s).clamp(y0 as f32, y1 as f32),
                ))
            });
            gaussian(&mut bg, blur, blur);
            let src = f.clone();
            f.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
                for (x, p) in row.iter_mut().enumerate() {
                    let inside = (x0..x1).contains(&x) && (y0..y1).contains(&y);
                    let b = bg.px.get(y * w + x).copied().unwrap_or([0.0; 4]);
                    let s = src.px.get(y * w + x).copied().unwrap_or([0.0; 4]);
                    *p = if inside {
                        s
                    } else {
                        [b[0] * dim, b[1] * dim, b[2] * dim, b[3]]
                    };
                }
            });
        }
        FxKind::PictureInPicture => {
            let (px, py) = (g(v, 0, 0.75) * wf, g(v, 1, 0.75) * hf);
            let sc = g(v, 2, 0.35).max(0.01);
            let (rs, rc) = g(v, 3, 0.0).to_radians().sin_cos();
            let border = g(v, 4, 0.5) / 100.0 * hf;
            let opacity = (g(v, 5, 100.0) / 100.0).clamp(0.0, 1.0);
            // largura e altura esticam a caixa sem mudar a outra medida (VEGAS Pro 21)
            let scx = sc * (g(v, 6, 100.0) / 100.0).clamp(0.1, 4.0);
            let scy = sc * (g(v, 7, 100.0) / 100.0).clamp(0.1, 4.0);
            let (hw, hh) = (wf * scx * 0.5, hf * scy * 0.5);
            match g(v, 8, 0.0).round() as i32 {
                // livre: os cantos da caixa girada, cada um com o seu deslocamento
                2 => {
                    let corner = |sx: f32, sy: f32, i: usize| {
                        let (lx, ly) = (sx * hw, sy * hh);
                        [
                            px + lx * rc - ly * rs + g(v, 10 + 2 * i, 0.0) * wf,
                            py + lx * rs + ly * rc + g(v, 11 + 2 * i, 0.0) * hf,
                        ]
                    };
                    let quad = [
                        corner(-1.0, -1.0, 0),
                        corner(1.0, -1.0, 1),
                        corner(1.0, 1.0, 2),
                        corner(-1.0, 1.0, 3),
                    ];
                    remap_quad(f, quad, opacity);
                }
                // paralelogramo: os lados verticais deslizam com o cisalhamento
                mode => {
                    let shear = if mode == 1 {
                        g(v, 9, 0.0).clamp(-1.0, 1.0)
                    } else {
                        0.0
                    };
                    remap_with_border(f, border, opacity, |x, y| {
                        let (dx, dy) = (x - px, y - py);
                        let (lx, ly) = (dx * rc + dy * rs, -dx * rs + dy * rc);
                        (lx - shear * ly, ly, hw, hh, scx, scy)
                    });
                }
            }
        }
        FxKind::Crop => {
            let frac = |i: usize| (g(v, i, 0.0) / 100.0).clamp(0.0, 1.0);
            let (x0, y0) = (frac(0) * wf, frac(1) * hf);
            let (x1, y1) = ((1.0 - frac(2)) * wf, (1.0 - frac(3)) * hf);
            if x1 - x0 < 0.5 || y1 - y0 < 0.5 {
                // recorte que some com o quadro inteiro
                f.px.fill([0.0; 4]);
            } else {
                let (sx, sy) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
                let (cx, cy) = (sx + g(v, 4, 0.0) * wf, sy + g(v, 5, 0.0) * hf);
                let (rs, rc) = g(v, 6, 0.0).to_radians().sin_cos();
                remap(f, |x, y| {
                    let (dx, dy) = (x - cx, y - cy);
                    let (px, py) = (sx + dx * rc + dy * rs, sy - dx * rs + dy * rc);
                    (px >= x0 && px <= x1 && py >= y0 && py <= y1).then_some((px, py))
                });
                let op = (g(v, 7, 100.0) / 100.0).clamp(0.0, 1.0);
                if op < 1.0 {
                    for p in f.px.iter_mut() {
                        *p = p.map(|c| c * op);
                    }
                }
            }
        }
        FxKind::CookieCutter => {
            let shape = g(v, 0, 0.0).round() as i32;
            let size = g(v, 1, 0.5);
            let (cx, cy) = (g(v, 2, 0.5) * wf, g(v, 3, 0.5) * hf);
            let soft = g(v, 4, 0.01).max(1e-3);
            let inv = g(v, 5, 0.0) > 0.5;
            let r = (hf * 0.5 * size).max(1.0);
            f.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
                let ny = (y as f32 + 0.5 - cy) / r;
                for (x, p) in row.iter_mut().enumerate() {
                    let nx = (x as f32 + 0.5 - cx) / r;
                    // distância normalizada à borda da forma (1 = borda)
                    let d = match shape {
                        1 => nx.abs().max(ny.abs()),
                        2 => nx.abs() + ny.abs(),
                        3 => {
                            let a = ny.atan2(nx);
                            let k = 0.55 + 0.45 * (2.5 * a).cos().abs().powf(3.0);
                            (nx * nx + ny * ny).sqrt() / k
                        }
                        _ => (nx * nx + ny * ny).sqrt(),
                    };
                    let mut k = 1.0 - smoothstep(1.0 - soft, 1.0 + soft, d);
                    if inv {
                        k = 1.0 - k;
                    }
                    for c in p.iter_mut() {
                        *c *= k;
                    }
                }
            });
        }
        FxKind::ColorCorrectorSecondary => {
            let target_h = g(v, 0, 0.0).rem_euclid(360.0) / 360.0;
            let width_h = (g(v, 1, 45.0).clamp(5.0, 180.0)) / 360.0;
            let shift_h = g(v, 2, 0.0).clamp(-180.0, 180.0) / 360.0;
            let sat_m = g(v, 3, 1.0).clamp(0.0, 3.0);
            let gain_m = g(v, 4, 1.0).clamp(0.0, 2.0);
            let inv = g(v, 5, 0.0) > 0.5;
            map_color(f, |c| {
                let (h, s, l) = rgb_to_hsl_local(c);
                let mut dist = (h - target_h).abs();
                if dist > 0.5 {
                    dist = 1.0 - dist;
                }
                let mut mask =
                    (1.0 - smoothstep(width_h * 0.4, width_h, dist)) * smoothstep(0.04, 0.14, s);
                if inv {
                    mask = 1.0 - mask;
                }
                if mask <= 1e-4 {
                    return c;
                }
                let nh = (h + shift_h).rem_euclid(1.0);
                let ns = (s * sat_m).clamp(0.0, 1.0);
                let nl = (l * gain_m).clamp(0.0, 1.0);
                let out_c = hsl_to_rgb_local(nh, ns, nl);
                mix3(c, out_c, mask)
            });
        }
        FxKind::LensCorrection => {
            let k1 = g(v, 0, 0.0).clamp(-1.0, 1.0);
            let k2 = g(v, 1, 0.0).clamp(-1.0, 1.0);
            let zoom = g(v, 2, 1.0).clamp(0.5, 2.0);
            let cx = g(v, 3, 0.5) * wf;
            let cy = g(v, 4, 0.5) * hf;
            let norm = (wf.hypot(hf) * 0.5).max(1.0);
            remap(f, |x, y| {
                let dx = (x - cx) / (norm * zoom);
                let dy = (y - cy) / (norm * zoom);
                let r2 = dx * dx + dy * dy;
                let factor = 1.0 + k1 * r2 + k2 * r2 * r2;
                let sx = cx + dx * factor * norm;
                let sy = cy + dy * factor * norm;
                if sx >= 0.0 && sy >= 0.0 && sx < wf && sy < hf {
                    Some((sx, sy))
                } else {
                    None
                }
            });
        }
        FxKind::BumpMap => {
            let height = g(v, 0, 1.5).clamp(0.0, 5.0);
            let ang = g(v, 1, 45.0).to_radians();
            let ambient = g(v, 2, 0.5).clamp(0.0, 1.0);
            let mix = g(v, 3, 0.6).clamp(0.0, 1.0);
            let (lx, ly) = (ang.cos(), ang.sin());
            let src = f.clone();
            f.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
                for (x, p) in row.iter_mut().enumerate() {
                    let a = p[3];
                    if a <= 1e-6 {
                        continue;
                    }
                    let lum_at = |dx: isize, dy: isize| {
                        let q = src.get_clamped(x as isize + dx, y as isize + dy);
                        let qa = q[3].max(1e-6);
                        luma([q[0] / qa, q[1] / qa, q[2] / qa])
                    };
                    let gx = (lum_at(1, 0) - lum_at(-1, 0)) * height * 2.0;
                    let gy = (lum_at(0, 1) - lum_at(0, -1)) * height * 2.0;
                    let nz = 1.0_f32;
                    let inv_len = 1.0 / (gx * gx + gy * gy + nz * nz).sqrt();
                    let dot = ((-gx * lx - gy * ly + nz * 0.7) * inv_len).clamp(0.0, 1.5);
                    let light = (ambient + (1.0 - ambient) * dot).clamp(0.0, 1.8);
                    let inv = 1.0 / a;
                    let base = [p[0] * inv, p[1] * inv, p[2] * inv];
                    let lit = [
                        (base[0] * light).clamp(0.0, 1.0),
                        (base[1] * light).clamp(0.0, 1.0),
                        (base[2] * light).clamp(0.0, 1.0),
                    ];
                    let out_c = mix3(base, lit, mix);
                    p[0] = out_c[0].clamp(0.0, 1.0) * a;
                    p[1] = out_c[1].clamp(0.0, 1.0) * a;
                    p[2] = out_c[2].clamp(0.0, 1.0) * a;
                }
            });
        }
        FxKind::ConvolutionKernel => {
            let preset = g(v, 0, 0.0).round() as i32;
            let strength = g(v, 1, 1.0).clamp(0.0, 2.0);
            let mix = g(v, 2, 1.0).clamp(0.0, 1.0);
            let k: [f32; 9] = match preset {
                1 => [-1.0, -1.0, -1.0, -1.0, 8.0, -1.0, -1.0, -1.0, -1.0], // Bordas
                2 => [-2.0, -1.0, 0.0, -1.0, 1.0, 1.0, 0.0, 1.0, 2.0],      // Relevo
                3 => [0.0, -1.0, 0.0, -1.0, 4.0, -1.0, 0.0, -1.0, 0.0],     // Laplaciano
                4 => [1.0 / 9.0; 9],                                        // Caixa
                _ => [0.0, -1.0, 0.0, -1.0, 5.0, -1.0, 0.0, -1.0, 0.0],     // Nitidez
            };
            let src = f.clone();
            f.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
                for (x, p) in row.iter_mut().enumerate() {
                    let a = p[3];
                    if a <= 1e-6 {
                        continue;
                    }
                    let mut acc = [0.0_f32; 3];
                    let mut ki = 0usize;
                    for dy in -1..=1_isize {
                        for dx in -1..=1_isize {
                            let q = src.get_clamped(x as isize + dx, y as isize + dy);
                            let qa = q[3].max(1e-6);
                            let w_k = k[ki];
                            acc[0] += (q[0] / qa) * w_k;
                            acc[1] += (q[1] / qa) * w_k;
                            acc[2] += (q[2] / qa) * w_k;
                            ki += 1;
                        }
                    }
                    let inv = 1.0 / a;
                    let base = [p[0] * inv, p[1] * inv, p[2] * inv];
                    let conv = [
                        (base[0] + (acc[0] - base[0]) * strength).clamp(0.0, 1.0),
                        (base[1] + (acc[1] - base[1]) * strength).clamp(0.0, 1.0),
                        (base[2] + (acc[2] - base[2]) * strength).clamp(0.0, 1.0),
                    ];
                    let out_c = mix3(base, conv, mix);
                    p[0] = out_c[0].clamp(0.0, 1.0) * a;
                    p[1] = out_c[1].clamp(0.0, 1.0) * a;
                    p[2] = out_c[2].clamp(0.0, 1.0) * a;
                }
            });
        }
        FxKind::Deform => {
            let bend_x = g(v, 0, 0.0).clamp(-1.0, 1.0);
            let bend_y = g(v, 1, 0.0).clamp(-1.0, 1.0);
            let shear_x = g(v, 2, 0.0).clamp(-1.0, 1.0);
            let shear_y = g(v, 3, 0.0).clamp(-1.0, 1.0);
            let sq_x = g(v, 4, 0.0).clamp(-0.8, 0.8);
            let sq_y = g(v, 5, 0.0).clamp(-0.8, 0.8);
            remap(f, |x, y| {
                let nx = (x / wf) * 2.0 - 1.0;
                let ny = (y / hf) * 2.0 - 1.0;
                let ux = nx + bend_x * (ny * ny - 0.5) * 0.6 + shear_x * ny * 0.5;
                let uy = ny + bend_y * (nx * nx - 0.5) * 0.6 + shear_y * nx * 0.5;
                let sx = ((ux / (1.0 - sq_x * 0.5).max(0.2)) * 0.5 + 0.5) * wf;
                let sy = ((uy / (1.0 - sq_y * 0.5).max(0.2)) * 0.5 + 0.5) * hf;
                if sx >= 0.0 && sy >= 0.0 && sx < wf && sy < hf {
                    Some((sx, sy))
                } else {
                    None
                }
            });
        }
        FxKind::Denoise => {
            let amount = g(v, 0, 0.4).clamp(0.0, 1.0);
            let r = (g(v, 1, 2.0).round() as isize).clamp(1, 5);
            let sigma_r = g(v, 2, 0.12).clamp(0.02, 0.5);
            let inv_2sr2 = 1.0 / (2.0 * sigma_r * sigma_r);
            if amount <= 1e-4 {
                return true;
            }
            let src = f.clone();
            f.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
                for (x, p) in row.iter_mut().enumerate() {
                    let c0 = *p;
                    let mut sum = [0.0_f32; 4];
                    let mut wsum = 0.0_f32;
                    for dy in -r..=r {
                        for dx in -r..=r {
                            let q = src.get_clamped(x as isize + dx, y as isize + dy);
                            let dr = q[0] - c0[0];
                            let dg = q[1] - c0[1];
                            let db = q[2] - c0[2];
                            let d2 = dr * dr + dg * dg + db * db;
                            let wt = (-d2 * inv_2sr2).exp();
                            for k in 0..4 {
                                sum[k] += q[k] * wt;
                            }
                            wsum += wt;
                        }
                    }
                    if wsum > 1e-6 {
                        let inv = 1.0 / wsum;
                        let out_a = (c0[3] + (sum[3] * inv - c0[3]) * amount).clamp(0.0, 1.0);
                        p[3] = out_a;
                        for k in 0..3 {
                            let v_k = c0[k] + (sum[k] * inv - c0[k]) * amount;
                            p[k] = v_k.clamp(0.0, out_a);
                        }
                    }
                }
            });
        }
        FxKind::QuickBlur => {
            let rx = ((g(v, 0, 1.5).clamp(0.0, 10.0) / 100.0) * wf).round() as usize;
            let ry = ((g(v, 1, 1.5).clamp(0.0, 10.0) / 100.0) * hf).round() as usize;
            box_blur_frame(f, rx.min(48), ry.min(48));
        }
        FxKind::RadialPixelate => {
            let sectors = g(v, 0, 24.0).clamp(4.0, 128.0);
            let rings = g(v, 1, 16.0).clamp(4.0, 128.0);
            let cx = g(v, 2, 0.5) * wf;
            let cy = g(v, 3, 0.5) * hf;
            let max_r = wf.hypot(hf) * 0.5;
            remap(f, |x, y| {
                let dx = x - cx;
                let dy = y - cy;
                let rad = dx.hypot(dy);
                let ang = dy.atan2(dx);
                let q_r = (((rad / max_r.max(1.0)) * rings).floor() + 0.5) / rings * max_r;
                let step_a = std::f32::consts::TAU / sectors;
                let q_a = ((ang / step_a).floor() + 0.5) * step_a;
                let sx = (cx + q_r * q_a.cos()).clamp(0.5, (wf - 0.5).max(0.5));
                let sy = (cy + q_r * q_a.sin()).clamp(0.5, (hf - 0.5).max(0.5));
                Some((sx, sy))
            });
        }
        FxKind::MaskGenerator => {
            let ch = g(v, 0, 0.0).round() as i32;
            let lo = g(v, 1, 0.2).clamp(0.0, 1.0);
            let hi = g(v, 2, 0.8).clamp(0.0, 1.0);
            let (lo, hi) = if lo <= hi { (lo, hi) } else { (hi, lo) };
            let inv = g(v, 3, 0.0) > 0.5;
            f.px.par_iter_mut().for_each(|p| {
                let a = p[3];
                if a <= 1e-6 {
                    *p = [0.0; 4];
                    return;
                }
                let inv_a = 1.0 / a;
                let rgb = [p[0] * inv_a, p[1] * inv_a, p[2] * inv_a];
                let val = match ch {
                    1 => rgb[0],
                    2 => rgb[1],
                    3 => rgb[2],
                    _ => luma(rgb),
                };
                let mut m = if (hi - lo).abs() < 1e-4 {
                    if val >= lo {
                        1.0
                    } else {
                        0.0
                    }
                } else {
                    smoothstep(lo, hi, val)
                };
                if inv {
                    m = 1.0 - m;
                }
                let na = (a * m).clamp(0.0, 1.0);
                p[0] = (rgb[0] * na).clamp(0.0, na);
                p[1] = (rgb[1] * na).clamp(0.0, na);
                p[2] = (rgb[2] * na).clamp(0.0, na);
                p[3] = na;
            });
        }
        FxKind::MotionBlur => {
            let ang = g(v, 0, 0.0).to_radians();
            let len_px = (g(v, 1, 2.5).clamp(0.0, 15.0) / 100.0) * wf.max(hf);
            let samples = (g(v, 2, 9.0).round() as usize).clamp(3, 21);
            if len_px <= 0.25 {
                return true;
            }
            let (dx, dy) = (ang.cos() * len_px, ang.sin() * len_px);
            let src = f.clone();
            let inv_s = 1.0 / samples as f32;
            f.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
                let fy = y as f32 + 0.5;
                for (x, p) in row.iter_mut().enumerate() {
                    let fx = x as f32 + 0.5;
                    let mut acc = [0.0_f32; 4];
                    for s in 0..samples {
                        let u = (s as f32 / (samples - 1) as f32) - 0.5;
                        let q = src.sample(fx + dx * u, fy + dy * u);
                        for k in 0..4 {
                            acc[k] += q[k];
                        }
                    }
                    let a = (acc[3] * inv_s).clamp(0.0, 1.0);
                    p[3] = a;
                    for k in 0..3 {
                        p[k] = (acc[k] * inv_s).clamp(0.0, a);
                    }
                }
            });
        }
        FxKind::TinyPlanet => {
            let zoom = g(v, 0, 1.0).clamp(0.2, 4.0);
            let rot = g(v, 1, 0.0).to_radians();
            let tilt = g(v, 2, 0.0).clamp(-1.0, 1.0);
            let invert_pole = g(v, 3, 0.0) > 0.5;
            let cx = wf * 0.5;
            let cy = hf * 0.5;
            let scale = (wf.min(hf) * 0.5 * zoom).max(1.0);
            remap(f, |x, y| {
                let nx = (x - cx) / scale;
                let ny = (y - cy) / scale;
                let r = nx.hypot(ny);
                // Projeção estereográfica inversa -> coordenadas equiretangulares (lon, lat)
                let mut lat = (2.0 * r.atan() - std::f32::consts::FRAC_PI_2) + tilt * 0.6;
                if invert_pole {
                    lat = -lat;
                }
                let lon = (ny.atan2(nx) + rot).rem_euclid(std::f32::consts::TAU);
                let u = lon / std::f32::consts::TAU;
                let v_coord = (lat / std::f32::consts::PI + 0.5).clamp(0.0, 1.0);
                Some((
                    (u * wf).clamp(0.5, (wf - 0.5).max(0.5)),
                    (v_coord * hf).clamp(0.5, (hf - 0.5).max(0.5)),
                ))
            });
        }
        FxKind::AutoLooks => {
            let style = g(v, 0, 0.0).round() as i32;
            let amount = g(v, 1, 0.75).clamp(0.0, 1.0);
            if amount <= 1e-4 {
                return true;
            }
            map_color(f, |c| {
                let y = luma(c);
                let target = match style {
                    1 => {
                        // Teal & Orange
                        let sh = 1.0 - smoothstep(0.15, 0.65, y);
                        let hi = smoothstep(0.35, 0.85, y);
                        [
                            (c[0] + hi * 0.14 - sh * 0.08).clamp(0.0, 1.0),
                            (c[1] + hi * 0.03 + sh * 0.04).clamp(0.0, 1.0),
                            (c[2] - hi * 0.12 + sh * 0.16).clamp(0.0, 1.0),
                        ]
                    }
                    2 => {
                        // Vintage (pretos levantados + sépia suave)
                        let s = saturate(c, 0.72);
                        [
                            (s[0] * 0.94 + 0.06).clamp(0.0, 1.0),
                            (s[1] * 0.90 + 0.04).clamp(0.0, 1.0),
                            (s[2] * 0.82 + 0.05).clamp(0.0, 1.0),
                        ]
                    }
                    3 => {
                        // Noir (P&B alto contraste)
                        let g_v = ((y - 0.5) * 1.45 + 0.5).clamp(0.0, 1.0);
                        [g_v, g_v, g_v]
                    }
                    4 => {
                        // Bleach Bypass
                        let desat = saturate(c, 0.45);
                        [
                            ((desat[0] - 0.5) * 1.35 + 0.5).clamp(0.0, 1.0),
                            ((desat[1] - 0.5) * 1.35 + 0.5).clamp(0.0, 1.0),
                            ((desat[2] - 0.5) * 1.35 + 0.5).clamp(0.0, 1.0),
                        ]
                    }
                    5 => {
                        // Pôr do Sol quente
                        [
                            (c[0] * 1.14 + 0.04).clamp(0.0, 1.0),
                            (c[1] * 1.02).clamp(0.0, 1.0),
                            (c[2] * 0.84).clamp(0.0, 1.0),
                        ]
                    }
                    _ => {
                        // Cinema (curva S suave + leve resfriamento nas sombras)
                        let s_curve = |x: f32| {
                            let x = x.clamp(0.0, 1.0);
                            let sc = x * x * (3.0 - 2.0 * x);
                            x * 0.55 + sc * 0.45
                        };
                        let sh = 1.0 - smoothstep(0.0, 0.5, y);
                        [
                            (s_curve(c[0]) * 1.03).clamp(0.0, 1.0),
                            s_curve(c[1]),
                            (s_curve(c[2]) + sh * 0.05).clamp(0.0, 1.0),
                        ]
                    }
                };
                mix3(c, target, amount)
            });
        }
        FxKind::Timecode => {
            let x_pct = g(v, 0, 50.0).clamp(0.0, 100.0) * 0.01;
            let y_pct = g(v, 1, 88.0).clamp(0.0, 100.0) * 0.01;
            let scale_pct = g(v, 2, 100.0).clamp(25.0, 400.0) * 0.01;
            let bg_alpha = g(v, 3, 70.0).clamp(0.0, 100.0) * 0.01;
            let drop_frame = g(v, 4, 0.0) > 0.5;
            let fmt = if drop_frame {
                TimeFormat::SmpteDrop
            } else {
                TimeFormat::SmpteNonDrop
            };
            let text = format_ticks(t.max(Ticks::ZERO), fps, 48_000, fmt);
            draw_timecode_overlay(f, &text, x_pct, y_pct, scale_pct, bg_alpha);
        }
        FxKind::BlackRestore => {
            let thr = g(v, 0, 0.08).clamp(0.0, 0.5);
            let soft = g(v, 1, 0.08).clamp(0.01, 0.5);
            map_color(f, |c| {
                let y = luma(c);
                let factor = smoothstep(thr, (thr + soft).min(1.0), y);
                [c[0] * factor, c[1] * factor, c[2] * factor]
            });
        }
        FxKind::BroadcastColors => {
            let l_min = g(v, 0, 0.0627).clamp(0.0, 0.25);
            let l_max = g(v, 1, 0.9216).clamp(0.75, 1.0);
            let c_max = g(v, 2, 1.0).clamp(0.5, 1.2);
            map_color(f, |c| {
                let y = luma(c);
                let y_safe = y.clamp(l_min, l_max);
                let mut r = y_safe + (c[0] - y) * c_max;
                let mut gg = y_safe + (c[1] - y) * c_max;
                let mut b = y_safe + (c[2] - y) * c_max;
                // Reduz saturação se algum canal exceder os limites legais de transmissão
                let hi = r.max(gg).max(b);
                let lo = r.min(gg).min(b);
                let mut scale = 1.0_f32;
                if hi > l_max && hi - y_safe > 1e-5 {
                    scale = scale.min((l_max - y_safe) / (hi - y_safe));
                }
                if lo < l_min && y_safe - lo > 1e-5 {
                    scale = scale.min((y_safe - l_min) / (y_safe - lo));
                }
                scale = scale.clamp(0.0, 1.0);
                r = (y_safe + (r - y_safe) * scale).clamp(l_min, l_max);
                gg = (y_safe + (gg - y_safe) * scale).clamp(l_min, l_max);
                b = (y_safe + (b - y_safe) * scale).clamp(l_min, l_max);
                [r, gg, b]
            });
        }
        FxKind::ColorCurves => {
            let sh = g(v, 0, 0.0).clamp(-0.5, 0.5);
            let mid = g(v, 1, 0.0).clamp(-0.5, 0.5);
            let hi = g(v, 2, 0.0).clamp(-0.5, 0.5);
            let ctr = g(v, 3, 0.0).clamp(-1.0, 1.0);
            let curve = |x: f32| -> f32 {
                let x = x.clamp(0.0, 1.0);
                let w_sh = (1.0 - x).powi(2);
                let w_mid = 2.0 * x * (1.0 - x);
                let w_hi = x * x;
                let y = (x + sh * w_sh + mid * w_mid + hi * w_hi).clamp(0.0, 1.0);
                let s = y * y * (3.0 - 2.0 * y);
                let out = if ctr >= 0.0 {
                    y * (1.0 - ctr) + s * ctr
                } else {
                    y * (1.0 + ctr) + 0.5 * (-ctr)
                };
                out.clamp(0.0, 1.0)
            };
            map_color(f, |c| [curve(c[0]), curve(c[1]), curve(c[2])]);
        }
        FxKind::LabAdjust => {
            let dl = g(v, 0, 0.0).clamp(-0.5, 0.5);
            let da = g(v, 1, 0.0).clamp(-0.5, 0.5);
            let db = g(v, 2, 0.0).clamp(-0.5, 0.5);
            map_color(f, |c| {
                // Espaço oponente perceptual (L, a: verde-magenta, b: azul-amarelo)
                let y = (luma(c) + dl).clamp(0.0, 1.0);
                let a_ch = (c[0] - c[1]) + da;
                let b_ch = (0.5 * (c[0] + c[1]) - c[2]) + db;
                let r = (y + 0.5 * a_ch + 0.3 * b_ch).clamp(0.0, 1.0);
                let gg = (y - 0.5 * a_ch + 0.3 * b_ch).clamp(0.0, 1.0);
                let bl = (y - 0.7 * b_ch).clamp(0.0, 1.0);
                [r, gg, bl]
            });
        }
        FxKind::ChromaBlur => {
            // borra a cor e devolve o brilho original: tira ruído de croma e
            // serrilhado de chroma key sem amolecer a imagem
            let rad = g(v, 0, 4.0).clamp(0.0, 20.0).round() as usize;
            if rad > 0 {
                let mut soft = f.clone();
                box_blur_frame(&mut soft, rad, rad);
                f.px.par_iter_mut()
                    .zip(soft.px.par_iter())
                    .for_each(|(p, s)| {
                        let (al, sa) = (p[3], s[3]);
                        if al <= 1e-6 || sa <= 1e-6 {
                            return;
                        }
                        let c = [p[0] / al, p[1] / al, p[2] / al];
                        let cs = [s[0] / sa, s[1] / sa, s[2] / sa];
                        let dy = luma(c) - luma(cs);
                        for k in 0..3 {
                            p[k] = (cs[k] + dy).clamp(0.0, 1.0) * al;
                        }
                    });
            }
        }
        FxKind::SoftContrast => {
            let ctr = g(v, 0, 0.45).clamp(0.0, 1.0);
            let bri = g(v, 1, 0.0).clamp(-0.5, 0.5);
            let vig = g(v, 2, 0.25).clamp(0.0, 1.0);
            let (w, h) = (f.w, f.h);
            if w > 0 && h > 0 {
                let wf = w as f32;
                let hf = h as f32;
                f.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
                    let ny = (y as f32 + 0.5) / hf - 0.5;
                    for (x, p) in row.iter_mut().enumerate() {
                        let al = p[3];
                        if al <= 1e-6 {
                            continue;
                        }
                        let nx = (x as f32 + 0.5) / wf - 0.5;
                        let r2 = (nx * nx + ny * ny) * 4.0;
                        let v_mul = (1.0 - vig * smoothstep(0.25, 1.35, r2)).clamp(0.15, 1.0);
                        let sc = |u: f32| {
                            let x = (u / al + bri).clamp(0.0, 1.0);
                            let s = x * x * (3.0 - 2.0 * x);
                            ((x * (1.0 - ctr) + s * ctr) * v_mul).clamp(0.0, 1.0) * al
                        };
                        *p = [sc(p[0]), sc(p[1]), sc(p[2]), al];
                    }
                });
            }
        }
        FxKind::Starburst => {
            let thr = g(v, 0, 0.78).clamp(0.2, 0.99);
            let amt = g(v, 1, 0.8).clamp(0.0, 2.0);
            let spikes = g(v, 2, 4.0).round().clamp(2.0, 8.0) as usize;
            let ang0 = g(v, 3, 30.0).to_radians();
            let (w, h) = (f.w, f.h);
            if w > 0 && h > 0 && amt > 1e-4 {
                let src = f.clone();
                let steps = 8usize;
                let radius = (w.min(h) as f32 * 0.06).clamp(3.0, 32.0);
                let dirs: Vec<(f32, f32)> = (0..spikes)
                    .map(|k| {
                        let a = ang0 + k as f32 * std::f32::consts::PI / spikes as f32;
                        (a.cos(), a.sin())
                    })
                    .collect();
                f.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
                    for (x, p) in row.iter_mut().enumerate() {
                        let mut add = [0.0_f32; 3];
                        for &(dx, dy) in &dirs {
                            for s in 1..=steps {
                                let d = (s as f32 / steps as f32) * radius;
                                let fall = 1.0 - s as f32 / (steps as f32 + 1.0);
                                for sign in [-1.0_f32, 1.0] {
                                    let q = src.sample(
                                        x as f32 + 0.5 + dx * d * sign,
                                        y as f32 + 0.5 + dy * d * sign,
                                    );
                                    let yq = luma([q[0], q[1], q[2]]);
                                    if yq > thr {
                                        let ex = (yq - thr) / (1.0 - thr).max(1e-4) * fall;
                                        add[0] += q[0] * ex;
                                        add[1] += q[1] * ex;
                                        add[2] += q[2] * ex;
                                    }
                                }
                            }
                        }
                        let norm = amt / (spikes * steps) as f32;
                        let al = p[3].max(1e-6);
                        p[0] = (p[0] + add[0] * norm).min(al);
                        p[1] = (p[1] + add[1] * norm).min(al);
                        p[2] = (p[2] + add[2] * norm).min(al);
                    }
                });
            }
        }
        FxKind::Glint => {
            let thr = g(v, 0, 0.8).clamp(0.2, 0.99);
            let amt = g(v, 1, 0.7).clamp(0.0, 2.0);
            let spread = g(v, 2, 14.0).clamp(2.0, 40.0);
            let (w, h) = (f.w, f.h);
            if w > 0 && h > 0 && amt > 1e-4 {
                let src = f.clone();
                let steps = 7usize;
                f.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
                    for (x, p) in row.iter_mut().enumerate() {
                        let mut add = [0.0_f32; 3];
                        for &(dx, dy) in &[(1.0_f32, 0.0_f32), (0.0, 1.0)] {
                            for s in 1..=steps {
                                let d = (s as f32 / steps as f32) * spread;
                                let fall = 1.0 - s as f32 / (steps as f32 + 1.0);
                                let phase = s as f32 / steps as f32;
                                // Reflexo prismático sutil (R/G/B deslocados)
                                let tint = [
                                    0.7 + 0.5 * (phase * 3.1).cos(),
                                    0.7 + 0.5 * (phase * 3.1 - 2.0).cos(),
                                    0.7 + 0.5 * (phase * 3.1 - 4.0).cos(),
                                ];
                                for sign in [-1.0_f32, 1.0] {
                                    let q = src.sample(
                                        x as f32 + 0.5 + dx * d * sign,
                                        y as f32 + 0.5 + dy * d * sign,
                                    );
                                    let yq = luma([q[0], q[1], q[2]]);
                                    if yq > thr {
                                        let ex = (yq - thr) / (1.0 - thr).max(1e-4) * fall;
                                        add[0] += q[0] * ex * tint[0];
                                        add[1] += q[1] * ex * tint[1];
                                        add[2] += q[2] * ex * tint[2];
                                    }
                                }
                            }
                        }
                        let norm = amt / (steps as f32 * 1.8);
                        let al = p[3].max(1e-6);
                        p[0] = (p[0] + add[0] * norm).min(al);
                        p[1] = (p[1] + add[1] * norm).min(al);
                        p[2] = (p[2] + add[2] * norm).min(al);
                    }
                });
            }
        }
        FxKind::Defocus => {
            let rad = g(v, 0, 5.0).clamp(0.0, 20.0);
            let bokeh = g(v, 1, 0.5).clamp(0.0, 2.0);
            let (w, h) = (f.w, f.h);
            if w > 0 && h > 0 && rad > 0.25 {
                let src = f.clone();
                // Amostragem circular em disco (2 anéis concêntricos + centro = 21 amostras)
                let mut taps = Vec::with_capacity(21);
                taps.push((0.0_f32, 0.0_f32));
                for k in 0..8 {
                    let a = k as f32 * std::f32::consts::TAU / 8.0;
                    taps.push((a.cos() * rad * 0.5, a.sin() * rad * 0.5));
                }
                for k in 0..12 {
                    let a = k as f32 * std::f32::consts::TAU / 12.0;
                    taps.push((a.cos() * rad, a.sin() * rad));
                }
                f.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
                    for (x, p) in row.iter_mut().enumerate() {
                        let mut acc = [0.0_f32; 4];
                        let mut wsum = 0.0_f32;
                        for &(dx, dy) in &taps {
                            let q = src.sample(x as f32 + 0.5 + dx, y as f32 + 0.5 + dy);
                            let lum = luma([q[0], q[1], q[2]]);
                            let wt = 1.0 + bokeh * (lum * lum * lum);
                            for (ac, &qv) in acc.iter_mut().zip(&q) {
                                *ac += qv * wt;
                            }
                            wsum += wt;
                        }
                        if wsum > 1e-6 {
                            *p = [acc[0] / wsum, acc[1] / wsum, acc[2] / wsum, acc[3] / wsum];
                        }
                    }
                });
            }
        }
        FxKind::DirectionalBlur => {
            let amt = g(v, 0, 10.0).clamp(0.0, 40.0);
            let ang = g(v, 1, 0.0).to_radians();
            if amt > 0.2 {
                let dx = ang.cos() * amt;
                let dy = ang.sin() * amt;
                let steps = ((amt * 0.8).round() as usize).clamp(3, 21);
                directional_blur(f, steps, |_, _, u| (dx * (u - 0.5), dy * (u - 0.5)));
            }
        }
        FxKind::ChromaticAberration => {
            let amt = g(v, 0, 0.4).clamp(0.0, 1.0);
            let dr = g(v, 1, 4.0).clamp(-20.0, 20.0) * amt;
            let db = g(v, 2, -4.0).clamp(-20.0, 20.0) * amt;
            let (w, h) = (f.w, f.h);
            if w > 0 && h > 0 && (dr.abs() > 0.05 || db.abs() > 0.05) {
                let src = f.clone();
                let cx = w as f32 * 0.5;
                let cy = h as f32 * 0.5;
                let max_r = cx.hypot(cy).max(1.0);
                f.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
                    for (x, p) in row.iter_mut().enumerate() {
                        let fx = x as f32 + 0.5;
                        let fy = y as f32 + 0.5;
                        let rx = (fx - cx) / max_r;
                        let ry = (fy - cy) / max_r;
                        let pr = src.sample(fx + rx * dr, fy + ry * dr);
                        let pg = src.px[y * w + x];
                        let pb = src.sample(fx + rx * db, fy + ry * db);
                        *p = [pr[0], pg[1], pb[2], pg[3]];
                    }
                });
            }
        }
        FxKind::Glitch => {
            let amt = g(v, 0, 0.45).clamp(0.0, 1.0);
            let blocks = g(v, 1, 14.0).round().clamp(2.0, 48.0) as usize;
            let rgb_sep = g(v, 2, 6.0).clamp(0.0, 30.0) * amt;
            let seed = g(v, 3, 1.0).round().max(0.0) as u32 ^ seed_of(t);
            let (w, h) = (f.w, f.h);
            if w > 0 && h > 0 && amt > 1e-3 {
                let src = f.clone();
                let band_h = (h / blocks).max(1);
                let max_shift = (w as f32 * 0.08 * amt).clamp(0.0, 80.0);
                f.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
                    let b_idx = y / band_h;
                    let gate = noise01(b_idx, 1, seed, 11);
                    let shift = if gate > 1.0 - amt * 0.65 {
                        (noise01(b_idx, 2, seed, 23) * 2.0 - 1.0) * max_shift
                    } else {
                        0.0
                    };
                    let scan = if y.is_multiple_of(3) {
                        1.0 - 0.12 * amt
                    } else {
                        1.0
                    };
                    for (x, p) in row.iter_mut().enumerate() {
                        let fx = (x as f32 + 0.5 + shift).rem_euclid(w as f32);
                        let fy = y as f32 + 0.5;
                        let pr = src.sample((fx + rgb_sep).rem_euclid(w as f32), fy);
                        let pg = src.sample(fx, fy);
                        let pb = src.sample((fx - rgb_sep).rem_euclid(w as f32), fy);
                        *p = [pr[0] * scan, pg[1] * scan, pb[2] * scan, pg[3]];
                    }
                });
            }
        }
        FxKind::Halftone => {
            let dot_sz = g(v, 0, 6.0).clamp(2.0, 24.0);
            let ang = g(v, 1, 45.0).to_radians();
            let mix = g(v, 2, 1.0).clamp(0.0, 1.0);
            let (w, h) = (f.w, f.h);
            if w > 0 && h > 0 && mix > 1e-4 {
                let ca = ang.cos();
                let sa = ang.sin();
                f.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
                    for (x, p) in row.iter_mut().enumerate() {
                        let al = p[3];
                        if al <= 1e-6 {
                            continue;
                        }
                        let c = [p[0] / al, p[1] / al, p[2] / al];
                        let lum = luma(c);
                        let fx = x as f32 + 0.5;
                        let fy = y as f32 + 0.5;
                        let u = ((fx * ca - fy * sa) / dot_sz).rem_euclid(1.0) - 0.5;
                        let vv = ((fx * sa + fy * ca) / dot_sz).rem_euclid(1.0) - 0.5;
                        let dist = u.hypot(vv) * 2.0;
                        let rad = (1.0 - lum).clamp(0.0, 1.0).sqrt();
                        let ink = 1.0 - smoothstep(rad - 0.12, rad + 0.12, dist);
                        let out_l = 1.0 - ink;
                        let res = mix3(c, [out_l, out_l, out_l], mix);
                        *p = [res[0] * al, res[1] * al, res[2] * al, al];
                    }
                });
            }
        }
        FxKind::FillLight => {
            let amt = g(v, 0, 0.35).clamp(0.0, 1.0);
            let range = g(v, 1, 0.55).clamp(0.1, 1.0);
            let black_floor = g(v, 2, 0.05).clamp(0.0, 0.3);
            if amt > 1e-4 {
                map_color(f, |c| {
                    let y = luma(c);
                    let w = ((1.0 - (y / range).clamp(0.0, 1.0)).powi(2))
                        * smoothstep(black_floor * 0.5, black_floor + 0.08, y);
                    let lift = 1.0 + amt * 1.8 * w;
                    [
                        (c[0] * lift).clamp(0.0, 1.0),
                        (c[1] * lift).clamp(0.0, 1.0),
                        (c[2] * lift).clamp(0.0, 1.0),
                    ]
                });
            }
        }
        FxKind::LayerDimensionality => {
            let ox = g(v, 0, 6.0).clamp(-40.0, 40.0);
            let oy = g(v, 1, 6.0).clamp(-40.0, 40.0);
            let blur_r = g(v, 2, 6.0).clamp(0.0, 24.0).round() as usize;
            let sh_op = g(v, 3, 0.6).clamp(0.0, 1.0);
            let glow_op = g(v, 4, 0.0).clamp(0.0, 1.0);
            let bevel = g(v, 5, 0.2).clamp(0.0, 1.0);
            let (w, h) = (f.w, f.h);
            if w > 0 && h > 0 {
                let src = f.clone();
                let mut shadow_mask = Frame::new(w, h);
                for y in 0..h {
                    for x in 0..w {
                        let s = src.sample(x as f32 + 0.5 - ox, y as f32 + 0.5 - oy);
                        shadow_mask.px[y * w + x] = [0.0, 0.0, 0.0, s[3]];
                    }
                }
                if blur_r > 0 {
                    box_blur_frame(&mut shadow_mask, blur_r, blur_r);
                }
                let glow_mask = if glow_op > 1e-4 {
                    let mut gm = Frame::new(w, h);
                    for i in 0..src.px.len() {
                        gm.px[i] = [1.0, 0.95, 0.85, src.px[i][3]];
                    }
                    let gr = blur_r.max(3);
                    box_blur_frame(&mut gm, gr, gr);
                    Some(gm)
                } else {
                    None
                };

                f.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
                    for (x, p) in row.iter_mut().enumerate() {
                        let idx = y * w + x;
                        let fg = src.px[idx];
                        let fa = fg[3].clamp(0.0, 1.0);
                        // Sombra projetada atrás da camada
                        let sa = (shadow_mask.px[idx][3] * sh_op).clamp(0.0, 1.0);
                        let mut bg = [0.0_f32, 0.0, 0.0, sa];
                        if let Some(ref gm) = glow_mask {
                            let ga = (gm.px[idx][3] * glow_op).clamp(0.0, 1.0);
                            bg[0] = bg[0] * (1.0 - ga) + ga;
                            bg[1] = bg[1] * (1.0 - ga) + ga * 0.95;
                            bg[2] = bg[2] * (1.0 - ga) + ga * 0.85;
                            bg[3] = (bg[3] + ga * (1.0 - bg[3])).clamp(0.0, 1.0);
                        }
                        // Chanfro (bevel) pelo gradiente do canal alfa
                        let mut fr = fg[0];
                        let mut fg_g = fg[1];
                        let mut fb = fg[2];
                        if bevel > 1e-4 && fa > 1e-4 {
                            let a_l = src.sample(x as f32 - 0.5, y as f32 + 0.5)[3];
                            let a_r = src.sample(x as f32 + 1.5, y as f32 + 0.5)[3];
                            let a_u = src.sample(x as f32 + 0.5, y as f32 - 0.5)[3];
                            let a_d = src.sample(x as f32 + 0.5, y as f32 + 1.5)[3];
                            let shade = ((a_l - a_r) + (a_u - a_d)) * 0.35 * bevel;
                            fr = (fr + shade * fa).clamp(0.0, fa);
                            fg_g = (fg_g + shade * fa).clamp(0.0, fa);
                            fb = (fb + shade * fa).clamp(0.0, fa);
                        }
                        let inv_fa = 1.0 - fa;
                        *p = [
                            (fr + bg[0] * inv_fa).clamp(0.0, 1.0),
                            (fg_g + bg[1] * inv_fa).clamp(0.0, 1.0),
                            (fb + bg[2] * inv_fa).clamp(0.0, 1.0),
                            (fa + bg[3] * inv_fa).clamp(0.0, 1.0),
                        ];
                    }
                });
            }
        }
        FxKind::LutFilter => {
            let style = g(v, 0, 0.0).round().clamp(0.0, 5.0) as u32;
            let amt = g(v, 1, 0.8).clamp(0.0, 1.0);
            let ctr = g(v, 2, 1.0).clamp(0.5, 1.8);
            let sat = g(v, 3, 1.0).clamp(0.0, 2.0);
            if amt > 1e-4 {
                map_color(f, |c| {
                    let y = luma(c);
                    let mut looked = match style {
                        // 0: Teal & Orange cinematográfico
                        0 => [
                            (c[0] * 1.08 + y * 0.06 - (1.0 - y) * 0.06).clamp(0.0, 1.0),
                            (c[1] * 1.01 + (1.0 - y) * 0.02).clamp(0.0, 1.0),
                            (c[2] * 0.92 + (1.0 - y) * 0.12 - y * 0.04).clamp(0.0, 1.0),
                        ],
                        // 1: Cinema quente dourado
                        1 => [
                            (c[0] * 1.12 + 0.03).clamp(0.0, 1.0),
                            (c[1] * 1.04 + 0.01).clamp(0.0, 1.0),
                            (c[2] * 0.88).clamp(0.0, 1.0),
                        ],
                        // 2: Frio nórdico
                        2 => [
                            (c[0] * 0.90).clamp(0.0, 1.0),
                            (c[1] * 1.02 + 0.01).clamp(0.0, 1.0),
                            (c[2] * 1.14 + 0.03).clamp(0.0, 1.0),
                        ],
                        // 3: Filme clássico (curva S suave + sombras elevadas)
                        3 => {
                            let s_curve =
                                |u: f32| (0.04 + 0.94 * (u * u * (3.0 - 2.0 * u))).clamp(0.0, 1.0);
                            [s_curve(c[0] * 1.03), s_curve(c[1]), s_curve(c[2] * 0.96)]
                        }
                        // 4: Bleach Bypass (alto contraste dessaturado)
                        4 => {
                            let desat = mix3(c, [y, y, y], 0.55);
                            [
                                ((desat[0] - 0.5) * 1.35 + 0.5).clamp(0.0, 1.0),
                                ((desat[1] - 0.5) * 1.35 + 0.5).clamp(0.0, 1.0),
                                ((desat[2] - 0.5) * 1.35 + 0.5).clamp(0.0, 1.0),
                            ]
                        }
                        // 5: Vintage esmaecido
                        _ => [
                            (0.06 + c[0] * 0.92).clamp(0.0, 1.0),
                            (0.05 + c[1] * 0.90).clamp(0.0, 1.0),
                            (0.08 + c[2] * 0.82).clamp(0.0, 1.0),
                        ],
                    };
                    for ch in &mut looked {
                        *ch = ((*ch - 0.5) * ctr + 0.5).clamp(0.0, 1.0);
                    }
                    let ly = luma(looked);
                    for ch in &mut looked {
                        *ch = (ly + (*ch - ly) * sat).clamp(0.0, 1.0);
                    }
                    mix3(c, looked, amt)
                });
            }
        }
        FxKind::ColorMatch => {
            let target_luma = g(v, 0, 0.5).clamp(0.1, 0.9);
            let target_std = g(v, 1, 0.22).clamp(0.05, 0.5);
            let target_temp = g(v, 2, 0.0).clamp(-1.0, 1.0);
            let target_tint = g(v, 3, 0.0).clamp(-1.0, 1.0);
            let amt = g(v, 4, 0.75).clamp(0.0, 1.0);
            if amt > 1e-4 && !f.px.is_empty() {
                let mut sum_y = 0.0_f64;
                let mut sum_y2 = 0.0_f64;
                let mut count = 0u64;
                for p in &f.px {
                    let al = p[3];
                    if al > 1e-4 {
                        let y = luma([p[0] / al, p[1] / al, p[2] / al]) as f64;
                        sum_y += y;
                        sum_y2 += y * y;
                        count += 1;
                    }
                }
                if count > 0 {
                    let mean = (sum_y / count as f64) as f32;
                    let var = (sum_y2 / count as f64 - (mean as f64) * (mean as f64)).max(1e-4);
                    let std_dev = (var.sqrt() as f32).max(0.04);
                    let scale = (target_std / std_dev).clamp(0.4, 2.5);
                    map_color(f, |c| {
                        let matched = [
                            ((c[0] - mean) * scale + target_luma + target_temp * 0.12
                                - target_tint * 0.04)
                                .clamp(0.0, 1.0),
                            ((c[1] - mean) * scale + target_luma + target_tint * 0.10)
                                .clamp(0.0, 1.0),
                            ((c[2] - mean) * scale + target_luma
                                - target_temp * 0.12
                                - target_tint * 0.04)
                                .clamp(0.0, 1.0),
                        ];
                        mix3(c, matched, amt)
                    });
                }
            }
        }
        FxKind::Dehaze => {
            let amt = g(v, 0, 0.5).clamp(0.0, 1.0);
            let color_rec = g(v, 1, 0.35).clamp(0.0, 1.5);
            if amt > 1e-4 && !f.px.is_empty() {
                // Estima luz atmosférica (média dos pixels mais claros) e canal escuro por pixel.
                let mut air = [0.92_f32; 3];
                let mut max_lum = 0.0_f32;
                for p in f.px.iter().step_by((f.px.len() / 2048).max(1)) {
                    let al = p[3];
                    if al > 0.5 {
                        let c = [p[0] / al, p[1] / al, p[2] / al];
                        let y = luma(c);
                        if y > max_lum {
                            max_lum = y;
                            air = [c[0].max(0.6), c[1].max(0.6), c[2].max(0.6)];
                        }
                    }
                }
                map_color(f, |c| {
                    let dark = (c[0] / air[0]).min(c[1] / air[1]).min(c[2] / air[2]);
                    let trans = (1.0 - amt * 0.85 * dark).clamp(0.18, 1.0);
                    let mut out = [
                        ((c[0] - air[0]) / trans + air[0]).clamp(0.0, 1.0),
                        ((c[1] - air[1]) / trans + air[1]).clamp(0.0, 1.0),
                        ((c[2] - air[2]) / trans + air[2]).clamp(0.0, 1.0),
                    ];
                    if color_rec > 1e-4 {
                        let y = luma(out);
                        let sat = 1.0 + color_rec * amt * 0.5;
                        for ch in &mut out {
                            *ch = (y + (*ch - y) * sat).clamp(0.0, 1.0);
                        }
                    }
                    out
                });
            }
        }
        FxKind::FlickerControl => {
            let mode = g(v, 0, 0.0).round().clamp(0.0, 1.0) as u32;
            let amt = g(v, 1, 0.4).clamp(0.0, 1.0);
            let freq = g(v, 2, 12.0).clamp(1.0, 30.0);
            if amt > 1e-4 && !f.px.is_empty() {
                if mode == 0 {
                    // Modo Reduzir cintilação: puxa a luminância média do quadro em direção ao alvo neutro (0.45).
                    let mut sum = 0.0_f64;
                    let mut n = 0u64;
                    for p in &f.px {
                        if p[3] > 1e-4 {
                            sum += luma([p[0] / p[3], p[1] / p[3], p[2] / p[3]]) as f64;
                            n += 1;
                        }
                    }
                    if n > 0 {
                        let avg = (sum / n as f64) as f32;
                        let target = 0.45;
                        let gain =
                            (1.0 + ((target / avg.max(0.08)) - 1.0) * amt * 0.5).clamp(0.6, 1.6);
                        map_color(f, |c| {
                            [
                                (c[0] * gain).clamp(0.0, 1.0),
                                (c[1] * gain).clamp(0.0, 1.0),
                                (c[2] * gain).clamp(0.0, 1.0),
                            ]
                        });
                    }
                } else {
                    // Modo Simular cintilação temporal determinística baseada em `t`.
                    let secs = t.as_secs_f64() as f32;
                    let wave = (secs * freq * std::f32::consts::TAU).sin();
                    let gain = (1.0 + wave * amt * 0.35).clamp(0.25, 1.5);
                    map_color(f, |c| {
                        [
                            (c[0] * gain).clamp(0.0, 1.0),
                            (c[1] * gain).clamp(0.0, 1.0),
                            (c[2] * gain).clamp(0.0, 1.0),
                        ]
                    });
                }
            }
        }
        FxKind::MeshWarp => {
            let curv_h = g(v, 0, 0.0).clamp(-0.5, 0.5);
            let curv_v = g(v, 1, 0.0).clamp(-0.5, 0.5);
            let persp_h = g(v, 2, 0.0).clamp(-0.5, 0.5);
            let persp_v = g(v, 3, 0.0).clamp(-0.5, 0.5);
            let (w, h) = (f.w, f.h);
            if w > 0
                && h > 0
                && (curv_h.abs() > 1e-4
                    || curv_v.abs() > 1e-4
                    || persp_h.abs() > 1e-4
                    || persp_v.abs() > 1e-4)
            {
                let src = f.clone();
                let wf = w as f32;
                let hf = h as f32;
                f.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
                    let ny = ((y as f32 + 0.5) / hf) * 2.0 - 1.0;
                    for (x, p) in row.iter_mut().enumerate() {
                        let nx = ((x as f32 + 0.5) / wf) * 2.0 - 1.0;
                        let sx = nx * (1.0 + persp_h * ny) + curv_h * (1.0 - ny * ny);
                        let sy = ny * (1.0 + persp_v * nx) + curv_v * (1.0 - nx * nx);
                        if !(-1.0..=1.0).contains(&sx) || !(-1.0..=1.0).contains(&sy) {
                            *p = [0.0; 4];
                        } else {
                            let u = (sx * 0.5 + 0.5) * wf;
                            let vv = (sy * 0.5 + 0.5) * hf;
                            *p = src.sample(u, vv);
                        }
                    }
                });
            }
        }
        FxKind::SceneRotation360 => {
            let yaw = g(v, 0, 0.0).clamp(-180.0, 180.0).to_radians();
            let pitch = g(v, 1, 0.0).clamp(-90.0, 90.0).to_radians();
            let roll = g(v, 2, 0.0).clamp(-180.0, 180.0).to_radians();
            let (w, h) = (f.w, f.h);
            if w > 0 && h > 0 && (yaw.abs() > 1e-4 || pitch.abs() > 1e-4 || roll.abs() > 1e-4) {
                let src = f.clone();
                let wf = w as f32;
                let hf = h as f32;
                let (sy, cy) = yaw.sin_cos();
                let (sp, cp) = pitch.sin_cos();
                let (sr, cr) = roll.sin_cos();
                f.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
                    let theta = ((y as f32 + 0.5) / hf - 0.5) * std::f32::consts::PI;
                    let (st, ct) = theta.sin_cos();
                    for (x, p) in row.iter_mut().enumerate() {
                        let phi = ((x as f32 + 0.5) / wf - 0.5) * std::f32::consts::TAU;
                        let (sph, cph) = phi.sin_cos();
                        // Vetor unitário 3D da esfera equiretangular
                        let vx = ct * sph;
                        let vy = st;
                        let vz = ct * cph;
                        // Roll (eixo Z)
                        let x1 = vx * cr - vy * sr;
                        let y1 = vx * sr + vy * cr;
                        let z1 = vz;
                        // Pitch (eixo X)
                        let x2 = x1;
                        let y2 = y1 * cp - z1 * sp;
                        let z2 = y1 * sp + z1 * cp;
                        // Yaw (eixo Y)
                        let x3 = x2 * cy + z2 * sy;
                        let y3 = y2;
                        let z3 = -x2 * sy + z2 * cy;
                        let phi_out = x3.atan2(z3);
                        let theta_out = y3.clamp(-1.0, 1.0).asin();
                        let u = ((phi_out / std::f32::consts::TAU) + 0.5).rem_euclid(1.0) * wf;
                        let vv = ((theta_out / std::f32::consts::PI) + 0.5).clamp(0.0, 0.9999) * hf;
                        *p = src.sample(u, vv);
                    }
                });
            }
        }
        FxKind::Stereoscopic3D => {
            let mode = g(v, 0, 0.0).round().clamp(0.0, 2.0) as u32;
            let parallax = g(v, 1, 8.0).clamp(-40.0, 40.0);
            let conv = g(v, 2, 0.0).clamp(-0.5, 0.5);
            let (w, h) = (f.w, f.h);
            if w > 0 && h > 0 {
                let src = f.clone();
                let wf = w as f32;
                let hf = h as f32;
                let shift = parallax + conv * wf * 0.08;
                f.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
                    let fy = y as f32 + 0.5;
                    for (x, p) in row.iter_mut().enumerate() {
                        let fx = x as f32 + 0.5;
                        match mode {
                            // 0: Anáglifo Vermelho (olho esquerdo) / Ciano (olho direito)
                            0 => {
                                let left = src.sample(fx - shift * 0.5, fy);
                                let right = src.sample(fx + shift * 0.5, fy);
                                *p = [left[0], right[1], right[2], left[3].max(right[3])];
                            }
                            // 1: Lado a Lado (Side-by-Side)
                            1 => {
                                if x < w / 2 {
                                    *p = src.sample(fx * 2.0 - shift * 0.5, fy);
                                } else {
                                    *p = src.sample((fx - wf * 0.5) * 2.0 + shift * 0.5, fy);
                                }
                            }
                            // 2: Cima / Baixo (Top-Bottom)
                            _ => {
                                if y < h / 2 {
                                    *p = src.sample(fx - shift * 0.5, fy * 2.0);
                                } else {
                                    *p = src.sample(fx + shift * 0.5, (fy - hf * 0.5) * 2.0);
                                }
                            }
                        }
                    }
                });
            }
        }
        FxKind::Cartoon => {
            let levels = g(v, 0, 6.0).clamp(2.0, 16.0).round();
            let edge_thr = g(v, 1, 0.22).clamp(0.05, 0.8);
            let ink_str = g(v, 2, 0.85).clamp(0.0, 1.0);
            let (w, h) = (f.w, f.h);
            if w > 1 && h > 1 {
                let src = f.clone();
                let mut smooth = f.clone();
                box_blur_frame(&mut smooth, 1, 1);
                f.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
                    for (x, p) in row.iter_mut().enumerate() {
                        let idx = y * w + x;
                        let sp = smooth.px[idx];
                        let al = sp[3];
                        if al <= 1e-6 {
                            continue;
                        }
                        let q = |u: f32| {
                            (((u / al).clamp(0.0, 1.0) * levels).floor() / levels).clamp(0.0, 1.0)
                        };
                        let lum_at = |dx: f32, dy: f32| {
                            let s = src.sample(x as f32 + 0.5 + dx, y as f32 + 0.5 + dy);
                            if s[3] > 1e-5 {
                                luma([s[0] / s[3], s[1] / s[3], s[2] / s[3]])
                            } else {
                                0.0
                            }
                        };
                        let gx = (lum_at(1.0, -1.0) + 2.0 * lum_at(1.0, 0.0) + lum_at(1.0, 1.0))
                            - (lum_at(-1.0, -1.0) + 2.0 * lum_at(-1.0, 0.0) + lum_at(-1.0, 1.0));
                        let gy = (lum_at(-1.0, 1.0) + 2.0 * lum_at(0.0, 1.0) + lum_at(1.0, 1.0))
                            - (lum_at(-1.0, -1.0) + 2.0 * lum_at(0.0, -1.0) + lum_at(1.0, -1.0));
                        let mag = gx.hypot(gy);
                        let edge = smoothstep(edge_thr * 0.6, edge_thr * 1.4, mag) * ink_str;
                        let k = 1.0 - edge;
                        *p = [q(sp[0]) * k * al, q(sp[1]) * k * al, q(sp[2]) * k * al, al];
                    }
                });
            }
        }
        FxKind::SkinSmoothen => {
            let amt = g(v, 0, 0.55).clamp(0.0, 1.0);
            let rad = g(v, 1, 4.0).clamp(1.0, 12.0).round() as usize;
            let detail_thr = g(v, 2, 0.12).clamp(0.02, 0.4);
            let (w, h) = (f.w, f.h);
            if w > 0 && h > 0 && amt > 1e-4 {
                let mut soft = f.clone();
                box_blur_frame(&mut soft, rad, rad);
                f.px.par_iter_mut()
                    .zip(soft.px.par_iter())
                    .for_each(|(p, s)| {
                        let (al, sa) = (p[3], s[3]);
                        if al <= 1e-6 || sa <= 1e-6 {
                            return;
                        }
                        let c = [p[0] / al, p[1] / al, p[2] / al];
                        let cs = [s[0] / sa, s[1] / sa, s[2] / sa];
                        // Máscara seletiva de tom de pele em YCbCr (Cb ~ 0.30..0.50, Cr ~ 0.52..0.68).
                        let cb = -0.1687 * c[0] - 0.3313 * c[1] + 0.5 * c[2] + 0.5;
                        let cr = 0.5 * c[0] - 0.4187 * c[1] - 0.0813 * c[2] + 0.5;
                        let skin_cb =
                            smoothstep(0.28, 0.34, cb) * (1.0 - smoothstep(0.47, 0.53, cb));
                        let skin_cr =
                            smoothstep(0.50, 0.54, cr) * (1.0 - smoothstep(0.66, 0.72, cr));
                        let diff =
                            (c[0] - cs[0]).abs() + (c[1] - cs[1]).abs() + (c[2] - cs[2]).abs();
                        let preserve = 1.0 - smoothstep(detail_thr, detail_thr * 2.5, diff);
                        let blend = (amt * skin_cb * skin_cr * preserve).clamp(0.0, 1.0);
                        let out = mix3(c, cs, blend);
                        *p = [out[0] * al, out[1] * al, out[2] * al, al];
                    });
            }
        }
        _ => return false,
    }
    true
}

fn rgb_to_hsl_local(c: [f32; 3]) -> (f32, f32, f32) {
    let max = c[0].max(c[1]).max(c[2]);
    let min = c[0].min(c[1]).min(c[2]);
    let l = 0.5 * (max + min);
    let d = max - min;
    if d <= 1e-6 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-6);
    let mut h = if (max - c[0]).abs() <= 1e-6 {
        ((c[1] - c[2]) / d).rem_euclid(6.0)
    } else if (max - c[1]).abs() <= 1e-6 {
        (c[2] - c[0]) / d + 2.0
    } else {
        (c[0] - c[1]) / d + 4.0
    };
    h /= 6.0;
    (h.rem_euclid(1.0), s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
}

fn hsl_to_rgb_local(h: f32, s: f32, l: f32) -> [f32; 3] {
    if s <= 1e-6 {
        return [l, l, l];
    }
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h.rem_euclid(1.0) * 6.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r1, g1, b1) = match hp.floor() as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - 0.5 * c;
    [
        (r1 + m).clamp(0.0, 1.0),
        (g1 + m).clamp(0.0, 1.0),
        (b1 + m).clamp(0.0, 1.0),
    ]
}

fn timecode_glyph(ch: char) -> [u8; 7] {
    match ch {
        '0' => [
            0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
        ],
        '1' => [
            0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        '2' => [
            0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111,
        ],
        '3' => [
            0b01110, 0b10001, 0b00001, 0b00110, 0b00001, 0b10001, 0b01110,
        ],
        '4' => [
            0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
        ],
        '5' => [
            0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
        ],
        '6' => [
            0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
        ],
        '7' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
        ],
        '8' => [
            0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
        ],
        '9' => [
            0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100,
        ],
        ':' => [
            0b00000, 0b00100, 0b00100, 0b00000, 0b00100, 0b00100, 0b00000,
        ],
        ';' => [
            0b00000, 0b00100, 0b00100, 0b00000, 0b00100, 0b00100, 0b01000,
        ],
        '.' => [
            0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00100, 0b00100,
        ],
        '-' => [
            0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000,
        ],
        _ => [0; 7],
    }
}

/// Desenha o texto de timecode em fonte matricial 5x7 limpa sobre caixa escura
/// translúcida; seguro para qualquer dimensão de quadro (§0.4).
fn draw_timecode_overlay(
    f: &mut Frame,
    text: &str,
    x_pct: f32,
    y_pct: f32,
    scale_pct: f32,
    bg_alpha: f32,
) {
    let (w, h) = (f.w, f.h);
    if w == 0 || h == 0 || text.is_empty() {
        return;
    }
    let chars: Vec<char> = text.chars().take(24).collect();
    let px = ((h as f32 / 180.0) * scale_pct).round().clamp(1.0, 32.0) as usize;
    let adv = 6usize.saturating_mul(px);
    let text_w = chars.len().saturating_mul(adv).saturating_sub(px);
    let text_h = 7usize.saturating_mul(px);
    let pad_x = 3usize.saturating_mul(px);
    let pad_y = 2usize.saturating_mul(px);
    let box_w = text_w.saturating_add(pad_x.saturating_mul(2));
    let box_h = text_h.saturating_add(pad_y.saturating_mul(2));

    let cx = (x_pct * w as f32).round() as isize;
    let cy = (y_pct * h as f32).round() as isize;
    let x0 = cx - (box_w as isize) / 2;
    let y0 = cy - (box_h as isize) / 2;

    if bg_alpha > 1e-3 {
        let bx0 = x0.max(0).min(w as isize) as usize;
        let by0 = y0.max(0).min(h as isize) as usize;
        let bx1 = (x0 + box_w as isize).max(0).min(w as isize) as usize;
        let by1 = (y0 + box_h as isize).max(0).min(h as isize) as usize;
        let inv = 1.0 - bg_alpha;
        for y in by0..by1 {
            let row = y * w;
            for x in bx0..bx1 {
                if let Some(p) = f.px.get_mut(row + x) {
                    p[0] *= inv;
                    p[1] *= inv;
                    p[2] *= inv;
                    p[3] = (p[3] * inv + bg_alpha).clamp(0.0, 1.0);
                }
            }
        }
    }

    let gx0 = x0 + pad_x as isize;
    let gy0 = y0 + pad_y as isize;
    for (ci, &ch) in chars.iter().enumerate() {
        let glyph = timecode_glyph(ch);
        let cx0 = gx0 + (ci.saturating_mul(adv)) as isize;
        for (ry, &bits) in glyph.iter().enumerate() {
            for rx in 0..5usize {
                if (bits & (1u8 << (4 - rx))) == 0 {
                    continue;
                }
                let px0 = cx0 + (rx.saturating_mul(px)) as isize;
                let py0 = gy0 + (ry.saturating_mul(px)) as isize;
                let sy0 = py0.max(0).min(h as isize) as usize;
                let sy1 = (py0 + px as isize).max(0).min(h as isize) as usize;
                let sx0 = px0.max(0).min(w as isize) as usize;
                let sx1 = (px0 + px as isize).max(0).min(w as isize) as usize;
                for y in sy0..sy1 {
                    let row = y * w;
                    for x in sx0..sx1 {
                        if let Some(p) = f.px.get_mut(row + x) {
                            *p = [1.0, 1.0, 1.0, 1.0];
                        }
                    }
                }
            }
        }
    }
}

fn box_blur_frame(f: &mut Frame, rx: usize, ry: usize) {
    let (w, h) = (f.w, f.h);
    if w == 0 || h == 0 || (rx == 0 && ry == 0) {
        return;
    }
    if rx > 0 {
        let src = f.clone();
        let inv = 1.0 / (2 * rx + 1) as f32;
        f.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            for (x, p) in row.iter_mut().enumerate() {
                let mut acc = [0.0_f32; 4];
                for dx in -(rx as isize)..=(rx as isize) {
                    let q = src.get_clamped(x as isize + dx, y as isize);
                    for k in 0..4 {
                        acc[k] += q[k];
                    }
                }
                let a = (acc[3] * inv).clamp(0.0, 1.0);
                p[3] = a;
                for k in 0..3 {
                    p[k] = (acc[k] * inv).clamp(0.0, a);
                }
            }
        });
    }
    if ry > 0 {
        let src = f.clone();
        let inv = 1.0 / (2 * ry + 1) as f32;
        f.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            for (x, p) in row.iter_mut().enumerate() {
                let mut acc = [0.0_f32; 4];
                for dy in -(ry as isize)..=(ry as isize) {
                    let q = src.get_clamped(x as isize, y as isize + dy);
                    for k in 0..4 {
                        acc[k] += q[k];
                    }
                }
                let a = (acc[3] * inv).clamp(0.0, 1.0);
                p[3] = a;
                for k in 0..3 {
                    p[k] = (acc[k] * inv).clamp(0.0, a);
                }
            }
        });
    }
}

/// `true` para os efeitos tratados por este módulo.
pub(crate) fn is_extra(kind: FxKind) -> bool {
    FxKind::VIDEO_EXTRA.contains(&kind)
}

/// Como `map_color`, mas a função recebe também a posição do pixel.
fn map_frame_xy<F>(f: &mut Frame, func: F)
where
    F: Fn(f32, f32, [f32; 3]) -> [f32; 3] + Sync,
{
    let w = f.w;
    if w == 0 {
        return;
    }
    f.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, p) in row.iter_mut().enumerate() {
            let a = p[3];
            if a <= 1e-6 {
                continue;
            }
            let inv = 1.0 / a;
            let c = func(
                x as f32 + 0.5,
                y as f32 + 0.5,
                [p[0] * inv, p[1] * inv, p[2] * inv],
            );
            for k in 0..3 {
                p[k] = c[k].clamp(0.0, 1.0) * a;
            }
        }
    });
}

/// Retângulo do conteúdo (exclui as faixas quase pretas ou transparentes nas
/// bordas). `None` se o quadro inteiro estiver vazio.
fn content_box(f: &Frame, thr: f32) -> Option<(usize, usize, usize, usize)> {
    let (w, h) = (f.w, f.h);
    let filled = |p: &[f32; 4]| p[3] > 0.02 && luma([p[0], p[1], p[2]]) > thr * p[3];
    let row_has = |y: usize| {
        f.px.get(y * w..(y + 1) * w)
            .is_some_and(|r| r.iter().any(filled))
    };
    let col_has = |x: usize| (0..h).any(|y| f.px.get(y * w + x).is_some_and(filled));
    let y0 = (0..h).find(|&y| row_has(y))?;
    let y1 = (0..h).rev().find(|&y| row_has(y))? + 1;
    let x0 = (0..w).find(|&x| col_has(x))?;
    let x1 = (0..w).rev().find(|&x| col_has(x))? + 1;
    Some((x0, y0, x1, y1))
}

/// Coordenadas (u, v) de `p` dentro do quadrilátero `q` (superior esquerdo,
/// superior direito, inferior direito, inferior esquerdo), pela inversa da
/// interpolação bilinear; `None` fora dele ou num quadrilátero degenerado.
fn quad_uv(q: [[f32; 2]; 4], p: [f32; 2]) -> Option<(f32, f32)> {
    let cross = |a: [f32; 2], b: [f32; 2]| a[0] * b[1] - a[1] * b[0];
    let sub = |a: [f32; 2], b: [f32; 2]| [a[0] - b[0], a[1] - b[1]];
    let [a, b, c, d] = q;
    let e = sub(b, a);
    let fv = sub(d, a);
    let gv = [a[0] - b[0] + c[0] - d[0], a[1] - b[1] + c[1] - d[1]];
    let h = sub(p, a);
    let k2 = cross(gv, fv);
    let k1 = cross(e, fv) + cross(h, gv);
    let k0 = cross(h, e);
    let u_of = |v: f32| {
        let (dx, dy) = (e[0] + gv[0] * v, e[1] + gv[1] * v);
        if dx.abs() >= dy.abs() {
            (dx.abs() > 1e-6).then(|| (h[0] - fv[0] * v) / dx)
        } else {
            Some((h[1] - fv[1] * v) / dy)
        }
    };
    let ok = |t: f32| t.is_finite() && (-1e-4..=1.0 + 1e-4).contains(&t);
    let try_v = |v: f32| u_of(v).filter(|u| ok(v) && ok(*u)).map(|u| (u, v));
    if k2.abs() < 1e-6 {
        if k1.abs() < 1e-6 {
            return None;
        }
        return try_v(-k0 / k1);
    }
    let disc = k1 * k1 - 4.0 * k0 * k2;
    if !disc.is_finite() || disc < 0.0 {
        return None;
    }
    let r = disc.sqrt();
    try_v((-k1 - r) / (2.0 * k2)).or_else(|| try_v((-k1 + r) / (2.0 * k2)))
}

/// Desenha o quadro inteiro deformado no quadrilátero `q` (modo livre do
/// Picture in Picture), com opacidade; fora dele fica transparente.
fn remap_quad(f: &mut Frame, q: [[f32; 2]; 4], opacity: f32) {
    let w = f.w;
    let (wf, hf) = (f.w as f32, f.h as f32);
    let src = f.clone();
    f.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, p) in row.iter_mut().enumerate() {
            *p = match quad_uv(q, [x as f32 + 0.5, y as f32 + 0.5]) {
                Some((u, v)) => src.sample(u * wf, v * hf).map(|c| c * opacity),
                None => [0.0; 4],
            };
        }
    });
}

/// Desenha o quadro reduzido (imagem na imagem) com borda branca opcional e
/// opacidade. `local(x, y)` devolve (lx, ly, meia-largura, meia-altura,
/// escala horizontal, escala vertical).
fn remap_with_border<F>(f: &mut Frame, border: f32, opacity: f32, local: F)
where
    F: Fn(f32, f32) -> (f32, f32, f32, f32, f32, f32) + Sync,
{
    let w = f.w;
    let (wf, hf) = (f.w as f32, f.h as f32);
    let src = f.clone();
    f.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, p) in row.iter_mut().enumerate() {
            let (lx, ly, hw, hh, scx, scy) = local(x as f32 + 0.5, y as f32 + 0.5);
            if lx.abs() <= hw && ly.abs() <= hh {
                let s = src.sample(wf * 0.5 + lx / scx, hf * 0.5 + ly / scy);
                // alfa pré-multiplicado: a opacidade escala os 4 canais
                *p = s.map(|c| c * opacity);
            } else if border > 0.0 && lx.abs() <= hw + border && ly.abs() <= hh + border {
                *p = [opacity; 4];
            } else {
                *p = [0.0; 4];
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::FxInstance;

    fn pattern(w: usize, h: usize) -> Frame {
        let mut f = Frame::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let c = [x as f32 / w as f32, y as f32 / h as f32, 0.5, 1.0];
                if let Some(p) = f.px.get_mut(y * w + x) {
                    *p = c;
                }
            }
        }
        f
    }

    /// Todo efeito novo roda com os padrões, com os extremos e num quadro
    /// vazio sem entrar em pânico e sem produzir valores inválidos.
    /// Picture in Picture como no VEGAS Pro: opacidade e caixa esticada só
    /// na largura ou só na altura; projetos antigos (5 valores) não mudam.
    #[test]
    fn picture_in_picture_opacidade_e_caixa_esticada() {
        let (w, h) = (100, 50);
        let base = [0.5, 0.5, 0.35, 0.0, 0.0];
        let alfa = |vals: &[f32], x: usize, y: usize| {
            let mut f = Frame::filled(w, h, [1.0, 1.0, 1.0, 1.0]);
            assert!(apply(FxKind::PictureInPicture, vals, &mut f, Ticks(0)));
            f.px[y * w + x][3]
        };
        // sem os parâmetros novos: opaco no centro, transparente fora
        assert!((alfa(&base, 50, 25) - 1.0).abs() < 1e-4);
        assert_eq!(alfa(&base, 2, 2), 0.0);
        // opacidade de 40%
        let mut v = base.to_vec();
        v.extend([40.0, 100.0, 100.0]);
        assert!((alfa(&v, 50, 25) - 0.4).abs() < 1e-3);
        // largura 200%: a caixa (35% de 100 = 35 px) passa a ter 70 px de
        // largura, e a altura continua com 17,5 px
        let wide = [0.5, 0.5, 0.35, 0.0, 0.0, 100.0, 200.0, 100.0];
        assert!(alfa(&wide, 20, 25) > 0.99, "a caixa cresceu na largura");
        assert!(alfa(&base, 20, 25) < 0.01, "sem esticar, x = 20 fica fora");
        assert!(alfa(&wide, 50, 14) < 0.01, "a altura não mudou");
    }

    /// Modo livre: a inversa bilinear acha (u, v) num retângulo e num
    /// trapézio, e quadriláteros degenerados ou valores inválidos não travam.
    #[test]
    fn quadrilatero_livre_inversa_bilinear() {
        let ret = [[0.0, 0.0], [10.0, 0.0], [10.0, 20.0], [0.0, 20.0]];
        let (u, v) = quad_uv(ret, [5.0, 5.0]).expect("dentro");
        assert!((u - 0.5).abs() < 1e-4 && (v - 0.25).abs() < 1e-4);
        assert!(quad_uv(ret, [11.0, 5.0]).is_none());
        // trapézio: topo de 0 a 10, base de 2 a 8
        let trap = [[0.0, 0.0], [10.0, 0.0], [8.0, 10.0], [2.0, 10.0]];
        let (u, v) = quad_uv(trap, [5.0, 10.0]).expect("meio da base");
        assert!((u - 0.5).abs() < 1e-3 && (v - 1.0).abs() < 1e-3);
        assert!(quad_uv(trap, [1.0, 9.0]).is_none(), "fora da base estreita");
        // degenerados e inválidos
        assert!(quad_uv([[3.0, 3.0]; 4], [3.0, 3.0]).is_none());
        assert!(quad_uv(ret, [f32::NAN, 1.0]).is_none());
        let nan = [[f32::NAN, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        assert!(quad_uv(nan, [0.5, 0.5]).is_none());
    }

    /// Paralelogramo e livre pelo efeito: sem deslocamento, o modo livre é a
    /// mesma caixa do modo de forma fixa; o cisalhamento inclina os lados.
    #[test]
    fn picture_in_picture_modos_paralelogramo_e_livre() {
        let (w, h) = (100, 50);
        let mut vals = vec![0.5, 0.5, 0.5, 0.0, 0.0, 100.0, 100.0, 100.0, 0.0, 0.0];
        vals.extend([0.0; 8]);
        let alfa = |vals: &[f32], x: usize, y: usize| {
            let mut f = Frame::filled(w, h, [1.0, 1.0, 1.0, 1.0]);
            assert!(apply(FxKind::PictureInPicture, vals, &mut f, Ticks(0)));
            f.px[y * w + x][3]
        };
        // caixa de 50x25 centrada: x 25..75, y 12,5..37,5
        let fixo = |x, y| alfa(&vals, x, y);
        let mut livre = vals.clone();
        livre[8] = 2.0;
        for (x, y) in [(30, 20), (70, 30), (20, 20), (80, 30), (50, 5)] {
            assert_eq!(fixo(x, y) > 0.5, alfa(&livre, x, y) > 0.5, "({x}, {y})");
        }
        // livre: puxar o canto inferior direito 20% para a direita alarga a base
        livre[14] = 0.2;
        assert!(alfa(&livre, 85, 36) > 0.5 && fixo(85, 36) < 0.5);
        // paralelogramo: cisalhamento 1 desloca o topo para a esquerda e a base
        // para a direita (y = 15 fica 10 px acima do centro)
        let mut para = vals.clone();
        para[8] = 1.0;
        para[9] = 1.0;
        assert!(alfa(&para, 20, 15) > 0.5 && fixo(20, 15) < 0.5);
        assert!(alfa(&para, 80, 35) > 0.5 && fixo(80, 35) < 0.5);
    }

    /// Crop como no VEGAS Pro: a área recortada fica no lugar, sem esticar,
    /// e o resto some; deslocamento e opacidade valem para a área.
    #[test]
    fn crop_recorta_sem_esticar_e_desloca() {
        let (w, h) = (40, 20);
        let run = |vals: &[f32]| {
            let mut f = pattern(w, h);
            assert!(apply(FxKind::Crop, vals, &mut f, Ticks(0)));
            f
        };
        let orig = pattern(w, h);
        let same = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3);
        // 25% de cada lado: fica x 10..30, y 5..15
        let f = run(&[25.0, 25.0, 25.0, 25.0, 0.0, 0.0, 0.0, 100.0]);
        assert!(
            same(f.px[10 * w + 20], orig.px[10 * w + 20]),
            "o centro não muda"
        );
        assert_eq!(f.px[10 * w + 5][3], 0.0, "a esquerda saiu");
        assert_eq!(f.px[2 * w + 20][3], 0.0, "o topo saiu");
        // deslocar 25% para a direita leva a área para x 20..40
        let f = run(&[25.0, 25.0, 25.0, 25.0, 0.25, 0.0, 0.0, 100.0]);
        assert_eq!(f.px[10 * w + 12][3], 0.0);
        assert!(same(f.px[10 * w + 30], orig.px[10 * w + 20]));
        // opacidade de 50%
        let f = run(&[25.0, 25.0, 25.0, 25.0, 0.0, 0.0, 0.0, 50.0]);
        assert!((f.px[10 * w + 20][3] - orig.px[10 * w + 20][3] * 0.5).abs() < 1e-4);
        // lados que se cruzam: nada sobra, sem pânico
        let f = run(&[70.0, 0.0, 70.0, 0.0, 0.0, 0.0, 0.0, 100.0]);
        assert!(f.px.iter().all(|p| p[3] == 0.0));
    }

    #[test]
    fn efeitos_novos_sao_robustos() {
        for kind in FxKind::VIDEO_EXTRA {
            let specs = kind.params();
            let sets: Vec<Vec<f32>> = vec![
                specs.iter().map(|s| s.default).collect(),
                specs.iter().map(|s| s.min).collect(),
                specs.iter().map(|s| s.max).collect(),
            ];
            for vals in &sets {
                let mut f = pattern(24, 16);
                assert!(apply(kind, vals, &mut f, Ticks(0)), "{kind:?}");
                for p in &f.px {
                    for c in p {
                        assert!(
                            c.is_finite() && (-1e-4..=1.0001).contains(c),
                            "{kind:?} {c}"
                        );
                    }
                    assert!(p[0] <= p[3] + 1e-3 && p[1] <= p[3] + 1e-3 && p[2] <= p[3] + 1e-3);
                }
                let mut empty = Frame::new(0, 0);
                assert!(apply(kind, vals, &mut empty, Ticks(0)));
                let mut one = Frame::filled(1, 1, [0.5, 0.5, 0.5, 1.0]);
                apply(kind, vals, &mut one, Ticks(i64::MAX));
            }
            // vetor de valores truncado (projeto hostil) não trava
            let mut f = pattern(8, 8);
            apply(kind, &[], &mut f, Ticks(0));
            // pelo caminho público também
            let fx = FxInstance::new(kind);
            let mut f = pattern(8, 8);
            super::super::vfx::apply(&fx, &mut f, Ticks(0), crate::time::FrameRate::FPS_30);
        }
    }

    #[test]
    fn limiar_binariza_e_balanco_de_branco_neutraliza() {
        let mut f = pattern(16, 8);
        apply(FxKind::Threshold, &[0.5, 0.0], &mut f, Ticks(0));
        assert!(f.px.iter().all(|p| p[0] < 1e-3 || p[0] > 0.999));

        // um cinza azulado escolhido como neutro vira cinza
        let mut f = Frame::filled(2, 2, [0.4, 0.5, 0.8, 1.0]);
        apply(
            FxKind::WhiteBalance,
            &[0.4, 0.5, 0.8, 1.0],
            &mut f,
            Ticks(0),
        );
        let p = f.px[0];
        assert!(
            (p[0] - p[1]).abs() < 0.02 && (p[1] - p[2]).abs() < 0.02,
            "{p:?}"
        );
    }

    #[test]
    fn deslocar_com_repeticao_preserva_pixels() {
        let mut f = pattern(10, 10);
        let orig = f.clone();
        apply(FxKind::OffsetWrap, &[50.0, 0.0, 1.0], &mut f, Ticks(0));
        // deslocar meia largura: o pixel 0 recebe o da coluna 5
        let a = f.px[0];
        let b = orig.px[5];
        assert!((a[0] - b[0]).abs() < 0.02, "{a:?} vs {b:?}");
    }

    #[test]
    fn preenchimento_de_barras_cobre_as_faixas_pretas() {
        // conteúdo vermelho no meio, faixas pretas à esquerda e à direita
        let (w, h) = (40, 20);
        let mut f = Frame::filled(w, h, [0.0, 0.0, 0.0, 1.0]);
        for y in 0..h {
            for x in 10..30 {
                f.px[y * w + x] = [0.9, 0.1, 0.1, 1.0];
            }
        }
        apply(FxKind::BlackBarFill, &[1.0, 1.0, 0.03], &mut f, Ticks(0));
        assert!(f.px[w * 10 + 2][0] > 0.3, "a faixa preta foi preenchida");
        assert!(
            (f.px[w * 10 + 20][0] - 0.9).abs() < 1e-3,
            "o conteúdo fica igual"
        );
    }

    #[test]
    fn cortador_mantem_centro_e_remove_cantos() {
        let mut f = Frame::filled(20, 20, [1.0; 4]);
        apply(
            FxKind::CookieCutter,
            &[0.0, 0.5, 0.5, 0.5, 0.01, 0.0],
            &mut f,
            Ticks(0),
        );
        assert!(f.px[10 * 20 + 10][3] > 0.99);
        assert!(f.px[0][3] < 0.01);
    }

    #[test]
    fn timecode_desenha_sobreposicao_e_muda_com_o_tempo() {
        let mut f0 = Frame::filled(160, 90, [0.2, 0.3, 0.4, 1.0]);
        let mut f1 = f0.clone();
        assert!(apply_with_fps(
            FxKind::Timecode,
            &[50.0, 50.0, 100.0, 80.0, 0.0],
            &mut f0,
            Ticks::ZERO,
            FrameRate::FPS_30,
        ));
        assert!(apply_with_fps(
            FxKind::Timecode,
            &[50.0, 50.0, 100.0, 80.0, 0.0],
            &mut f1,
            Ticks::from_secs_i64(5),
            FrameRate::FPS_30,
        ));
        let white_0 = f0.px.iter().filter(|p| p[0] > 0.95 && p[1] > 0.95).count();
        assert!(white_0 > 20, "dígitos brancos desenhados ({white_0})");
        assert_ne!(f0.px, f1.px, "timecode muda quando o tempo avança");
        // Quadro vazio não entra em pânico
        let mut empty = Frame::new(0, 0);
        assert!(apply_with_fps(
            FxKind::Timecode,
            &[50.0, 50.0, 100.0, 80.0, 1.0],
            &mut empty,
            Ticks::ZERO,
            FrameRate::FPS_29_97,
        ));
    }

    /// Desfoque de croma: a cor se espalha, o brilho de cada pixel fica.
    #[test]
    fn desfoque_de_croma_mantem_o_brilho_e_suaviza_a_cor() {
        // metade vermelha, metade azul, opaca
        let mut f = Frame::new(16, 4);
        for (i, p) in f.px.iter_mut().enumerate() {
            *p = if i % 16 < 8 {
                [1.0, 0.0, 0.0, 1.0]
            } else {
                [0.0, 0.0, 1.0, 1.0]
            };
        }
        let before: Vec<f32> = f.px.iter().map(|p| luma([p[0], p[1], p[2]])).collect();
        assert!(apply(FxKind::ChromaBlur, &[3.0], &mut f, Ticks::ZERO));
        for (p, y) in f.px.iter().zip(&before) {
            let now = luma([p[0], p[1], p[2]]);
            // pode cortar no limite de 0..1, mas sem mudar o brilho de verdade
            assert!((now - y).abs() < 0.12, "brilho mudou: {now} != {y}");
        }
        // junto da borda as cores se misturam (o pixel vermelho ganhou azul)
        assert!(f.px[7][2] > 0.1, "{:?}", f.px[7]);
        // raio 0 não mexe
        let mut g = Frame::new(4, 1);
        g.px[0] = [0.3, 0.6, 0.9, 1.0];
        let orig = g.px.clone();
        assert!(apply(FxKind::ChromaBlur, &[0.0], &mut g, Ticks::ZERO));
        assert_eq!(g.px, orig);
    }

    #[test]
    fn novos_efeitos_nativos_processam_sem_panico() {
        let kinds = [
            FxKind::BlackRestore,
            FxKind::BroadcastColors,
            FxKind::ColorCurves,
            FxKind::LabAdjust,
            FxKind::SoftContrast,
            FxKind::ChromaBlur,
            FxKind::Starburst,
            FxKind::Glint,
            FxKind::Defocus,
            FxKind::DirectionalBlur,
            FxKind::ChromaticAberration,
            FxKind::Glitch,
            FxKind::Halftone,
            FxKind::FillLight,
            FxKind::LayerDimensionality,
            FxKind::LutFilter,
            FxKind::ColorMatch,
            FxKind::Dehaze,
            FxKind::FlickerControl,
            FxKind::MeshWarp,
            FxKind::SceneRotation360,
            FxKind::Stereoscopic3D,
            FxKind::Cartoon,
            FxKind::SkinSmoothen,
        ];
        for kind in kinds {
            assert!(
                FxKind::VIDEO.contains(&kind),
                "{kind:?} deve estar em VIDEO"
            );
            assert!(kind.category().is_some(), "{kind:?} deve ter categoria");
            assert_eq!(FxKind::from_id(kind.id()), Some(kind));
            let defaults: Vec<f32> = kind.params().iter().map(|s| s.default).collect();
            let mut f = pattern(24, 16);
            assert!(apply(kind, &defaults, &mut f, Ticks::from_secs_i64(1)));
            assert!(
                f.px.iter().flatten().all(|c| c.is_finite()),
                "{kind:?} produziu não-finito"
            );
            // Entradas hostis (NaN e quadro vazio) nunca entram em pânico
            let hostile: Vec<f32> = vec![f32::NAN; defaults.len().max(1)];
            assert!(apply(kind, &hostile, &mut f, Ticks::ZERO));
            let mut empty = Frame::new(0, 0);
            assert!(apply(kind, &defaults, &mut empty, Ticks::ZERO));
        }
    }
}
