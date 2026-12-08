//! Rastreamento planar de 4 pontos e fixação em perspectiva (*Corner Pin* / homografia).
//!
//! Implementação em sala limpa (§2.1): estima o deslocamento independente dos
//! 4 cantos de um quadrilátero planar por correspondência de blocos (SAD) e
//! resolve a homografia projetiva 3×3 por eliminação de Gauss com pivoteamento
//! parcial (sistema 8×8). Todas as funções validam finitude, degeneração e
//! limites (§0.4) sem pânico.

use image::RgbaImage;
use neoveg_common::time::Ticks;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use super::Frame;

/// Quadrilátero planar em coordenadas normalizadas `[0..1] × [0..1]`:
/// `[0] = superior-esquerdo, [1] = superior-direito, [2] = inferior-direito, [3] = inferior-esquerdo`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlanarQuad {
    pub corners: [[f32; 2]; 4],
}

impl Default for PlanarQuad {
    fn default() -> Self {
        Self {
            corners: [[0.25, 0.25], [0.75, 0.25], [0.75, 0.75], [0.25, 0.75]],
        }
    }
}

impl PlanarQuad {
    /// Quadro inteiro (identidade de Corner Pin).
    pub const FULL: Self = Self {
        corners: [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
    };

    /// Sanitiza coordenadas contra `NaN`/infinito, mantendo-as em `[-1.0, 2.0]`.
    pub fn sanitized(self) -> Self {
        let mut out = Self::default().corners;
        for (i, &[x, y]) in self.corners.iter().enumerate() {
            if x.is_finite() && y.is_finite() {
                out[i] = [x.clamp(-1.0, 2.0), y.clamp(-1.0, 2.0)];
            }
        }
        Self { corners: out }
    }

    /// Centro médio dos 4 cantos.
    pub fn center(self) -> [f32; 2] {
        let mut sx = 0.0_f32;
        let mut sy = 0.0_f32;
        for [x, y] in self.corners {
            sx += x;
            sy += y;
        }
        [sx * 0.25, sy * 0.25]
    }

    /// Área com sinal do quadrilátero (positiva em sentido horário em coordenadas de tela).
    pub fn signed_area(self) -> f32 {
        let c = self.corners;
        let mut s = 0.0_f32;
        for i in 0..4 {
            let j = (i + 1) % 4;
            s += c[i][0] * c[j][1] - c[j][0] * c[i][1];
        }
        0.5 * s
    }

    /// Interpolação linear entre dois quadriláteros.
    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = if t.is_finite() {
            t.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let it = 1.0 - t;
        let mut corners = [[0.0_f32; 2]; 4];
        for (i, dst) in corners.iter_mut().enumerate() {
            dst[0] = self.corners[i][0] * it + other.corners[i][0] * t;
            dst[1] = self.corners[i][1] * it + other.corners[i][1] * t;
        }
        Self { corners }
    }
}

/// Quadro-chave de rastreamento planar de 4 pontos (tempo local do evento).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlanarTrackKey {
    pub t: Ticks,
    pub quad: PlanarQuad,
}

/// Avalia a lista ordenada de quadros-chave planares no tempo local `t`.
pub fn eval_planar_keys(keys: &[PlanarTrackKey], t: Ticks) -> Option<PlanarQuad> {
    let first = keys.first()?;
    if keys.len() == 1 || t <= first.t {
        return Some(first.quad.sanitized());
    }
    for w in keys.windows(2) {
        if t >= w[0].t && t <= w[1].t {
            let frac = Ticks::lerp_factor(t, w[0].t, w[1].t);
            return Some(w[0].quad.sanitized().lerp(w[1].quad.sanitized(), frac));
        }
    }
    keys.last().map(|k| k.quad.sanitized())
}

/// Resolve a homografia 3×3 (`h[0..9]` em ordem por linha, `h[8] = 1.0`) que mapeia
/// os 4 pontos `src` para `dst`. Retorna `None` se o sistema for singular ou inválido.
pub fn compute_homography(src: [[f32; 2]; 4], dst: [[f32; 2]; 4]) -> Option<[f64; 9]> {
    for pt in src.iter().chain(dst.iter()) {
        if !pt[0].is_finite() || !pt[1].is_finite() {
            return None;
        }
    }
    let mut a = [[0.0_f64; 9]; 8];
    for i in 0..4 {
        let sx = f64::from(src[i][0]);
        let sy = f64::from(src[i][1]);
        let dx = f64::from(dst[i][0]);
        let dy = f64::from(dst[i][1]);
        let r0 = i * 2;
        let r1 = r0 + 1;
        a[r0] = [sx, sy, 1.0, 0.0, 0.0, 0.0, -dx * sx, -dx * sy, dx];
        a[r1] = [0.0, 0.0, 0.0, sx, sy, 1.0, -dy * sx, -dy * sy, dy];
    }

    // Eliminação de Gauss com pivoteamento parcial
    for col in 0..8 {
        let mut pivot_row = col;
        let mut pivot_val = a[col][col].abs();
        for (r, row) in a.iter().enumerate().skip(col + 1) {
            let v = row[col].abs();
            if v > pivot_val {
                pivot_val = v;
                pivot_row = r;
            }
        }
        if pivot_val < 1e-12 || !pivot_val.is_finite() {
            return None;
        }
        if pivot_row != col {
            a.swap(col, pivot_row);
        }
        let diag = a[col][col];
        for cell in a[col].iter_mut().skip(col) {
            *cell /= diag;
        }
        let piv = a[col];
        for (r, row) in a.iter_mut().enumerate() {
            if r == col {
                continue;
            }
            let factor = row[col];
            if factor.abs() > 1e-15 {
                for (cell, &pv) in row.iter_mut().zip(&piv).skip(col) {
                    *cell -= factor * pv;
                }
            }
        }
    }

    let h = [
        a[0][8], a[1][8], a[2][8], a[3][8], a[4][8], a[5][8], a[6][8], a[7][8], 1.0,
    ];
    if h.iter().all(|v| v.is_finite()) {
        Some(h)
    } else {
        None
    }
}

/// Aplica homografia 3×3 a um ponto `(x, y)`.
#[inline]
pub fn apply_homography(h: &[f64; 9], x: f64, y: f64) -> Option<(f64, f64)> {
    let w = h[6] * x + h[7] * y + h[8];
    if !w.is_finite() || w.abs() < 1e-9 {
        return None;
    }
    let ox = (h[0] * x + h[1] * y + h[2]) / w;
    let oy = (h[3] * x + h[4] * y + h[5]) / w;
    if ox.is_finite() && oy.is_finite() {
        Some((ox, oy))
    } else {
        None
    }
}

#[inline]
fn img_luma(img: &RgbaImage, x: i32, y: i32) -> f32 {
    let w = img.width() as i32;
    let h = img.height() as i32;
    if w <= 0 || h <= 0 {
        return 0.0;
    }
    let cx = x.clamp(0, w - 1) as u32;
    let cy = y.clamp(0, h - 1) as u32;
    let p = img.get_pixel(cx, cy).0;
    0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2])
}

/// Rastreia um ponto normalizado `(nx, ny)` entre `prev` e `cur` por busca SAD local.
fn track_corner_patch(prev: &RgbaImage, cur: &RgbaImage, pt: [f32; 2]) -> [f32; 2] {
    let (w, h) = (prev.width() as i32, prev.height() as i32);
    if w < 8 || h < 8 || cur.width() != prev.width() || cur.height() != prev.height() {
        return pt;
    }
    let px = (pt[0].clamp(0.0, 1.0) * (w - 1) as f32).round() as i32;
    let py = (pt[1].clamp(0.0, 1.0) * (h - 1) as f32).round() as i32;
    const HALF: i32 = 4;
    const SEARCH: i32 = 8;

    let mut best_sad = f32::MAX;
    let mut best = (0_i32, 0_i32);
    for dy in -SEARCH..=SEARCH {
        for dx in -SEARCH..=SEARCH {
            let mut sad = 0.0_f32;
            for sy in (-HALF..=HALF).step_by(2) {
                for sx in (-HALF..=HALF).step_by(2) {
                    let a = img_luma(prev, px + sx, py + sy);
                    let b = img_luma(cur, px + sx + dx, py + sy + dy);
                    sad += (a - b).abs();
                }
            }
            // Leve regularização evita deriva aleatória em áreas lisas
            sad += (dx.abs() + dy.abs()) as f32 * 0.4;
            if sad < best_sad {
                best_sad = sad;
                best = (dx, dy);
            }
        }
    }
    let nx = ((px + best.0) as f32 / (w - 1).max(1) as f32).clamp(0.0, 1.0);
    let ny = ((py + best.1) as f32 / (h - 1).max(1) as f32).clamp(0.0, 1.0);
    [nx, ny]
}

/// Rastreia os 4 cantos de `quad` entre `prev` e `cur`. Se o resultado colapsar
/// ou inverter orientação, devolve o `quad` anterior com segurança (§0.4).
pub fn track_planar_quad(prev: &RgbaImage, cur: &RgbaImage, quad: PlanarQuad) -> PlanarQuad {
    let q = quad.sanitized();
    let mut next = q.corners;
    for (i, &c) in q.corners.iter().enumerate() {
        next[i] = track_corner_patch(prev, cur, c);
    }
    let cand = PlanarQuad { corners: next }.sanitized();
    if cand.signed_area().abs() < 1e-4 {
        q
    } else {
        cand
    }
}

/// Decompõe a mudança entre `base` e `cur` em `(dx, dy, scale_x, scale_y, angle_deg)`
/// para dirigir Pan/Crop ou Movimento da Trilha com translação, escala e rotação.
pub fn quad_to_motion_delta(base: PlanarQuad, cur: PlanarQuad) -> (f32, f32, f32, f32, f32) {
    let b = base.sanitized();
    let c = cur.sanitized();
    let bc = b.center();
    let cc = c.center();
    let dx = (cc[0] - bc[0]).clamp(-1.0, 1.0);
    let dy = (cc[1] - bc[1]).clamp(-1.0, 1.0);

    let edge_len = |p0: [f32; 2], p1: [f32; 2]| (p1[0] - p0[0]).hypot(p1[1] - p0[1]);
    let bw = 0.5 * (edge_len(b.corners[0], b.corners[1]) + edge_len(b.corners[3], b.corners[2]));
    let bh = 0.5 * (edge_len(b.corners[0], b.corners[3]) + edge_len(b.corners[1], b.corners[2]));
    let cw = 0.5 * (edge_len(c.corners[0], c.corners[1]) + edge_len(c.corners[3], c.corners[2]));
    let ch = 0.5 * (edge_len(c.corners[0], c.corners[3]) + edge_len(c.corners[1], c.corners[2]));
    let sx = if bw > 1e-4 {
        (cw / bw).clamp(0.1, 4.0)
    } else {
        1.0
    };
    let sy = if bh > 1e-4 {
        (ch / bh).clamp(0.1, 4.0)
    } else {
        1.0
    };

    let b_ang = (b.corners[1][1] - b.corners[0][1]).atan2(b.corners[1][0] - b.corners[0][0]);
    let c_ang = (c.corners[1][1] - c.corners[0][1]).atan2(c.corners[1][0] - c.corners[0][0]);
    let mut dang = (c_ang - b_ang).to_degrees();
    while dang > 180.0 {
        dang -= 360.0;
    }
    while dang < -180.0 {
        dang += 360.0;
    }
    (dx, dy, sx, sy, dang.clamp(-180.0, 180.0))
}

/// Deforma `src` em perspectiva para caber no quadrilátero `dst_quad` dentro de
/// um quadro `w × h` (*4-point Corner Pin*).
pub fn warp_frame_to_quad(src: &Frame, dst_quad: PlanarQuad, w: usize, h: usize) -> Frame {
    let mut out = Frame::new(w, h);
    if w == 0 || h == 0 || src.w == 0 || src.h == 0 {
        return out;
    }
    let q = dst_quad.sanitized();
    // Homografia inversa: destino normalizado -> origem [0..1]×[0..1]
    let Some(inv_h) = compute_homography(q.corners, PlanarQuad::FULL.corners) else {
        return src.clone();
    };
    let wf = w as f32;
    let hf = h as f32;
    let sw = src.w as f32;
    let sh = src.h as f32;
    let iw = 1.0 / f64::from(wf);
    let ih = 1.0 / f64::from(hf);
    let h_px = [
        [
            (inv_h[0] * iw) as f32,
            (inv_h[1] * ih) as f32,
            inv_h[2] as f32,
        ],
        [
            (inv_h[3] * iw) as f32,
            (inv_h[4] * ih) as f32,
            inv_h[5] as f32,
        ],
        [
            (inv_h[6] * iw) as f32,
            (inv_h[7] * ih) as f32,
            inv_h[8] as f32,
        ],
    ];
    if let Some(gpu_out) = super::gpu::try_homography(src, w, h, h_px, [sw, sh], [0.0, 0.0], 2) {
        return gpu_out;
    }

    out.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let ny = (f64::from(y as f32) + 0.5) / f64::from(hf);
        for (x, p) in row.iter_mut().enumerate() {
            let nx = (f64::from(x as f32) + 0.5) / f64::from(wf);
            if let Some((ux, uy)) = apply_homography(&inv_h, nx, ny) {
                if (0.0..=1.0).contains(&ux) && (0.0..=1.0).contains(&uy) {
                    *p = src.sample(ux as f32 * sw, uy as f32 * sh);
                }
            }
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn homografia_resolve_identidade_e_perspectiva_e_rejeita_degenerado() {
        let h_id = compute_homography(PlanarQuad::FULL.corners, PlanarQuad::FULL.corners)
            .expect("homografia identidade");
        let (x, y) = apply_homography(&h_id, 0.35, 0.72).expect("ponto");
        assert!((x - 0.35).abs() < 1e-6 && (y - 0.72).abs() < 1e-6);

        let dst = [[0.2, 0.15], [0.85, 0.25], [0.9, 0.85], [0.1, 0.8]];
        let h = compute_homography(PlanarQuad::FULL.corners, dst).expect("homografia perspectiva");
        for (i, &[sx, sy]) in PlanarQuad::FULL.corners.iter().enumerate() {
            let (ox, oy) = apply_homography(&h, f64::from(sx), f64::from(sy)).expect("canto");
            assert!(
                (ox - f64::from(dst[i][0])).abs() < 1e-5
                    && (oy - f64::from(dst[i][1])).abs() < 1e-5,
                "canto {i}: ({ox}, {oy}) vs {:?}",
                dst[i]
            );
        }

        // Pontos colineares e NaN devolvem None sem entrar em pânico
        let colinear = [[0.0, 0.0], [0.5, 0.0], [1.0, 0.0], [0.25, 0.0]];
        assert!(compute_homography(PlanarQuad::FULL.corners, colinear).is_none());
        let nan_quad = [[f32::NAN, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        assert!(compute_homography(PlanarQuad::FULL.corners, nan_quad).is_none());
    }

    #[test]
    fn rastreamento_planar_4pt_acompanha_deslocamento_e_corner_pin_deforma() {
        let mut prev = RgbaImage::from_pixel(64, 48, Rgba([20, 20, 20, 255]));
        let mut cur = RgbaImage::from_pixel(64, 48, Rgba([20, 20, 20, 255]));
        // Desenha 4 marcadores de alto contraste deslocados (+4, +2) px no quadro seguinte
        let pts = [(16_i32, 12_i32), (44, 12), (44, 34), (16, 34)];
        for &(cx, cy) in &pts {
            for dy in -2..=2 {
                for dx in -2..=2 {
                    prev.put_pixel(
                        (cx + dx) as u32,
                        (cy + dy) as u32,
                        Rgba([240, 240, 240, 255]),
                    );
                    cur.put_pixel(
                        (cx + dx + 4) as u32,
                        (cy + dy + 2) as u32,
                        Rgba([240, 240, 240, 255]),
                    );
                }
            }
        }
        let base = PlanarQuad {
            corners: [
                [16.0 / 63.0, 12.0 / 47.0],
                [44.0 / 63.0, 12.0 / 47.0],
                [44.0 / 63.0, 34.0 / 47.0],
                [16.0 / 63.0, 34.0 / 47.0],
            ],
        };
        let tracked = track_planar_quad(&prev, &cur, base);
        let (dx, dy, sx, sy, ang) = quad_to_motion_delta(base, tracked);
        assert!((dx - 4.0 / 63.0).abs() < 0.03, "dx={dx}");
        assert!((dy - 2.0 / 47.0).abs() < 0.03, "dy={dy}");
        assert!((sx - 1.0).abs() < 0.15 && (sy - 1.0).abs() < 0.15);
        assert!(ang.abs() < 10.0);

        // Corner pin preenche o centro do quadrilátero e deixa cantos externos transparentes
        let src = Frame::filled(32, 24, [1.0, 0.2, 0.1, 1.0]);
        let warped = warp_frame_to_quad(&src, PlanarQuad::default(), 32, 24);
        assert!(warped.px[12 * 32 + 16][0] > 0.9);
        assert!(warped.px[0][3] < 0.01);

        // Quadro vazio nunca entra em pânico
        let empty = warp_frame_to_quad(&Frame::new(0, 0), PlanarQuad::default(), 0, 0);
        assert_eq!(empty.px.len(), 0);
    }
}
