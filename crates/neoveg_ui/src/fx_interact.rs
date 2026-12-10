//! Controles de efeitos direto na Prévia de Vídeo (VEGAS Pro: "interacts"):
//! escolhe os controles do efeito selecionado na janela de efeitos (Picture
//! in Picture, Crop ou Bézier Masking) e traz os do Crop e do Bézier Masking.
//!
//! - Crop (manual do VEGAS Pro 21, *Crop*): quatro alças, esquerda, topo,
//!   direita e base. Arrastar uma alça mantém a oposta fixa (a âncora, com
//!   um ponto preto); arrastar dentro move a área e o círculo gira.
//! - Bézier Masking (*Bézier Masking*): arrastar dentro move a máscara, os
//!   cantos da caixa escalam, os lados esticam, o círculo gira e cada ponto
//!   da curva pode ser arrastado.

use crate::app::FxTarget;
use crate::preview_overlays::{rgb_to_hue_deg, sample_rgba_norm, snap_point_in_frame};
use crate::App;
use eframe::egui::{self, pos2, vec2, Color32, Pos2, Rect, Sense, Shape, Stroke, Vec2};
use neoveg_common::time::Ticks;
use neoveg_engine::mask::MaskPath;
use neoveg_engine::model::{FxInstance, FxKind, GenSpec, Id, MediaSource, OfxFxRef, OfxParamValue};
use neoveg_engine::plugin_host::OfxParamInfo;

/// Distância em pixels para pegar uma alça ou um ponto.
const HIT: f32 = 7.0;
/// Folga em pixels para pegar o círculo de rotação.
const RING_HIT: f32 = 5.0;

const MOVE_COL: Color32 = Color32::from_rgb(70, 220, 90);
const SIZE_COL: Color32 = Color32::from_rgb(240, 70, 60);
const TURN_COL: Color32 = Color32::from_rgb(190, 90, 240);
const IDLE_COL: Color32 = Color32::from_rgb(235, 235, 235);

fn val(v: &[f32], i: usize, d: f32) -> f32 {
    v.get(i).copied().filter(|x| x.is_finite()).unwrap_or(d)
}

/// Gira `v` por `angle` radianos no sentido da tela (y para baixo).
fn rot(v: Vec2, angle: f32) -> Vec2 {
    let (s, c) = angle.sin_cos();
    vec2(v.x * c - v.y * s, v.x * s + v.y * c)
}

fn finite(p: Pos2) -> bool {
    p.x.is_finite() && p.y.is_finite()
}

/// Ângulo (graus, de -180 a 180) depois de girar de `from` para `to` em torno de `c`.
fn turned(deg0: f32, c: Pos2, from: Pos2, to: Pos2) -> f32 {
    let d = ((to - c).angle() - (from - c).angle()).to_degrees();
    (deg0 + d + 180.0).rem_euclid(360.0) - 180.0
}

/// Ponto dentro do quadrilátero, pela regra par-ímpar.
fn inside_quad(q: &[Pos2; 4], p: Pos2) -> bool {
    let mut inside = false;
    for (i, &a) in q.iter().enumerate() {
        let b = q[(i + 1) % 4];
        if (a.y > p.y) != (b.y > p.y) {
            let x = a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y);
            if x.is_finite() && p.x < x {
                inside = !inside;
            }
        }
    }
    inside
}

fn mid(a: Pos2, b: Pos2) -> Pos2 {
    a + (b - a) * 0.5
}

// ---------------------------------------------------------------------------
// Crop
// ---------------------------------------------------------------------------

// índices dos parâmetros do Crop (model.rs)
const C_LEFT: usize = 0;
const C_TOP: usize = 1;
const C_RIGHT: usize = 2;
const C_BOTTOM: usize = 3;
const C_OFF_X: usize = 4;
const C_OFF_Y: usize = 5;
const C_ANGLE: usize = 6;

/// Área do Crop na tela, com a mesma conta do motor (`vfx_extra.rs`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CropGeom {
    /// Superior esquerdo, superior direito, inferior direito, inferior esquerdo.
    pub corners: [Pos2; 4],
    pub center: Pos2,
    pub ring: f32,
}

pub(crate) fn crop_geom(v: &[f32], img: Rect) -> CropGeom {
    let (w, h) = (img.width().max(1.0), img.height().max(1.0));
    let frac = |i: usize| (val(v, i, 0.0) / 100.0).clamp(0.0, 1.0);
    let (x0, y0) = (frac(C_LEFT) * w, frac(C_TOP) * h);
    let (x1, y1) = ((1.0 - frac(C_RIGHT)) * w, (1.0 - frac(C_BOTTOM)) * h);
    let s = vec2((x0 + x1) * 0.5, (y0 + y1) * 0.5);
    let center = img.min + s + vec2(val(v, C_OFF_X, 0.0) * w, val(v, C_OFF_Y, 0.0) * h);
    let angle = val(v, C_ANGLE, 0.0).to_radians();
    let corner = |x: f32, y: f32| center + rot(vec2(x, y) - s, angle);
    CropGeom {
        corners: [
            corner(x0, y0),
            corner(x1, y0),
            corner(x1, y1),
            corner(x0, y1),
        ],
        center,
        ring: ((x1 - x0).abs().min((y1 - y0).abs()) * 0.3).max(0.0),
    }
}

/// O que está sob o ponteiro no Crop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CropHit {
    /// Alça do lado `i`: 0 topo, 1 direita, 2 base, 3 esquerda.
    Edge(usize),
    Rotate,
    Inside,
}

fn crop_edge_mid(g: &CropGeom, i: usize) -> Pos2 {
    mid(g.corners[i % 4], g.corners[(i + 1) % 4])
}

pub(crate) fn crop_hit(g: &CropGeom, p: Pos2) -> Option<CropHit> {
    if !finite(p) {
        return None;
    }
    if let Some(i) = (0..4).find(|&i| crop_edge_mid(g, i).distance(p) <= HIT) {
        return Some(CropHit::Edge(i));
    }
    if g.ring > RING_HIT && (g.center.distance(p) - g.ring).abs() <= RING_HIT {
        return Some(CropHit::Rotate);
    }
    inside_quad(&g.corners, p).then_some(CropHit::Inside)
}

/// Novos valores (índice, valor) ao arrastar `hit` de `from` até `to`.
/// Arrastar um lado mantém o lado oposto parado na tela, mesmo com a área girada.
pub(crate) fn crop_drag(
    v: &[f32],
    img: Rect,
    hit: CropHit,
    from: Pos2,
    to: Pos2,
) -> Vec<(usize, f32)> {
    let (w, h) = (img.width().max(1.0), img.height().max(1.0));
    let d = to - from;
    if !d.x.is_finite() || !d.y.is_finite() {
        return Vec::new();
    }
    let angle = val(v, C_ANGLE, 0.0).to_radians();
    let off = vec2(val(v, C_OFF_X, 0.0) * w, val(v, C_OFF_Y, 0.0) * h);
    match hit {
        CropHit::Inside => vec![
            (C_OFF_X, ((off.x + d.x) / w).clamp(-1.0, 1.0)),
            (C_OFF_Y, ((off.y + d.y) / h).clamp(-1.0, 1.0)),
        ],
        CropHit::Rotate => {
            let c = crop_geom(v, img).center;
            vec![(C_ANGLE, turned(val(v, C_ANGLE, 0.0), c, from, to))]
        }
        CropHit::Edge(i) => {
            // deslocamento do ponteiro nos eixos da área (sem a rotação)
            let dl = rot(d, -angle);
            let get = |k: usize| val(v, k, 0.0).clamp(0.0, 100.0);
            // lado, novo valor e quanto o centro da área anda na origem (px)
            let (idx, new, shift) = match i {
                1 => {
                    let n =
                        (get(C_RIGHT) - dl.x / w * 100.0).clamp(0.0, 99.0 - get(C_LEFT).min(99.0));
                    (C_RIGHT, n, vec2((get(C_RIGHT) - n) / 100.0 * w * 0.5, 0.0))
                }
                3 => {
                    let n =
                        (get(C_LEFT) + dl.x / w * 100.0).clamp(0.0, 99.0 - get(C_RIGHT).min(99.0));
                    (C_LEFT, n, vec2((n - get(C_LEFT)) / 100.0 * w * 0.5, 0.0))
                }
                0 => {
                    let n =
                        (get(C_TOP) + dl.y / h * 100.0).clamp(0.0, 99.0 - get(C_BOTTOM).min(99.0));
                    (C_TOP, n, vec2(0.0, (n - get(C_TOP)) / 100.0 * h * 0.5))
                }
                _ => {
                    let n =
                        (get(C_BOTTOM) - dl.y / h * 100.0).clamp(0.0, 99.0 - get(C_TOP).min(99.0));
                    (
                        C_BOTTOM,
                        n,
                        vec2(0.0, (get(C_BOTTOM) - n) / 100.0 * h * 0.5),
                    )
                }
            };
            // a âncora fica parada: o deslocamento compensa o centro girado
            let comp = off + rot(shift, angle) - shift;
            vec![
                (idx, new),
                (C_OFF_X, (comp.x / w).clamp(-1.0, 1.0)),
                (C_OFF_Y, (comp.y / h).clamp(-1.0, 1.0)),
            ]
        }
    }
}

// ---------------------------------------------------------------------------
// Bézier Masking
// ---------------------------------------------------------------------------

/// Máscara Bézier na tela: caixa envolvente, centro, vértices e alças de tangente.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MaskGeom {
    /// Caixa envolvente: superior esquerdo, superior direito, inferior direito, inferior esquerdo.
    pub corners: [Pos2; 4],
    pub center: Pos2,
    pub ring: f32,
    pub points: Vec<Pos2>,
    pub handles_in: Vec<Option<Pos2>>,
    pub handles_out: Vec<Option<Pos2>>,
}

fn to_screen(img: Rect, p: [f32; 2]) -> Pos2 {
    img.min + vec2(p[0] * img.width(), p[1] * img.height())
}

fn has_tangent(h: [f32; 2]) -> bool {
    h[0].is_finite() && h[1].is_finite() && (h[0].abs() > 1e-4 || h[1].abs() > 1e-4)
}

pub(crate) fn mask_geom(path: &MaskPath, img: Rect) -> Option<MaskGeom> {
    let (lo, hi) = path.bounds()?;
    let (a, b) = (to_screen(img, lo), to_screen(img, hi));
    let handles_in = path
        .vertices
        .iter()
        .map(|v| {
            has_tangent(v.handle_in).then(|| {
                to_screen(
                    img,
                    [v.point[0] + v.handle_in[0], v.point[1] + v.handle_in[1]],
                )
            })
        })
        .collect();
    let handles_out = path
        .vertices
        .iter()
        .map(|v| {
            has_tangent(v.handle_out).then(|| {
                to_screen(
                    img,
                    [v.point[0] + v.handle_out[0], v.point[1] + v.handle_out[1]],
                )
            })
        })
        .collect();
    Some(MaskGeom {
        corners: [a, Pos2::new(b.x, a.y), b, Pos2::new(a.x, b.y)],
        center: mid(a, b),
        ring: ((b.x - a.x).abs().min((b.y - a.y).abs()) * 0.3).max(0.0),
        points: path
            .vertices
            .iter()
            .map(|v| to_screen(img, v.point))
            .collect(),
        handles_in,
        handles_out,
    })
}

/// O que está sob o ponteiro na máscara.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MaskHit {
    HandleIn(usize),
    HandleOut(usize),
    Point(usize),
    Corner(usize),
    /// Meio do lado `i` da caixa: 0 topo, 1 direita, 2 base, 3 esquerda.
    Edge(usize),
    Rotate,
    Inside,
}

pub(crate) fn mask_hit(g: &MaskGeom, path: &MaskPath, img: Rect, p: Pos2) -> Option<MaskHit> {
    if !finite(p) {
        return None;
    }
    if let Some(i) = g
        .handles_in
        .iter()
        .position(|h| h.is_some_and(|q| q.distance(p) <= HIT))
    {
        return Some(MaskHit::HandleIn(i));
    }
    if let Some(i) = g
        .handles_out
        .iter()
        .position(|h| h.is_some_and(|q| q.distance(p) <= HIT))
    {
        return Some(MaskHit::HandleOut(i));
    }
    if let Some(i) = g.points.iter().position(|q| q.distance(p) <= HIT) {
        return Some(MaskHit::Point(i));
    }
    if let Some(i) = (0..4).find(|&i| g.corners[i].distance(p) <= HIT) {
        return Some(MaskHit::Corner(i));
    }
    if let Some(i) = (0..4).find(|&i| mid(g.corners[i], g.corners[(i + 1) % 4]).distance(p) <= HIT)
    {
        return Some(MaskHit::Edge(i));
    }
    if g.ring > RING_HIT && (g.center.distance(p) - g.ring).abs() <= RING_HIT {
        return Some(MaskHit::Rotate);
    }
    let n = [
        (p.x - img.min.x) / img.width().max(1.0),
        (p.y - img.min.y) / img.height().max(1.0),
    ];
    path.contains_point(n).then_some(MaskHit::Inside)
}

/// A máscara depois de arrastar `hit` de `from` até `to`, partindo de `path`.
pub(crate) fn mask_drag(
    path: &MaskPath,
    img: Rect,
    hit: MaskHit,
    from: Pos2,
    to: Pos2,
) -> Option<MaskPath> {
    let (w, h) = (img.width().max(1.0), img.height().max(1.0));
    let d = to - from;
    if !d.x.is_finite() || !d.y.is_finite() {
        return None;
    }
    let g = mask_geom(path, img)?;
    let c = [(g.center.x - img.min.x) / w, (g.center.y - img.min.y) / h];
    let mut out = path.clone();
    match hit {
        MaskHit::Inside => out.translate(d.x / w, d.y / h),
        MaskHit::HandleIn(i) => {
            let v = out.vertices.get_mut(i)?;
            v.handle_in = [
                (v.handle_in[0] + d.x / w).clamp(-2.0, 2.0),
                (v.handle_in[1] + d.y / h).clamp(-2.0, 2.0),
            ];
        }
        MaskHit::HandleOut(i) => {
            let v = out.vertices.get_mut(i)?;
            v.handle_out = [
                (v.handle_out[0] + d.x / w).clamp(-2.0, 2.0),
                (v.handle_out[1] + d.y / h).clamp(-2.0, 2.0),
            ];
        }
        MaskHit::Point(i) => {
            let v = out.vertices.get_mut(i)?;
            v.point = [
                (v.point[0] + d.x / w).clamp(-2.0, 3.0),
                (v.point[1] + d.y / h).clamp(-2.0, 3.0),
            ];
        }
        MaskHit::Corner(_) => {
            let r0 = from.distance(g.center);
            if r0 < 1.0 {
                return None;
            }
            let k = to.distance(g.center) / r0;
            out.scale_about(c, k, k);
        }
        MaskHit::Edge(i) => {
            let horizontal = i % 2 == 1;
            let (a0, a1) = if horizontal {
                ((from.x - g.center.x).abs(), (to.x - g.center.x).abs())
            } else {
                ((from.y - g.center.y).abs(), (to.y - g.center.y).abs())
            };
            if a0 < 1.0 {
                return None;
            }
            let k = a1 / a0;
            if horizontal {
                out.scale_about(c, k, 1.0);
            } else {
                out.scale_about(c, 1.0, k);
            }
        }
        MaskHit::Rotate => {
            let deg = turned(0.0, g.center, from, to);
            out.rotate_in_frame(c, deg, w, h);
        }
    }
    Some(out)
}

/// Puxa tangentes Bézier simétricas a partir de um vértice (`Shift + arrastar`).
pub(crate) fn mask_drag_symmetric_tangents(
    path: &MaskPath,
    img: Rect,
    idx: usize,
    from: Pos2,
    to: Pos2,
) -> Option<MaskPath> {
    let (w, h) = (img.width().max(1.0), img.height().max(1.0));
    let d = to - from;
    if !d.x.is_finite() || !d.y.is_finite() {
        return None;
    }
    let mut out = path.clone();
    let v = out.vertices.get_mut(idx)?;
    let dx = (d.x / w).clamp(-2.0, 2.0);
    let dy = (d.y / h).clamp(-2.0, 2.0);
    v.handle_out = [dx, dy];
    v.handle_in = [-dx, -dy];
    Some(out)
}

// ---------------------------------------------------------------------------
// Efeitos com ponto focal (X, Y) e raio opcional (LensFlare, LightRays,
// CookieCutter, RadialBlur, RadialPixelate) e efeitos com raio central
// (Swirl, PinchPunch, Spherize, Vignette)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PointFxSpec {
    pub x_idx: usize,
    pub y_idx: usize,
    pub default_x: f32,
    pub default_y: f32,
    /// `(param_idx, min, max, default, screen_scale)` — raio relativo a `min(w, h) * screen_scale`.
    pub radius: Option<(usize, f32, f32, f32, f32)>,
}

pub(crate) fn point_fx_spec(kind: FxKind) -> Option<PointFxSpec> {
    Some(match kind {
        FxKind::LensFlare => PointFxSpec {
            x_idx: 0,
            y_idx: 1,
            default_x: 0.3,
            default_y: 0.3,
            radius: Some((3, 0.01, 1.0, 0.2, 0.5)),
        },
        FxKind::LightRays => PointFxSpec {
            x_idx: 0,
            y_idx: 1,
            default_x: 0.5,
            default_y: 0.5,
            radius: Some((2, 0.0, 1.0, 0.4, 0.5)),
        },
        FxKind::CookieCutter => PointFxSpec {
            x_idx: 2,
            y_idx: 3,
            default_x: 0.5,
            default_y: 0.5,
            radius: Some((1, 0.0, 2.0, 0.5, 0.5)),
        },
        FxKind::RadialBlur => PointFxSpec {
            x_idx: 1,
            y_idx: 2,
            default_x: 0.5,
            default_y: 0.5,
            radius: None,
        },
        FxKind::RadialPixelate => PointFxSpec {
            x_idx: 2,
            y_idx: 3,
            default_x: 0.5,
            default_y: 0.5,
            radius: None,
        },
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PointFxHit {
    Center,
    Radius,
}

pub(crate) fn point_fx_center(v: &[f32], spec: PointFxSpec, img: Rect) -> Pos2 {
    let x = val(v, spec.x_idx, spec.default_x).clamp(0.0, 1.0);
    let y = val(v, spec.y_idx, spec.default_y).clamp(0.0, 1.0);
    pos2(img.left() + x * img.width(), img.top() + y * img.height())
}

pub(crate) fn point_fx_radius_px(v: &[f32], spec: PointFxSpec, img: Rect) -> Option<f32> {
    let (idx, lo, hi, def, scale) = spec.radius?;
    let r = val(v, idx, def).clamp(lo, hi);
    let base = img.width().min(img.height()).max(1.0);
    Some((r * base * scale).max(6.0))
}

pub(crate) fn point_fx_hit(v: &[f32], spec: PointFxSpec, img: Rect, p: Pos2) -> Option<PointFxHit> {
    if !finite(p) {
        return None;
    }
    let c = point_fx_center(v, spec, img);
    if c.distance(p) <= HIT + 4.0 {
        return Some(PointFxHit::Center);
    }
    if let Some(r_px) = point_fx_radius_px(v, spec, img) {
        if (c.distance(p) - r_px).abs() <= RING_HIT + 2.0 {
            return Some(PointFxHit::Radius);
        }
    }
    None
}

pub(crate) fn point_fx_drag(
    v: &[f32],
    spec: PointFxSpec,
    img: Rect,
    hit: PointFxHit,
    to: Pos2,
) -> Vec<(usize, f32)> {
    if !finite(to) {
        return Vec::new();
    }
    let (w, h) = (img.width().max(1.0), img.height().max(1.0));
    match hit {
        PointFxHit::Center => vec![
            (spec.x_idx, ((to.x - img.left()) / w).clamp(0.0, 1.0)),
            (spec.y_idx, ((to.y - img.top()) / h).clamp(0.0, 1.0)),
        ],
        PointFxHit::Radius => {
            let Some((idx, lo, hi, _, scale)) = spec.radius else {
                return Vec::new();
            };
            let c = point_fx_center(v, spec, img);
            let base = (w.min(h) * scale).max(1.0);
            let r = (c.distance(to) / base).clamp(lo, hi);
            vec![(idx, r)]
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RadiusFxSpec {
    pub radius_idx: usize,
    pub min: f32,
    pub max: f32,
    pub default: f32,
}

pub(crate) fn radius_fx_spec(kind: FxKind) -> Option<RadiusFxSpec> {
    Some(match kind {
        FxKind::Swirl | FxKind::PinchPunch | FxKind::Spherize => RadiusFxSpec {
            radius_idx: 1,
            min: 0.05,
            max: 1.5,
            default: 0.5,
        },
        FxKind::Vignette => RadiusFxSpec {
            radius_idx: 1,
            min: 0.1,
            max: 1.5,
            default: 0.8,
        },
        _ => return None,
    })
}

pub(crate) fn radius_fx_drag(spec: RadiusFxSpec, img: Rect, to: Pos2) -> Vec<(usize, f32)> {
    if !finite(to) {
        return Vec::new();
    }
    let base = (img.width().min(img.height()) * 0.5).max(1.0);
    let r = (img.center().distance(to) / base).clamp(spec.min, spec.max);
    vec![(spec.radius_idx, r)]
}

// ---------------------------------------------------------------------------
// Conta-gotas (Eyedropper) na Prévia para ChromaKeyer, WhiteBalance e
// ColorCorrectorSecondary
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EyedropperMode {
    ChromaKey,
    WhiteBalance,
    SecondaryHue,
}

pub(crate) fn eyedropper_fx_mode(kind: FxKind) -> Option<EyedropperMode> {
    match kind {
        FxKind::ChromaKeyer => Some(EyedropperMode::ChromaKey),
        FxKind::WhiteBalance => Some(EyedropperMode::WhiteBalance),
        FxKind::ColorCorrectorSecondary => Some(EyedropperMode::SecondaryHue),
        _ => None,
    }
}

pub(crate) fn eyedropper_updates(mode: EyedropperMode, rgba: [u8; 4]) -> Vec<(usize, f32)> {
    let r = f32::from(rgba[0]) / 255.0;
    let g = f32::from(rgba[1]) / 255.0;
    let b = f32::from(rgba[2]) / 255.0;
    match mode {
        EyedropperMode::ChromaKey => vec![(0, r), (1, g), (2, b)],
        EyedropperMode::WhiteBalance => vec![
            (0, r.clamp(0.05, 1.0)),
            (1, g.clamp(0.05, 1.0)),
            (2, b.clamp(0.05, 1.0)),
        ],
        EyedropperMode::SecondaryHue => vec![(0, rgb_to_hue_deg(r, g, b))],
    }
}

// ---------------------------------------------------------------------------
// Controles interativos na Prévia para efeitos de terceiros (OpenFX / OFX)
// ---------------------------------------------------------------------------

/// Limite de alças 2D simultâneas de um plug-in OFX de terceiros (§0.4).
pub(crate) const MAX_OFX_INTERACT_POINTS: usize = 16;

/// Espaço de coordenadas de um parâmetro 2D OpenFX (`Double2D` / `Integer2D`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OfxCoordSpace {
    /// Normalizado `0.0..=1.0` com eixo Y OpenFX de baixo para cima (`0` = base, `1` = topo).
    Normalized,
    /// Canônico/pixels `0..proj_w`, `0..proj_h` com eixo Y OpenFX de baixo para cima.
    Pixel,
}

/// Detecta se um parâmetro OFX representa um ponto 2D posicionável na Prévia
/// e qual o seu espaço de coordenadas (conforme `ofxParam.h`).
pub(crate) fn ofx_param_coord_space(info: &OfxParamInfo) -> Option<OfxCoordSpace> {
    if info.default.len() != 2 {
        return None;
    }
    match info.kind.as_str() {
        "Integer2D" => Some(OfxCoordSpace::Pixel),
        "Double2D" => {
            let dt = info.double_type.to_ascii_lowercase();
            if dt.contains("normalised") {
                return Some(OfxCoordSpace::Normalized);
            }
            if dt.contains("absolute") || dt == "xy" {
                return Some(OfxCoordSpace::Pixel);
            }
            if dt.contains("scale") || dt.contains("size") {
                return None;
            }
            let max_v = info.max.filter(|v| v.is_finite()).unwrap_or(1.0);
            let def_big = info.default.iter().any(|v| v.is_finite() && v.abs() > 2.0);
            if max_v > 2.0 || def_big {
                Some(OfxCoordSpace::Pixel)
            } else {
                Some(OfxCoordSpace::Normalized)
            }
        }
        _ => None,
    }
}

/// Converte o valor `[x, y]` de um parâmetro 2D OpenFX para posição na tela em `img`.
pub(crate) fn ofx_point_to_screen(
    vals: &[f64],
    space: OfxCoordSpace,
    proj_w: u32,
    proj_h: u32,
    img: Rect,
) -> Option<Pos2> {
    let (x, y) = (*vals.first()?, *vals.get(1)?);
    if !x.is_finite() || !y.is_finite() {
        return None;
    }
    let (nx, ny_ofx) = match space {
        OfxCoordSpace::Normalized => (x as f32, y as f32),
        OfxCoordSpace::Pixel => (
            (x / f64::from(proj_w.max(1))) as f32,
            (y / f64::from(proj_h.max(1))) as f32,
        ),
    };
    let sx = img.left() + nx.clamp(-0.5, 1.5) * img.width();
    // OpenFX usa origem na base esquerda (Y cresce para cima).
    let sy = img.bottom() - ny_ofx.clamp(-0.5, 1.5) * img.height();
    let p = pos2(sx, sy);
    finite(p).then_some(p)
}

/// Converte uma posição normalizada na tela `[nx_top, ny_top]` (`0..=1`, Y para baixo)
/// para o par de valores OpenFX respeitando o espaço de coordenadas e limites do descritor.
pub(crate) fn ofx_norm_to_values(
    norm_top: [f32; 2],
    space: OfxCoordSpace,
    info: &OfxParamInfo,
    proj_w: u32,
    proj_h: u32,
) -> Vec<f64> {
    let nx = if norm_top[0].is_finite() {
        f64::from(norm_top[0].clamp(0.0, 1.0))
    } else {
        0.5
    };
    let ny_ofx = if norm_top[1].is_finite() {
        1.0 - f64::from(norm_top[1].clamp(0.0, 1.0))
    } else {
        0.5
    };
    let (mut vx, mut vy) = match space {
        OfxCoordSpace::Normalized => (nx, ny_ofx),
        OfxCoordSpace::Pixel => (
            nx * f64::from(proj_w.max(1)),
            ny_ofx * f64::from(proj_h.max(1)),
        ),
    };
    if let (Some(lo), Some(hi)) = (info.min, info.max) {
        if lo.is_finite() && hi.is_finite() && lo <= hi {
            vx = vx.clamp(lo, hi);
            vy = vy.clamp(lo, hi);
        }
    }
    if info.kind.starts_with("Integer") {
        vx = vx.round();
        vy = vy.round();
    }
    vec![vx, vy]
}

/// Converte um pixel RGBA amostrado para os valores de um parâmetro OFX `RGB` ou `RGBA`.
pub(crate) fn ofx_eyedropper_values(
    kind: &str,
    rgba: [u8; 4],
    existing: &[f64],
) -> Option<Vec<f64>> {
    let r = f64::from(rgba[0]) / 255.0;
    let g = f64::from(rgba[1]) / 255.0;
    let b = f64::from(rgba[2]) / 255.0;
    match kind {
        "RGB" => Some(vec![r, g, b]),
        "RGBA" => {
            let a = existing
                .get(3)
                .copied()
                .filter(|v| v.is_finite())
                .unwrap_or(1.0)
                .clamp(0.0, 1.0);
            Some(vec![r, g, b, a])
        }
        _ => None,
    }
}

#[derive(Clone, Copy)]
enum OfxInteractTarget {
    FxChain {
        target: FxTarget,
        slot: usize,
        fx_id: Id,
        local_t: Ticks,
    },
    GenMedia {
        media_id: Id,
        local_t: Ticks,
    },
}

impl OfxInteractTarget {
    fn fx_id(self) -> Id {
        match self {
            Self::FxChain { fx_id, .. } => fx_id,
            Self::GenMedia { media_id, .. } => media_id,
        }
    }
    fn local_t(self) -> Ticks {
        match self {
            Self::FxChain { local_t, .. } | Self::GenMedia { local_t, .. } => local_t,
        }
    }
}

// ---------------------------------------------------------------------------
// Desenho e interação
// ---------------------------------------------------------------------------

fn draw_frame(p: &egui::Painter, pts: &[Pos2], col: Color32) {
    let mut ring: Vec<Pos2> = pts.to_vec();
    if let Some(&first) = pts.first() {
        ring.push(first);
    }
    p.add(Shape::line(
        ring.clone(),
        Stroke::new(3.0_f32, Color32::from_black_alpha(150)),
    ));
    p.add(Shape::line(ring, Stroke::new(1.5_f32, col)));
}

fn draw_handle(p: &egui::Painter, at: Pos2, anchor: bool) {
    let r = Rect::from_center_size(at, vec2(7.0, 7.0));
    p.rect_filled(r, 0.0, Color32::WHITE);
    p.rect_stroke(
        r,
        0.0,
        Stroke::new(1.0_f32, Color32::from_gray(30)),
        egui::StrokeKind::Inside,
    );
    if anchor {
        // âncora do Crop: ponto preto no meio da alça
        p.circle_filled(at, 1.8, Color32::BLACK);
    }
}

fn draw_ring(p: &egui::Painter, c: Pos2, r: f32, col: Color32) {
    if r > RING_HIT {
        p.circle_stroke(c, r, Stroke::new(3.0_f32, Color32::from_black_alpha(150)));
        p.circle_stroke(c, r, Stroke::new(1.0_f32, col));
    }
}

/// Arraste em andamento: o que foi pego, onde começou e o estado de então.
#[derive(Clone, Debug)]
struct FxDrag<H> {
    hit: H,
    from: Pos2,
    start: Vec<f32>,
    start_path: Option<MaskPath>,
}

impl App {
    /// Efeito `kind` selecionado na janela de efeitos de um evento sob o
    /// cursor ou de uma trilha, ligado, com o tempo local.
    pub(crate) fn active_fx(
        &mut self,
        kind: FxKind,
    ) -> Option<(FxTarget, usize, Ticks, FxInstance)> {
        let target = self.dlg.fx_target?;
        let slot = self.dlg.fx_selected_slot?;
        let local_t = match target {
            FxTarget::Event(id) => {
                let e = self.project.event(id)?;
                if self.cursor < e.start || self.cursor > e.start + e.length {
                    return None;
                }
                self.cursor - e.start
            }
            FxTarget::Track(_) | FxTarget::MasterVideo => self.cursor,
            _ => return None,
        };
        let fx = self.fx_chain_mut(target)?.get(slot)?;
        (fx.kind == kind && fx.enabled).then(|| (target, slot, local_t, fx.clone()))
    }

    /// Encaixa uma coordenada normalizada `0..=1` nas guias da prévia, grade e centro.
    pub(crate) fn snap_preview_norm(
        &mut self,
        img: Rect,
        norm: [f32; 2],
        bypass: bool,
    ) -> [f32; 2] {
        if bypass || !self.prefs.safe_guides.snap_to_guides {
            self.preview_snap_feedback = (None, None);
            return norm;
        }
        let g = &self.prefs.safe_guides;
        let grid = (self.opts.safe_areas && g.grid).then_some((g.grid_v, g.grid_h));
        let center = self.opts.safe_areas && (g.center_cross || g.grid);
        let tol_x = 8.0 / img.width().max(1.0);
        let tol_y = 8.0 / img.height().max(1.0);
        let res = snap_point_in_frame(
            norm,
            &self.preview_guides.guides,
            grid,
            center,
            tol_x,
            tol_y,
        );
        self.preview_snap_feedback = (res.snap_x, res.snap_y);
        res.pos
    }

    /// Controles do efeito selecionado na janela de efeitos (e títulos/texto)
    /// sobre o quadro desenhado em `img`.
    pub(crate) fn fx_interacts(&mut self, ui: &mut egui::Ui, img: Rect) {
        self.preview_snap_feedback = (None, None);
        if !self.prefs.safe_guides.fx_interacts {
            return;
        }
        let kind = self
            .dlg
            .fx_target
            .zip(self.dlg.fx_selected_slot)
            .and_then(|(t, s)| self.fx_chain_mut(t)?.get(s).map(|f| f.kind));
        match kind {
            Some(FxKind::Crop) => self.crop_interacts(ui, img),
            Some(FxKind::BezierMasking) => self.mask_interacts(ui, img),
            Some(FxKind::PictureInPicture) => self.pip_interacts(ui, img),
            Some(FxKind::Ofx) => self.ofx_fx_interacts(ui, img),
            Some(k) if point_fx_spec(k).is_some() => self.point_fx_interacts(ui, img, k),
            Some(k) if radius_fx_spec(k).is_some() => self.radius_fx_interacts(ui, img, k),
            Some(k) if eyedropper_fx_mode(k).is_some() => self.eyedropper_fx_interacts(ui, img, k),
            _ => {
                if !self.ofx_gen_interacts(ui, img) {
                    self.text_interacts(ui, img);
                }
            }
        }
    }

    fn crop_interacts(&mut self, ui: &mut egui::Ui, img: Rect) {
        let drag_id = ui.id().with("crop_interact_drag");
        let Some((target, slot, local_t, fx)) = self.active_fx(FxKind::Crop) else {
            ui.data_mut(|d| d.remove::<FxDrag<CropHit>>(drag_id));
            return;
        };
        let vals = fx.values(local_t);
        let g = crop_geom(&vals, img);
        let area = Rect::from_points(&g.corners)
            .expand(HIT + 2.0)
            .intersect(ui.clip_rect());
        if !area.is_positive() {
            return;
        }
        let resp = ui.interact(area, ui.id().with("crop_interact"), Sense::click_and_drag());
        let pointer = resp.hover_pos().or_else(|| resp.interact_pointer_pos());
        let mut drag: Option<FxDrag<CropHit>> = ui.data(|d| d.get_temp(drag_id));
        if resp.drag_started() {
            let from = ui.input(|i| i.pointer.press_origin()).or(pointer);
            drag = from.and_then(|from| {
                crop_hit(&g, from).map(|hit| FxDrag {
                    hit,
                    from,
                    start: vals.clone(),
                    start_path: None,
                })
            });
        }
        if let (Some(dg), true, Some(to)) = (drag.as_ref(), resp.dragged(), pointer) {
            let mut updates = crop_drag(&dg.start, img, dg.hit, dg.from, to);
            if dg.hit == CropHit::Inside && updates.len() == 2 {
                let alt = ui.input(|i| i.modifiers.alt);
                let g0 = crop_geom(&dg.start, img);
                let base_cx = (g0.center.x - img.left()) / img.width().max(1.0)
                    - val(&dg.start, C_OFF_X, 0.0);
                let base_cy = (g0.center.y - img.top()) / img.height().max(1.0)
                    - val(&dg.start, C_OFF_Y, 0.0);
                let raw_c = [base_cx + updates[0].1, base_cy + updates[1].1];
                let snapped = self.snap_preview_norm(img, raw_c, alt);
                updates[0].1 = (snapped[0] - base_cx).clamp(-1.0, 1.0);
                updates[1].1 = (snapped[1] - base_cy).clamp(-1.0, 1.0);
            }
            self.write_fx_params(target, slot, local_t, &updates);
        }
        if resp.drag_stopped() {
            drag = None;
        }
        match &drag {
            Some(dg) => ui.data_mut(|d| d.insert_temp(drag_id, dg.clone())),
            None => ui.data_mut(|d| d.remove::<FxDrag<CropHit>>(drag_id)),
        }
        let hover = pointer.and_then(|p| crop_hit(&g, p));
        let active = drag.as_ref().map(|d| d.hit);
        if let Some(h) = active.or(hover) {
            self.interact_cursor(ui, h == CropHit::Rotate);
        }
        let col = match active {
            Some(CropHit::Inside) => MOVE_COL,
            Some(CropHit::Rotate) => TURN_COL,
            Some(CropHit::Edge(_)) => SIZE_COL,
            None => IDLE_COL,
        };
        let p = ui.painter_at(ui.clip_rect());
        draw_frame(&p, &g.corners, col);
        draw_ring(
            &p,
            g.center,
            g.ring,
            if active == Some(CropHit::Rotate) {
                col
            } else {
                IDLE_COL
            },
        );
        let anchor = match active {
            Some(CropHit::Edge(i)) => Some((i + 2) % 4),
            _ => None,
        };
        for i in 0..4 {
            draw_handle(&p, crop_edge_mid(&g, i), anchor == Some(i));
        }
    }

    fn mask_interacts(&mut self, ui: &mut egui::Ui, img: Rect) {
        let drag_id = ui.id().with("mask_interact_drag");
        let Some((target, slot, local_t, fx)) = self.active_fx(FxKind::BezierMasking) else {
            ui.data_mut(|d| d.remove::<FxDrag<MaskHit>>(drag_id));
            return;
        };
        let Some(md) = fx.bezier_mask.as_deref() else {
            return;
        };
        let (path, feather, opacity, expansion) = md.evaluate_at(local_t);
        let Some(g) = mask_geom(&path, img) else {
            return;
        };
        let mut pts: Vec<Pos2> = g.corners.to_vec();
        pts.extend(g.points.iter().copied());
        pts.extend(g.handles_in.iter().flatten().copied());
        pts.extend(g.handles_out.iter().flatten().copied());
        let area = Rect::from_points(&pts)
            .expand(HIT + 2.0)
            .intersect(ui.clip_rect());
        if !area.is_positive() {
            return;
        }
        let resp = ui.interact(area, ui.id().with("mask_interact"), Sense::click_and_drag());
        let pointer = resp.hover_pos().or_else(|| resp.interact_pointer_pos());
        let mut drag: Option<FxDrag<MaskHit>> = ui.data(|d| d.get_temp(drag_id));
        if resp.drag_started() {
            let from = ui.input(|i| i.pointer.press_origin()).or(pointer);
            drag = from.and_then(|from| {
                mask_hit(&g, &path, img, from).map(|hit| FxDrag {
                    hit,
                    from,
                    start: Vec::new(),
                    start_path: Some(path.clone()),
                })
            });
        }
        if let (Some(dg), true, Some(to)) = (drag.as_ref(), resp.dragged(), pointer) {
            let shift = ui.input(|i| i.modifiers.shift);
            let new_path = dg.start_path.as_ref().and_then(|sp| match dg.hit {
                MaskHit::Point(idx) if shift => {
                    mask_drag_symmetric_tangents(sp, img, idx, dg.from, to)
                }
                _ => mask_drag(sp, img, dg.hit, dg.from, to),
            });
            if let Some(np) = new_path {
                let tol = Ticks((self.project.settings.frame_dur().0 / 2).max(1));
                let wrote = self
                    .fx_chain_mut(target)
                    .and_then(|c| c.get_mut(slot))
                    .and_then(|f| f.bezier_mask.as_deref_mut())
                    .map(|m| m.set_at(local_t, tol, np, feather, opacity, expansion))
                    .is_some();
                if wrote {
                    self.dialog_change();
                }
            }
        }
        if resp.drag_stopped() {
            drag = None;
        }
        match &drag {
            Some(dg) => ui.data_mut(|d| d.insert_temp(drag_id, dg.clone())),
            None => ui.data_mut(|d| d.remove::<FxDrag<MaskHit>>(drag_id)),
        }
        let hover = pointer.and_then(|p| mask_hit(&g, &path, img, p));
        let active = drag.as_ref().map(|d| d.hit);
        if let Some(h) = active.or(hover) {
            self.interact_cursor(ui, h == MaskHit::Rotate);
        }
        let col = match active {
            Some(MaskHit::Inside) => MOVE_COL,
            Some(MaskHit::Rotate) => TURN_COL,
            Some(
                MaskHit::Point(_)
                | MaskHit::HandleIn(_)
                | MaskHit::HandleOut(_)
                | MaskHit::Corner(_)
                | MaskHit::Edge(_),
            ) => SIZE_COL,
            None => IDLE_COL,
        };
        let p = ui.painter_at(ui.clip_rect());
        let outline: Vec<Pos2> = path
            .flatten(16)
            .into_iter()
            .map(|q| to_screen(img, q))
            .collect();
        if outline.len() >= 2 {
            draw_frame(&p, &outline, IDLE_COL);
        }
        draw_frame(&p, &g.corners, col);
        draw_ring(
            &p,
            g.center,
            g.ring,
            if active == Some(MaskHit::Rotate) {
                col
            } else {
                IDLE_COL
            },
        );
        for i in 0..4 {
            draw_handle(&p, g.corners[i], false);
            draw_handle(&p, mid(g.corners[i], g.corners[(i + 1) % 4]), false);
        }
        let tan_col = Color32::from_rgb(90, 210, 255);
        for (i, &q) in g.points.iter().enumerate() {
            if let Some(hi) = g.handles_in.get(i).copied().flatten() {
                p.line_segment([q, hi], Stroke::new(1.0_f32, tan_col));
                p.circle_filled(hi, 3.0, tan_col);
                p.circle_stroke(hi, 3.0, Stroke::new(1.0_f32, Color32::from_gray(25)));
            }
            if let Some(ho) = g.handles_out.get(i).copied().flatten() {
                p.line_segment([q, ho], Stroke::new(1.0_f32, tan_col));
                p.circle_filled(ho, 3.0, tan_col);
                p.circle_stroke(ho, 3.0, Stroke::new(1.0_f32, Color32::from_gray(25)));
            }
            p.circle_filled(q, 3.5, Color32::from_rgb(255, 200, 60));
            p.circle_stroke(q, 3.5, Stroke::new(1.0_f32, Color32::from_gray(30)));
        }
    }

    fn point_fx_interacts(&mut self, ui: &mut egui::Ui, img: Rect, kind: FxKind) {
        let drag_id = ui.id().with(("point_fx_interact_drag", kind as u32));
        let Some(spec) = point_fx_spec(kind) else {
            return;
        };
        let Some((target, slot, local_t, fx)) = self.active_fx(kind) else {
            ui.data_mut(|d| d.remove::<PointFxHit>(drag_id));
            return;
        };
        let vals = fx.values(local_t);
        let center = point_fx_center(&vals, spec, img);
        let rad = point_fx_radius_px(&vals, spec, img);
        let area = img.expand(HIT + 4.0).intersect(ui.clip_rect());
        if !area.is_positive() {
            return;
        }
        let resp = ui.interact(
            area,
            ui.id().with(("point_fx_interact", kind as u32)),
            Sense::click_and_drag(),
        );
        let pointer = resp.hover_pos().or_else(|| resp.interact_pointer_pos());
        let mut active: Option<PointFxHit> = ui.data(|d| d.get_temp(drag_id));
        if resp.drag_started() {
            let from = ui.input(|i| i.pointer.press_origin()).or(pointer);
            active = from.and_then(|f| point_fx_hit(&vals, spec, img, f));
        }
        if let (Some(hit), true, Some(to)) = (active, resp.dragged(), pointer) {
            let mut updates = point_fx_drag(&vals, spec, img, hit, to);
            if hit == PointFxHit::Center && updates.len() == 2 {
                let alt = ui.input(|i| i.modifiers.alt);
                let snapped = self.snap_preview_norm(img, [updates[0].1, updates[1].1], alt);
                updates[0].1 = snapped[0].clamp(0.0, 1.0);
                updates[1].1 = snapped[1].clamp(0.0, 1.0);
            }
            self.write_fx_params(target, slot, local_t, &updates);
        }
        if resp.drag_stopped() {
            active = None;
        }
        match active {
            Some(h) => ui.data_mut(|d| d.insert_temp(drag_id, h)),
            None => ui.data_mut(|d| d.remove::<PointFxHit>(drag_id)),
        }
        let hover = pointer.and_then(|p| point_fx_hit(&vals, spec, img, p));
        if active.or(hover).is_some() {
            self.interact_cursor(ui, false);
        }
        let p = ui.painter_at(ui.clip_rect());
        if let Some(r_px) = rad {
            let r_col = if active == Some(PointFxHit::Radius) {
                SIZE_COL
            } else {
                IDLE_COL
            };
            draw_ring(&p, center, r_px, r_col);
            draw_handle(&p, center + vec2(r_px, 0.0), false);
        }
        let c_col = if active == Some(PointFxHit::Center) {
            MOVE_COL
        } else {
            Color32::from_rgb(255, 215, 70)
        };
        let arm = 12.0;
        let sh = Stroke::new(3.0_f32, Color32::from_black_alpha(160));
        let fg = Stroke::new(1.5_f32, c_col);
        p.line_segment([center - vec2(arm, 0.0), center + vec2(arm, 0.0)], sh);
        p.line_segment([center - vec2(0.0, arm), center + vec2(0.0, arm)], sh);
        p.line_segment([center - vec2(arm, 0.0), center + vec2(arm, 0.0)], fg);
        p.line_segment([center - vec2(0.0, arm), center + vec2(0.0, arm)], fg);
        p.circle_stroke(center, 5.5, sh);
        p.circle_stroke(center, 5.5, fg);
    }

    fn radius_fx_interacts(&mut self, ui: &mut egui::Ui, img: Rect, kind: FxKind) {
        let drag_id = ui.id().with(("radius_fx_interact_drag", kind as u32));
        let Some(spec) = radius_fx_spec(kind) else {
            return;
        };
        let Some((target, slot, local_t, fx)) = self.active_fx(kind) else {
            ui.data_mut(|d| d.remove::<bool>(drag_id));
            return;
        };
        let vals = fx.values(local_t);
        let center = img.center();
        let base = (img.width().min(img.height()) * 0.5).max(1.0);
        let r_px =
            (val(&vals, spec.radius_idx, spec.default).clamp(spec.min, spec.max) * base).max(8.0);
        let area = img.expand(HIT + 4.0).intersect(ui.clip_rect());
        if !area.is_positive() {
            return;
        }
        let resp = ui.interact(
            area,
            ui.id().with(("radius_fx_interact", kind as u32)),
            Sense::click_and_drag(),
        );
        let pointer = resp.hover_pos().or_else(|| resp.interact_pointer_pos());
        let near_ring = |p: Pos2| finite(p) && (center.distance(p) - r_px).abs() <= RING_HIT + 3.0;
        let mut dragging: bool = ui.data(|d| d.get_temp(drag_id)).unwrap_or(false);
        if resp.drag_started() {
            let from = ui.input(|i| i.pointer.press_origin()).or(pointer);
            dragging = from.is_some_and(near_ring);
        }
        if dragging && resp.dragged() {
            if let Some(to) = pointer {
                let updates = radius_fx_drag(spec, img, to);
                self.write_fx_params(target, slot, local_t, &updates);
            }
        }
        if resp.drag_stopped() {
            dragging = false;
        }
        ui.data_mut(|d| d.insert_temp(drag_id, dragging));
        if dragging || pointer.is_some_and(near_ring) {
            self.interact_cursor(ui, false);
        }
        let col = if dragging { SIZE_COL } else { IDLE_COL };
        let p = ui.painter_at(ui.clip_rect());
        draw_ring(&p, center, r_px, col);
        for d in [
            vec2(r_px, 0.0),
            vec2(-r_px, 0.0),
            vec2(0.0, r_px),
            vec2(0.0, -r_px),
        ] {
            draw_handle(&p, center + d, false);
        }
    }

    fn eyedropper_fx_interacts(&mut self, ui: &mut egui::Ui, img: Rect, kind: FxKind) {
        let Some(mode) = eyedropper_fx_mode(kind) else {
            return;
        };
        let Some((target, slot, local_t, _)) = self.active_fx(kind) else {
            return;
        };
        let area = img.intersect(ui.clip_rect());
        if !area.is_positive() {
            return;
        }
        let resp = ui.interact(
            area,
            ui.id().with(("eyedropper_fx_interact", kind as u32)),
            Sense::click_and_drag(),
        );
        let pointer = resp.hover_pos().or_else(|| resp.interact_pointer_pos());
        let Some(pos) = pointer.filter(|p| img.contains(*p)) else {
            return;
        };
        let nx = ((pos.x - img.left()) / img.width().max(1.0)).clamp(0.0, 1.0);
        let ny = ((pos.y - img.top()) / img.height().max(1.0)).clamp(0.0, 1.0);
        let sampled = self
            .preview_last_rgba
            .as_ref()
            .and_then(|(w, h, buf)| sample_rgba_norm(*w, *h, buf, nx, ny));
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        if let Some(rgba) = sampled {
            let col = Color32::from_rgb(rgba[0], rgba[1], rgba[2]);
            let p = ui.painter_at(ui.clip_rect());
            let badge = pos + vec2(18.0, -18.0);
            p.circle_filled(badge, 9.0, col);
            p.circle_stroke(badge, 9.0, Stroke::new(2.0_f32, Color32::WHITE));
            p.circle_stroke(badge, 10.5, Stroke::new(1.0_f32, Color32::BLACK));
            if resp.clicked() || resp.dragged() {
                let updates = eyedropper_updates(mode, rgba);
                self.write_fx_params(target, slot, local_t, &updates);
            }
        }
    }

    /// Arraste interativo de títulos/texto (`GenSpec::Text`) direto na Prévia de Vídeo.
    fn text_interacts(&mut self, ui: &mut egui::Ui, img: Rect) {
        let target_media: Option<Id> = self.dlg.gen_editor.or_else(|| {
            // Se um único evento de mídia gerada de texto está selecionado sob o cursor, ativa o controle.
            let t = self.cursor;
            self.project.tracks.iter().find_map(|tr| {
                tr.events.iter().find_map(|ev| {
                    if !self.sel_events.contains(&ev.id) || t < ev.start || t > ev.start + ev.length
                    {
                        return None;
                    }
                    let mid = ev.media_id;
                    let is_txt = self.project.media.iter().any(|m| {
                        m.id == mid && matches!(m.source, MediaSource::Generated(GenSpec::Text(_)))
                    });
                    is_txt.then_some(mid)
                })
            })
        });
        let Some(mid) = target_media else {
            return;
        };
        let Some((tx, ty, tsize)) = self.project.media.iter().find_map(|m| {
            if m.id != mid {
                return None;
            }
            match &m.source {
                MediaSource::Generated(GenSpec::Text(ts)) => Some((ts.x, ts.y, ts.size)),
                _ => None,
            }
        }) else {
            return;
        };
        let center = pos2(
            img.left() + tx.clamp(0.0, 1.0) * img.width(),
            img.top() + ty.clamp(0.0, 1.0) * img.height(),
        );
        let box_h = (tsize.clamp(2.0, 40.0) / 100.0 * img.height() * 1.8).max(26.0);
        let box_w = (img.width() * 0.45).max(80.0);
        let rect = Rect::from_center_size(center, vec2(box_w, box_h));
        let area = rect.expand(HIT).intersect(ui.clip_rect());
        if !area.is_positive() {
            return;
        }
        let resp = ui.interact(
            area,
            ui.id().with(("text_interact", mid)),
            Sense::click_and_drag(),
        );
        let drag_id = ui.id().with(("text_interact_drag", mid));
        let mut start_pos: Option<(Pos2, [f32; 2])> = ui.data(|d| d.get_temp(drag_id));
        if resp.drag_started() {
            let from = ui
                .input(|i| i.pointer.press_origin())
                .or_else(|| resp.interact_pointer_pos());
            if let Some(f) = from {
                start_pos = Some((f, [tx, ty]));
            }
        }
        if let (Some((from, st)), true, Some(to)) =
            (start_pos, resp.dragged(), resp.interact_pointer_pos())
        {
            let d = to - from;
            let raw = [
                (st[0] + d.x / img.width().max(1.0)).clamp(0.0, 1.0),
                (st[1] + d.y / img.height().max(1.0)).clamp(0.0, 1.0),
            ];
            let alt = ui.input(|i| i.modifiers.alt);
            let snapped = self.snap_preview_norm(img, raw, alt);
            if let Some(m) = self.project.media.iter_mut().find(|m| m.id == mid) {
                if let MediaSource::Generated(GenSpec::Text(ts)) = &mut m.source {
                    ts.x = snapped[0].clamp(0.0, 1.0);
                    ts.y = snapped[1].clamp(0.0, 1.0);
                }
            }
            self.dialog_change();
        }
        if resp.drag_stopped() {
            start_pos = None;
        }
        match start_pos {
            Some(s) => ui.data_mut(|d| d.insert_temp(drag_id, s)),
            None => ui.data_mut(|d| d.remove::<(Pos2, [f32; 2])>(drag_id)),
        }
        if resp.hovered() || resp.dragged() {
            self.interact_cursor(ui, false);
        }
        let col = if resp.dragged() { MOVE_COL } else { IDLE_COL };
        let p = ui.painter_at(ui.clip_rect());
        let corners = [
            rect.left_top(),
            rect.right_top(),
            rect.right_bottom(),
            rect.left_bottom(),
        ];
        draw_frame(&p, &corners, col);
        draw_handle(&p, center, true);
    }

    /// Controles interativos na Prévia para efeitos OFX de terceiros na cadeia de FX.
    fn ofx_fx_interacts(&mut self, ui: &mut egui::Ui, img: Rect) {
        let Some((target, slot, local_t, fx)) = self.active_fx(FxKind::Ofx) else {
            return;
        };
        let Some(ofx_ref) = fx.ofx.clone() else {
            return;
        };
        self.run_ofx_interacts(
            ui,
            img,
            OfxInteractTarget::FxChain {
                target,
                slot,
                fx_id: fx.id,
                local_t,
            },
            &ofx_ref,
        );
    }

    /// Controles interativos na Prévia para mídia gerada OFX de terceiros aberta no editor.
    fn ofx_gen_interacts(&mut self, ui: &mut egui::Ui, img: Rect) -> bool {
        let Some(mid) = self.dlg.gen_editor else {
            return false;
        };
        let ofx_ref = self.project.media.iter().find_map(|m| {
            if m.id != mid {
                return None;
            }
            match &m.source {
                MediaSource::Generated(GenSpec::Ofx(r)) => Some(r.clone()),
                _ => None,
            }
        });
        let Some(ofx_ref) = ofx_ref else {
            return false;
        };
        self.run_ofx_interacts(
            ui,
            img,
            OfxInteractTarget::GenMedia {
                media_id: mid,
                local_t: self.cursor,
            },
            &ofx_ref,
        );
        true
    }

    fn write_ofx_param(&mut self, target: OfxInteractTarget, info: &OfxParamInfo, vals: Vec<f64>) {
        let tol = Ticks((self.project.settings.frame_dur().0 / 2).max(1));
        let local_t = target.local_t();
        let ofx_mut: Option<&mut OfxFxRef> = match target {
            OfxInteractTarget::FxChain {
                target: t, slot, ..
            } => self
                .fx_chain_mut(t)
                .and_then(|c| c.get_mut(slot))
                .and_then(|f| f.ofx.as_mut()),
            OfxInteractTarget::GenMedia { media_id, .. } => self
                .project
                .media
                .iter_mut()
                .find(|m| m.id == media_id)
                .and_then(|m| match &mut m.source {
                    MediaSource::Generated(GenSpec::Ofx(r)) => Some(r),
                    _ => None,
                }),
        };
        let Some(r) = ofx_mut else {
            return;
        };
        let idx = match r.params.iter().position(|p| p.name == info.name) {
            Some(i) => i,
            None => {
                r.params.push(OfxParamValue {
                    name: info.name.clone(),
                    values: info.default.clone(),
                    ..Default::default()
                });
                r.params.len() - 1
            }
        };
        if let Some(p) = r.params.get_mut(idx) {
            p.hold = matches!(info.kind.as_str(), "Boolean" | "Choice" | "String");
            p.integer = info.kind.starts_with("Integer");
            if p.keys.is_empty() {
                p.values = vals;
            } else {
                p.set_key(local_t, vals, tol);
            }
            self.dialog_change();
        }
    }

    fn run_ofx_interacts(
        &mut self,
        ui: &mut egui::Ui,
        img: Rect,
        target: OfxInteractTarget,
        ofx_ref: &OfxFxRef,
    ) {
        let Some(infos) = crate::plugin_manager::cached_ofx_params(ui, ofx_ref) else {
            return;
        };
        let fx_id = target.fx_id();
        let local_t = target.local_t();

        // 1) Conta-gotas ativo para um parâmetro RGB/RGBA deste plug-in OFX
        let eye_id = crate::plugin_manager::ofx_eyedropper_state_id();
        let active_eye: Option<(Id, String)> = ui.data(|d| d.get_temp(eye_id));
        if let Some((eid, param_name)) = active_eye {
            if eid == fx_id {
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    ui.data_mut(|d| d.remove::<(Id, String)>(eye_id));
                    return;
                }
                if let Some(info) = infos.iter().find(|i| i.name == param_name) {
                    let area = img.intersect(ui.clip_rect());
                    if area.is_positive() {
                        let resp = ui.interact(
                            area,
                            ui.id().with(("ofx_eye_interact", fx_id, &info.name)),
                            Sense::click_and_drag(),
                        );
                        let pointer = resp.hover_pos().or_else(|| resp.interact_pointer_pos());
                        if let Some(pos) = pointer.filter(|p| img.contains(*p)) {
                            let nx = ((pos.x - img.left()) / img.width().max(1.0)).clamp(0.0, 1.0);
                            let ny = ((pos.y - img.top()) / img.height().max(1.0)).clamp(0.0, 1.0);
                            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
                            if let Some(rgba) = self
                                .preview_last_rgba
                                .as_ref()
                                .and_then(|(w, h, b)| sample_rgba_norm(*w, *h, b, nx, ny))
                            {
                                let col = Color32::from_rgb(rgba[0], rgba[1], rgba[2]);
                                let p = ui.painter_at(ui.clip_rect());
                                let badge = pos + vec2(18.0, -18.0);
                                p.circle_filled(badge, 9.0, col);
                                p.circle_stroke(badge, 9.0, Stroke::new(2.0_f32, Color32::WHITE));
                                p.circle_stroke(badge, 10.5, Stroke::new(1.0_f32, Color32::BLACK));
                                if resp.clicked() || resp.dragged() {
                                    let existing = ofx_ref
                                        .params
                                        .iter()
                                        .find(|pv| pv.name == info.name)
                                        .map(|pv| pv.values_at(local_t))
                                        .unwrap_or_else(|| info.default.clone());
                                    if let Some(vals) =
                                        ofx_eyedropper_values(&info.kind, rgba, &existing)
                                    {
                                        self.write_ofx_param(target, info, vals);
                                    }
                                }
                            }
                        }
                    }
                    return;
                }
            }
        }

        // 2) Alças 2D interativas para todos os parâmetros espaciais (`Double2D` / `Integer2D`)
        let proj_w = self.project.settings.width.max(1);
        let proj_h = self.project.settings.height.max(1);
        let mut points: Vec<(&OfxParamInfo, OfxCoordSpace, Pos2)> = Vec::new();
        for info in infos.iter() {
            if points.len() >= MAX_OFX_INTERACT_POINTS {
                break;
            }
            let Some(space) = ofx_param_coord_space(info) else {
                continue;
            };
            let vals = ofx_ref
                .params
                .iter()
                .find(|pv| pv.name == info.name)
                .map(|pv| pv.values_at(local_t))
                .unwrap_or_else(|| info.default.clone());
            if let Some(screen_pos) = ofx_point_to_screen(&vals, space, proj_w, proj_h, img) {
                points.push((info, space, screen_pos));
            }
        }
        if points.is_empty() {
            return;
        }

        let drag_id = ui.id().with(("ofx_2d_drag", fx_id));
        let mut active_idx: Option<usize> = ui.data(|d| d.get_temp(drag_id));
        let area = img.expand(HIT + 6.0).intersect(ui.clip_rect());
        if !area.is_positive() {
            return;
        }
        let resp = ui.interact(
            area,
            ui.id().with(("ofx_2d_interact", fx_id)),
            Sense::click_and_drag(),
        );
        let pointer = resp.hover_pos().or_else(|| resp.interact_pointer_pos());
        let hit_at = |p: Pos2| -> Option<usize> {
            finite(p)
                .then(|| {
                    points
                        .iter()
                        .enumerate()
                        .filter_map(|(i, (_, _, c))| {
                            let d = c.distance(p);
                            (d <= HIT + 5.0).then_some((i, d))
                        })
                        .min_by(|a, b| a.1.total_cmp(&b.1))
                        .map(|(i, _)| i)
                })
                .flatten()
        };
        if resp.drag_started() {
            let from = ui.input(|i| i.pointer.press_origin()).or(pointer);
            active_idx = from.and_then(hit_at);
        }
        if let (Some(idx), true, Some(to)) = (active_idx, resp.dragged(), pointer) {
            if let Some(&(info, space, _)) = points.get(idx) {
                let raw = [
                    ((to.x - img.left()) / img.width().max(1.0)).clamp(0.0, 1.0),
                    ((to.y - img.top()) / img.height().max(1.0)).clamp(0.0, 1.0),
                ];
                let alt = ui.input(|i| i.modifiers.alt);
                let snapped = self.snap_preview_norm(img, raw, alt);
                let vals = ofx_norm_to_values(snapped, space, info, proj_w, proj_h);
                self.write_ofx_param(target, info, vals);
            }
        }
        if resp.drag_stopped() {
            active_idx = None;
        }
        match active_idx {
            Some(i) => ui.data_mut(|d| d.insert_temp(drag_id, i)),
            None => ui.data_mut(|d| d.remove::<usize>(drag_id)),
        }
        let hover_idx = pointer.and_then(hit_at);
        if active_idx.or(hover_idx).is_some() {
            self.interact_cursor(ui, false);
        }

        let p = ui.painter_at(ui.clip_rect());
        let sh = Stroke::new(3.0_f32, Color32::from_black_alpha(170));
        for (i, &(info, _, center)) in points.iter().enumerate() {
            let is_act = active_idx == Some(i);
            let is_hov = hover_idx == Some(i);
            let col = if is_act {
                MOVE_COL
            } else if is_hov {
                Color32::from_rgb(90, 225, 255)
            } else {
                Color32::from_rgb(255, 195, 65)
            };
            let arm = 10.0;
            let fg = Stroke::new(1.5_f32, col);
            p.line_segment([center - vec2(arm, 0.0), center + vec2(arm, 0.0)], sh);
            p.line_segment([center - vec2(0.0, arm), center + vec2(0.0, arm)], sh);
            p.line_segment([center - vec2(arm, 0.0), center + vec2(arm, 0.0)], fg);
            p.line_segment([center - vec2(0.0, arm), center + vec2(0.0, arm)], fg);
            p.circle_stroke(center, 5.0, sh);
            p.circle_stroke(center, 5.0, fg);
            if is_act || is_hov || points.len() <= 4 {
                let lbl_pos = center + vec2(9.0, -14.0);
                let font = egui::FontId::proportional(10.0);
                let galley = p.layout_no_wrap(info.label.clone(), font, Color32::WHITE);
                let bg =
                    Rect::from_min_size(lbl_pos - vec2(3.0, 1.0), galley.size() + vec2(6.0, 2.0));
                p.rect_filled(bg, 2.0, Color32::from_rgba_unmultiplied(12, 14, 18, 200));
                p.galley(lbl_pos, galley, Color32::WHITE);
            }
        }
    }

    /// Grava valores de parâmetros como a janela de efeitos: quadro-chave no
    /// cursor quando o parâmetro é animado; um passo de desfazer por arraste.
    fn write_fx_params(
        &mut self,
        target: FxTarget,
        slot: usize,
        local_t: Ticks,
        updates: &[(usize, f32)],
    ) {
        if updates.is_empty() {
            return;
        }
        let tol = Ticks((self.project.settings.frame_dur().0 / 2).max(1));
        let Some(fx) = self.fx_chain_mut(target).and_then(|c| c.get_mut(slot)) else {
            return;
        };
        for &(i, v) in updates {
            if let Some(p) = fx.params.get_mut(i) {
                p.edit_at(local_t, v, tol);
            }
        }
        self.dialog_change();
    }

    /// Ponteiro dos controles: seta de mover, ou giro sobre o círculo.
    fn interact_cursor(&self, ui: &egui::Ui, rotate: bool) {
        let cur = if rotate {
            crate::cursors::NeovegCursor::Rotate
        } else {
            crate::cursors::NeovegCursor::Move
        };
        crate::cursors::render_cursor(ui.ctx(), cur, &self.theme, self.prefs.custom_cursors);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;

    fn img() -> Rect {
        Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 100.0))
    }

    fn crop(l: f32, t: f32, r: f32, b: f32, ang: f32) -> Vec<f32> {
        vec![l, t, r, b, 0.0, 0.0, ang, 100.0]
    }

    fn apply(v: &[f32], u: &[(usize, f32)]) -> Vec<f32> {
        let mut out = v.to_vec();
        for &(i, x) in u {
            out[i] = x;
        }
        out
    }

    fn near(a: Pos2, b: Pos2) -> bool {
        a.distance(b) < 0.05
    }

    #[test]
    fn crop_geometria_e_toques() {
        let g = crop_geom(&crop(25.0, 10.0, 25.0, 10.0, 0.0), img());
        assert!(near(g.corners[0], pos2(50.0, 10.0)));
        assert!(near(g.corners[2], pos2(150.0, 90.0)));
        assert_eq!(crop_hit(&g, pos2(150.0, 50.0)), Some(CropHit::Edge(1)));
        assert_eq!(crop_hit(&g, pos2(100.0, 10.0)), Some(CropHit::Edge(0)));
        // círculo de raio 0,3 x 80 = 24
        assert_eq!(crop_hit(&g, pos2(124.0, 50.0)), Some(CropHit::Rotate));
        assert_eq!(crop_hit(&g, pos2(70.0, 30.0)), Some(CropHit::Inside));
        assert_eq!(crop_hit(&g, pos2(10.0, 50.0)), None);
        assert_eq!(crop_hit(&g, pos2(f32::NAN, 1.0)), None);
        // valores hostis não geram coordenadas inválidas
        let g = crop_geom(&[f32::NAN; 8], img());
        assert!(g.corners.iter().all(|c| finite(*c)));
    }

    /// A alça oposta (âncora) fica parada na tela, com e sem rotação.
    #[test]
    fn crop_alca_mantem_a_ancora_mesmo_girado() {
        for ang in [0.0, 30.0, 90.0, -135.0] {
            let v = crop(10.0, 10.0, 10.0, 10.0, ang);
            let g0 = crop_geom(&v, img());
            for (edge, opposite) in [(1, 3), (3, 1), (0, 2), (2, 0)] {
                let from = crop_edge_mid(&g0, edge);
                let to = from + (g0.center - from) * 0.3;
                let v1 = apply(&v, &crop_drag(&v, img(), CropHit::Edge(edge), from, to));
                let g1 = crop_geom(&v1, img());
                assert!(
                    near(crop_edge_mid(&g1, opposite), crop_edge_mid(&g0, opposite)),
                    "ângulo {ang}, lado {edge}"
                );
                assert!(crop_edge_mid(&g1, edge).distance(g1.center) < from.distance(g0.center));
            }
        }
        // mover e girar
        let v = crop(0.0, 0.0, 0.0, 0.0, 0.0);
        let u = crop_drag(
            &v,
            img(),
            CropHit::Inside,
            pos2(100.0, 50.0),
            pos2(120.0, 60.0),
        );
        let v1 = apply(&v, &u);
        assert!((v1[C_OFF_X] - 0.1).abs() < 1e-4 && (v1[C_OFF_Y] - 0.1).abs() < 1e-4);
        let u = crop_drag(
            &v,
            img(),
            CropHit::Rotate,
            pos2(130.0, 50.0),
            pos2(100.0, 80.0),
        );
        assert!((apply(&v, &u)[C_ANGLE] - 90.0).abs() < 1e-3);
        // um lado nunca passa do oposto
        let u = crop_drag(
            &v,
            img(),
            CropHit::Edge(1),
            pos2(200.0, 50.0),
            pos2(-500.0, 50.0),
        );
        let v1 = apply(&v, &u);
        assert!(v1[C_LEFT] + v1[C_RIGHT] <= 99.0 + 1e-3);
        assert!(crop_drag(
            &v,
            img(),
            CropHit::Inside,
            pos2(0.0, 0.0),
            pos2(f32::NAN, 0.0)
        )
        .is_empty());
    }

    #[test]
    fn mascara_bezier_move_escala_estica_gira_e_ponto() {
        let path = MaskPath::rect([0.25, 0.25], [0.75, 0.75]);
        let g = mask_geom(&path, img()).expect("caixa");
        assert!(near(g.corners[0], pos2(50.0, 25.0)) && near(g.corners[2], pos2(150.0, 75.0)));
        assert_eq!(
            mask_hit(&g, &path, img(), pos2(50.0, 25.0)),
            Some(MaskHit::Point(0))
        );
        assert_eq!(
            mask_hit(&g, &path, img(), pos2(150.0, 50.0)),
            Some(MaskHit::Edge(1))
        );
        assert_eq!(
            mask_hit(&g, &path, img(), pos2(80.0, 40.0)),
            Some(MaskHit::Inside)
        );
        assert_eq!(mask_hit(&g, &path, img(), pos2(5.0, 5.0)), None);
        let bounds = |p: &MaskPath| p.bounds().expect("caixa");
        // mover 20 px = 10% na horizontal
        let m = mask_drag(
            &path,
            img(),
            MaskHit::Inside,
            pos2(80.0, 40.0),
            pos2(100.0, 40.0),
        )
        .expect("mover");
        assert!((bounds(&m).0[0] - 0.35).abs() < 1e-4);
        // lado direito puxado ao dobro: largura dobra, altura fica
        let m = mask_drag(
            &path,
            img(),
            MaskHit::Edge(1),
            pos2(150.0, 50.0),
            pos2(200.0, 50.0),
        )
        .expect("esticar");
        let (lo, hi) = bounds(&m);
        assert!((hi[0] - lo[0] - 1.0).abs() < 1e-3 && (hi[1] - lo[1] - 0.5).abs() < 1e-3);
        // um ponto anda sozinho
        let m = mask_drag(
            &path,
            img(),
            MaskHit::Point(2),
            pos2(150.0, 75.0),
            pos2(160.0, 85.0),
        )
        .expect("ponto");
        assert!(
            (m.vertices[2].point[0] - 0.8).abs() < 1e-4
                && (m.vertices[2].point[1] - 0.85).abs() < 1e-4
        );
        // girar 90° troca largura e altura em pixels (100x50 vira 50x100)
        let m = mask_drag(
            &path,
            img(),
            MaskHit::Rotate,
            pos2(115.0, 50.0),
            pos2(100.0, 65.0),
        )
        .expect("girar");
        let (lo, hi) = bounds(&m);
        assert!(
            ((hi[0] - lo[0]) * 200.0 - 50.0).abs() < 0.5
                && ((hi[1] - lo[1]) * 100.0 - 100.0).abs() < 0.5
        );
        // máscara vazia ou arraste inválido: nada muda
        assert!(mask_geom(&MaskPath::empty(), img()).is_none());
        assert!(mask_drag(
            &path,
            img(),
            MaskHit::Inside,
            pos2(0.0, 0.0),
            pos2(f32::NAN, 1.0)
        )
        .is_none());
    }

    #[test]
    fn mascara_bezier_tangentes_e_efeitos_ponto_raio_conta_gotas() {
        // Tangentes simétricas via Shift+arrastar e ajuste direto de HandleOut
        let path = MaskPath::rect([0.25, 0.25], [0.75, 0.75]);
        let curved =
            mask_drag_symmetric_tangents(&path, img(), 0, pos2(50.0, 25.0), pos2(70.0, 35.0))
                .expect("tangentes");
        assert!((curved.vertices[0].handle_out[0] - 0.1).abs() < 1e-4);
        assert!((curved.vertices[0].handle_in[0] + 0.1).abs() < 1e-4);
        let g = mask_geom(&curved, img()).expect("geom");
        let ho = g.handles_out[0].expect("alça out");
        assert_eq!(
            mask_hit(&g, &curved, img(), ho),
            Some(MaskHit::HandleOut(0))
        );
        let moved = mask_drag(
            &curved,
            img(),
            MaskHit::HandleOut(0),
            ho,
            ho + vec2(10.0, 0.0),
        )
        .expect("handle out");
        assert!((moved.vertices[0].handle_out[0] - 0.15).abs() < 1e-4);

        // Efeito com ponto focal + raio (LensFlare)
        let spec = point_fx_spec(FxKind::LensFlare).expect("LensFlare");
        let vals = vec![0.3, 0.3, 1.0, 0.2];
        let c = point_fx_center(&vals, spec, img());
        assert_eq!(
            point_fx_hit(&vals, spec, img(), c),
            Some(PointFxHit::Center)
        );
        let u = point_fx_drag(&vals, spec, img(), PointFxHit::Center, pos2(150.0, 50.0));
        assert_eq!(u.len(), 2);
        assert!((u[0].1 - 0.75).abs() < 1e-4 && (u[1].1 - 0.5).abs() < 1e-4);
        let ur = point_fx_drag(&vals, spec, img(), PointFxHit::Radius, c + vec2(25.0, 0.0));
        assert_eq!(ur.len(), 1);
        assert!((ur[0].1 - 0.5).abs() < 1e-4);

        // Efeito de raio central (Vignette)
        let rspec = radius_fx_spec(FxKind::Vignette).expect("Vignette");
        let rv = radius_fx_drag(rspec, img(), pos2(100.0 + 40.0, 50.0));
        assert!((rv[0].1 - 0.8).abs() < 1e-4);

        // Conta-gotas
        let ck = eyedropper_updates(EyedropperMode::ChromaKey, [0, 255, 0, 255]);
        assert_eq!(ck, vec![(0, 0.0), (1, 1.0), (2, 0.0)]);
        let wb = eyedropper_updates(EyedropperMode::WhiteBalance, [0, 255, 255, 255]);
        assert!((wb[0].1 - 0.05).abs() < 1e-5);
        let sh = eyedropper_updates(EyedropperMode::SecondaryHue, [0, 255, 0, 255]);
        assert!((sh[0].1 - 120.0).abs() < 1e-3);
    }

    #[test]
    fn controles_interativos_ofx_terceiros_2d_normalizado_pixel_e_conta_gotas() {
        let info_norm = OfxParamInfo {
            name: "center".into(),
            label: "Centro".into(),
            kind: "Double2D".into(),
            default: vec![0.5, 0.5],
            min: Some(0.0),
            max: Some(1.0),
            choices: vec![],
            double_type: "NormalisedXY".into(),
        };
        assert_eq!(
            ofx_param_coord_space(&info_norm),
            Some(OfxCoordSpace::Normalized)
        );
        // OpenFX (0.25, 0.75) -> tela X=25%, Y=25% do topo (pois Y=0.75 de baixo p/ cima)
        let sp = ofx_point_to_screen(&[0.25, 0.75], OfxCoordSpace::Normalized, 1920, 1080, img())
            .expect("tela");
        assert!(near(sp, pos2(50.0, 25.0)));
        let back = ofx_norm_to_values(
            [0.25, 0.25],
            OfxCoordSpace::Normalized,
            &info_norm,
            1920,
            1080,
        );
        assert!((back[0] - 0.25).abs() < 1e-6 && (back[1] - 0.75).abs() < 1e-6);

        let info_px = OfxParamInfo {
            name: "pos".into(),
            label: "Posição".into(),
            kind: "Integer2D".into(),
            default: vec![960.0, 540.0],
            min: Some(0.0),
            max: Some(1920.0),
            choices: vec![],
            double_type: String::new(),
        };
        assert_eq!(ofx_param_coord_space(&info_px), Some(OfxCoordSpace::Pixel));
        let sp2 = ofx_point_to_screen(&[960.0, 540.0], OfxCoordSpace::Pixel, 1920, 1080, img())
            .expect("centro px");
        assert!(near(sp2, pos2(100.0, 50.0)));
        let back2 = ofx_norm_to_values([0.5, 0.5], OfxCoordSpace::Pixel, &info_px, 1920, 1080);
        assert_eq!(back2, vec![960.0, 540.0]);

        // Entradas hostis nunca entram em pânico
        assert!(ofx_point_to_screen(
            &[f64::NAN, 0.5],
            OfxCoordSpace::Normalized,
            1920,
            1080,
            img()
        )
        .is_none());

        // Conta-gotas OFX RGB e RGBA preserva alfa existente
        assert_eq!(
            ofx_eyedropper_values("RGB", [255, 0, 0, 255], &[]),
            Some(vec![1.0, 0.0, 0.0])
        );
        assert_eq!(
            ofx_eyedropper_values("RGBA", [0, 255, 0, 255], &[0.0, 0.0, 0.0, 0.5]),
            Some(vec![0.0, 1.0, 0.0, 0.5])
        );
    }
}
