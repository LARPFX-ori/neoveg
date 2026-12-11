//! Controles interativos na Prévia de Vídeo para 16 efeitos espaciais de vídeo
//! e para o gerador de mídia Gradiente (VEGAS Pro: on-screen interacts):
//!
//! - **Ponto + Raio / Forma:** `LensFlare`, `LightRays`, `CookieCutter` (com
//!   silhueta real Círculo / Quadrado / Losango / Estrela) e `RadialBlur`.
//! - **Ponto central:** `RadialPixelate` e `LensCorrection`.
//! - **Caixa + Escala:** `Timecode`.
//! - **Anel radial / Torção:** `Vignette`, `Spherize`, `PinchPunch` e `Swirl`.
//! - **Vetor direcional (ângulo + comprimento):** `LinearBlur`, `MotionBlur`,
//!   `DirectionalBlur`, `BumpMap` e o gerador `GenSpec::Gradient`.
//! - **Deslocamento livre:** `OffsetWrap`.

use crate::App;
use eframe::egui::{self, pos2, vec2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke};
use neoveg_engine::model::{FxKind, GenSpec, Id, MediaSource, TrackKind};

const HIT: f32 = 9.0;
const RING_HIT: f32 = 6.0;

const MOVE_COL: Color32 = Color32::from_rgb(70, 220, 90);
const SIZE_COL: Color32 = Color32::from_rgb(240, 70, 60);
const TURN_COL: Color32 = Color32::from_rgb(190, 90, 240);
const IDLE_COL: Color32 = Color32::from_rgb(235, 235, 235);

fn val(v: &[f32], i: usize, d: f32) -> f32 {
    v.get(i).copied().filter(|x| x.is_finite()).unwrap_or(d)
}

fn finite(p: Pos2) -> bool {
    p.x.is_finite() && p.y.is_finite()
}

/// Retorna `true` se o efeito `kind` possui controle interativo espacial na Prévia.
pub(crate) fn supports_spatial_interact(kind: FxKind) -> bool {
    matches!(
        kind,
        FxKind::LensFlare
            | FxKind::LightRays
            | FxKind::CookieCutter
            | FxKind::RadialBlur
            | FxKind::RadialPixelate
            | FxKind::LensCorrection
            | FxKind::Timecode
            | FxKind::Vignette
            | FxKind::Swirl
            | FxKind::Spherize
            | FxKind::PinchPunch
            | FxKind::LinearBlur
            | FxKind::MotionBlur
            | FxKind::DirectionalBlur
            | FxKind::BumpMap
            | FxKind::OffsetWrap
    )
}

/// Geometria na tela de um controle espacial.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SpatialGeom {
    /// Ponto principal (centro do efeito ou centro do quadro).
    pub center: Pos2,
    /// Se o ponto principal pode ser arrastado.
    pub movable_center: bool,
    /// Raio do anel/forma (0 se o efeito não tiver raio).
    pub radius: f32,
    /// Alça na ponta do vetor direcional ou de torção (`Some(pos)`).
    pub tip: Option<Pos2>,
    /// Caixa envolvente para `Timecode` (com alças nos cantos).
    pub box_rect: Option<Rect>,
    /// Forma do `CookieCutter` (`Some(0..=3)`).
    pub cookie_shape: Option<i32>,
}

/// Elemento atingido pelo ponteiro no controle espacial.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpatialHit {
    Center,
    Ring,
    Tip,
    BoxCorner(usize),
    BoxInside,
}

/// Calcula a geometria na tela a partir dos parâmetros do efeito (mesmas contas de `vfx.rs`/`vfx_extra.rs`).
pub(crate) fn spatial_geom(kind: FxKind, v: &[f32], img: Rect) -> SpatialGeom {
    let w = img.width().max(1.0);
    let h = img.height().max(1.0);
    let min_dim = w.min(h);
    let max_dim = w.max(h);
    let mid = img.center();

    let pt = |ix: usize, iy: usize, dx: f32, dy: f32| {
        pos2(
            img.min.x + val(v, ix, dx).clamp(0.0, 1.0) * w,
            img.min.y + val(v, iy, dy).clamp(0.0, 1.0) * h,
        )
    };

    match kind {
        FxKind::LensFlare => SpatialGeom {
            center: pt(0, 1, 0.3, 0.3),
            movable_center: true,
            radius: (val(v, 3, 0.2).clamp(0.01, 1.0) * min_dim).max(10.0),
            tip: None,
            box_rect: None,
            cookie_shape: None,
        },
        FxKind::LightRays => SpatialGeom {
            center: pt(0, 1, 0.5, 0.5),
            movable_center: true,
            radius: (val(v, 2, 0.4).clamp(0.0, 1.0) * min_dim * 0.45).max(12.0),
            tip: None,
            box_rect: None,
            cookie_shape: None,
        },
        FxKind::RadialBlur => SpatialGeom {
            center: pt(1, 2, 0.5, 0.5),
            movable_center: true,
            radius: (val(v, 0, 0.2).clamp(0.0, 1.0) * min_dim * 0.45).max(12.0),
            tip: None,
            box_rect: None,
            cookie_shape: None,
        },
        FxKind::CookieCutter => SpatialGeom {
            center: pt(2, 3, 0.5, 0.5),
            movable_center: true,
            radius: (val(v, 1, 0.5).clamp(0.0, 2.0) * h * 0.5).max(10.0),
            tip: None,
            box_rect: None,
            cookie_shape: Some(val(v, 0, 0.0).round() as i32),
        },
        FxKind::RadialPixelate => SpatialGeom {
            center: pt(2, 3, 0.5, 0.5),
            movable_center: true,
            radius: 0.0,
            tip: None,
            box_rect: None,
            cookie_shape: None,
        },
        FxKind::LensCorrection => SpatialGeom {
            center: pt(3, 4, 0.5, 0.5),
            movable_center: true,
            radius: 0.0,
            tip: None,
            box_rect: None,
            cookie_shape: None,
        },
        FxKind::Timecode => {
            let cx = img.min.x + (val(v, 0, 50.0).clamp(0.0, 100.0) * 0.01) * w;
            let cy = img.min.y + (val(v, 1, 88.0).clamp(0.0, 100.0) * 0.01) * h;
            let sc = val(v, 2, 100.0).clamp(25.0, 400.0) * 0.01;
            let bw = (h * 0.34 * sc).clamp(54.0, w * 0.95);
            let bh = (h * 0.075 * sc).clamp(18.0, h * 0.6);
            let c = pos2(cx, cy);
            SpatialGeom {
                center: c,
                movable_center: true,
                radius: 0.0,
                tip: None,
                box_rect: Some(Rect::from_center_size(c, vec2(bw, bh))),
                cookie_shape: None,
            }
        }
        FxKind::Vignette => SpatialGeom {
            center: mid,
            movable_center: false,
            radius: (val(v, 1, 0.8).clamp(0.1, 1.5) * 0.35 * w.hypot(h)).max(12.0),
            tip: None,
            box_rect: None,
            cookie_shape: None,
        },
        FxKind::Swirl => {
            let rad = (val(v, 1, 0.5).clamp(0.05, 1.5) * 0.5 * min_dim).max(14.0);
            let ang = val(v, 0, 180.0).to_radians();
            let tip = mid + vec2(ang.cos(), ang.sin()) * (rad * 0.72).max(16.0);
            SpatialGeom {
                center: mid,
                movable_center: false,
                radius: rad,
                tip: Some(tip),
                box_rect: None,
                cookie_shape: None,
            }
        }
        FxKind::Spherize | FxKind::PinchPunch => SpatialGeom {
            center: mid,
            movable_center: false,
            radius: (val(v, 1, 0.5).clamp(0.05, 1.5) * 0.5 * min_dim).max(12.0),
            tip: None,
            box_rect: None,
            cookie_shape: None,
        },
        FxKind::LinearBlur => {
            let dist = val(v, 0, 2.0).clamp(0.0, 10.0);
            let ang = val(v, 1, 0.0).to_radians();
            let len = ((dist / 10.0) * min_dim * 0.42).max(20.0);
            SpatialGeom {
                center: mid,
                movable_center: false,
                radius: 0.0,
                tip: Some(mid + vec2(ang.cos(), ang.sin()) * len),
                box_rect: None,
                cookie_shape: None,
            }
        }
        FxKind::MotionBlur => {
            let ang = val(v, 0, 0.0).to_radians();
            let len_pct = val(v, 1, 2.5).clamp(0.0, 15.0);
            let len = ((len_pct / 15.0) * max_dim * 0.38).max(20.0);
            SpatialGeom {
                center: mid,
                movable_center: false,
                radius: 0.0,
                tip: Some(mid + vec2(ang.cos(), ang.sin()) * len),
                box_rect: None,
                cookie_shape: None,
            }
        }
        FxKind::DirectionalBlur => {
            let amt = val(v, 0, 10.0).clamp(0.0, 40.0);
            let ang = val(v, 1, 0.0).to_radians();
            let len = ((amt / 40.0) * min_dim * 0.42).max(20.0);
            SpatialGeom {
                center: mid,
                movable_center: false,
                radius: 0.0,
                tip: Some(mid + vec2(ang.cos(), ang.sin()) * len),
                box_rect: None,
                cookie_shape: None,
            }
        }
        FxKind::BumpMap => {
            let ang = val(v, 1, 45.0).to_radians();
            let len = (min_dim * 0.30).max(28.0);
            SpatialGeom {
                center: mid,
                movable_center: false,
                radius: 0.0,
                tip: Some(mid + vec2(ang.cos(), ang.sin()) * len),
                box_rect: None,
                cookie_shape: None,
            }
        }
        FxKind::OffsetWrap => {
            let ox = val(v, 0, 0.0).clamp(-100.0, 100.0) * 0.01;
            let oy = val(v, 1, 0.0).clamp(-100.0, 100.0) * 0.01;
            let c = pos2(
                img.min.x + (0.5 + ox * 0.5).clamp(0.05, 0.95) * w,
                img.min.y + (0.5 + oy * 0.5).clamp(0.05, 0.95) * h,
            );
            SpatialGeom {
                center: c,
                movable_center: true,
                radius: 0.0,
                tip: None,
                box_rect: None,
                cookie_shape: None,
            }
        }
        _ => SpatialGeom {
            center: mid,
            movable_center: false,
            radius: 0.0,
            tip: None,
            box_rect: None,
            cookie_shape: None,
        },
    }
}

fn box_corners(r: Rect) -> [Pos2; 4] {
    [
        r.left_top(),
        r.right_top(),
        r.right_bottom(),
        r.left_bottom(),
    ]
}

pub(crate) fn spatial_hit(g: &SpatialGeom, p: Pos2) -> Option<SpatialHit> {
    if !finite(p) {
        return None;
    }
    if let Some(tip) = g.tip {
        if tip.distance(p) <= HIT + 2.0 {
            return Some(SpatialHit::Tip);
        }
    }
    if let Some(r) = g.box_rect {
        let cs = box_corners(r);
        if let Some(i) = (0..4).find(|&i| cs[i].distance(p) <= HIT) {
            return Some(SpatialHit::BoxCorner(i));
        }
        if r.contains(p) {
            return Some(SpatialHit::BoxInside);
        }
    }
    if g.movable_center && g.center.distance(p) <= HIT + 3.0 {
        return Some(SpatialHit::Center);
    }
    if g.radius > RING_HIT && (g.center.distance(p) - g.radius).abs() <= RING_HIT + 2.0 {
        return Some(SpatialHit::Ring);
    }
    if g.movable_center && g.radius > 0.0 && g.center.distance(p) < g.radius {
        return Some(SpatialHit::Center);
    }
    None
}

/// Calcula os pares `(índice_param, novo_valor)` ao arrastar `hit` de `from` até `to`.
pub(crate) fn spatial_drag(
    kind: FxKind,
    start: &[f32],
    g0: &SpatialGeom,
    img: Rect,
    hit: SpatialHit,
    from: Pos2,
    to: Pos2,
) -> Vec<(usize, f32)> {
    if !finite(from) || !finite(to) || img.width() <= 0.0 || img.height() <= 0.0 {
        return Vec::new();
    }
    let w = img.width().max(1.0);
    let h = img.height().max(1.0);
    let min_dim = w.min(h);
    let max_dim = w.max(h);
    let d = to - from;
    if !d.x.is_finite() || !d.y.is_finite() {
        return Vec::new();
    }

    let move_norm = |ix: usize, iy: usize, dx0: f32, dy0: f32| {
        let nx = (val(start, ix, dx0) + d.x / w).clamp(0.0, 1.0);
        let ny = (val(start, iy, dy0) + d.y / h).clamp(0.0, 1.0);
        vec![(ix, nx), (iy, ny)]
    };

    match (kind, hit) {
        (FxKind::LensFlare, SpatialHit::Center) => move_norm(0, 1, 0.3, 0.3),
        (FxKind::LensFlare, SpatialHit::Ring) => {
            let r = to.distance(g0.center);
            vec![(3, (r / min_dim).clamp(0.01, 1.0))]
        }
        (FxKind::LightRays, SpatialHit::Center) => move_norm(0, 1, 0.5, 0.5),
        (FxKind::LightRays, SpatialHit::Ring) => {
            let r = to.distance(g0.center);
            vec![(2, (r / (min_dim * 0.45).max(1.0)).clamp(0.0, 1.0))]
        }
        (FxKind::RadialBlur, SpatialHit::Center) => move_norm(1, 2, 0.5, 0.5),
        (FxKind::RadialBlur, SpatialHit::Ring) => {
            let r = to.distance(g0.center);
            vec![(0, (r / (min_dim * 0.45).max(1.0)).clamp(0.0, 1.0))]
        }
        (FxKind::CookieCutter, SpatialHit::Center) => move_norm(2, 3, 0.5, 0.5),
        (FxKind::CookieCutter, SpatialHit::Ring) => {
            let r = to.distance(g0.center);
            vec![(1, (r / (h * 0.5).max(1.0)).clamp(0.0, 2.0))]
        }
        (FxKind::RadialPixelate, SpatialHit::Center) => move_norm(2, 3, 0.5, 0.5),
        (FxKind::LensCorrection, SpatialHit::Center) => move_norm(3, 4, 0.5, 0.5),
        (FxKind::Timecode, SpatialHit::BoxInside | SpatialHit::Center) => {
            let nx = (val(start, 0, 50.0) + d.x / w * 100.0).clamp(0.0, 100.0);
            let ny = (val(start, 1, 88.0) + d.y / h * 100.0).clamp(0.0, 100.0);
            vec![(0, nx), (1, ny)]
        }
        (FxKind::Timecode, SpatialHit::BoxCorner(_)) => {
            let r0 = from.distance(g0.center);
            let r1 = to.distance(g0.center);
            if r0 < 2.0 || !r1.is_finite() {
                return Vec::new();
            }
            let sc = (val(start, 2, 100.0) * (r1 / r0)).clamp(25.0, 400.0);
            vec![(2, sc)]
        }
        (FxKind::Vignette, SpatialHit::Ring) => {
            let r = to.distance(g0.center);
            vec![(1, (r / (0.35 * w.hypot(h)).max(1.0)).clamp(0.1, 1.5))]
        }
        (FxKind::Spherize | FxKind::PinchPunch, SpatialHit::Ring) => {
            let r = to.distance(g0.center);
            vec![(1, (r / (0.5 * min_dim).max(1.0)).clamp(0.05, 1.5))]
        }
        (FxKind::Swirl, SpatialHit::Ring) => {
            let r = to.distance(g0.center);
            vec![(1, (r / (0.5 * min_dim).max(1.0)).clamp(0.05, 1.5))]
        }
        (FxKind::Swirl, SpatialHit::Tip) => {
            let a0 = (from - g0.center).angle();
            let a1 = (to - g0.center).angle();
            let mut delta = (a1 - a0).to_degrees();
            if delta > 180.0 {
                delta -= 360.0;
            } else if delta < -180.0 {
                delta += 360.0;
            }
            let next = (val(start, 0, 180.0) + delta).clamp(-720.0, 720.0);
            vec![(0, next)]
        }
        (FxKind::LinearBlur, SpatialHit::Tip) => {
            let v = to - g0.center;
            let deg = v.angle().to_degrees().clamp(-180.0, 180.0);
            let dist = ((v.length() / (min_dim * 0.42).max(1.0)) * 10.0).clamp(0.0, 10.0);
            vec![(0, dist), (1, deg)]
        }
        (FxKind::MotionBlur, SpatialHit::Tip) => {
            let v = to - g0.center;
            let deg = v.angle().to_degrees().clamp(-180.0, 180.0);
            let len = ((v.length() / (max_dim * 0.38).max(1.0)) * 15.0).clamp(0.0, 15.0);
            vec![(0, deg), (1, len)]
        }
        (FxKind::DirectionalBlur, SpatialHit::Tip) => {
            let v = to - g0.center;
            let deg = v.angle().to_degrees().rem_euclid(360.0);
            let amt = ((v.length() / (min_dim * 0.42).max(1.0)) * 40.0).clamp(0.0, 40.0);
            vec![(0, amt), (1, deg)]
        }
        (FxKind::BumpMap, SpatialHit::Tip) => {
            let deg = (to - g0.center).angle().to_degrees().clamp(-180.0, 180.0);
            vec![(1, deg)]
        }
        (FxKind::OffsetWrap, SpatialHit::Center) => {
            let ox = (val(start, 0, 0.0) + d.x / w * 100.0).clamp(-100.0, 100.0);
            let oy = (val(start, 1, 0.0) + d.y / h * 100.0).clamp(-100.0, 100.0);
            vec![(0, ox), (1, oy)]
        }
        _ => Vec::new(),
    }
}

/// Ângulo (graus em `-180..=180`) a partir do centro da imagem para `GenSpec::Gradient`.
pub(crate) fn gradient_angle_from_pointer(center: Pos2, to: Pos2) -> Option<f32> {
    if !finite(center) || !finite(to) {
        return None;
    }
    let v = to - center;
    if v.length() < 2.0 {
        return None;
    }
    Some(v.angle().to_degrees().clamp(-180.0, 180.0))
}

#[derive(Clone, Debug)]
struct SpatialDrag {
    kind: FxKind,
    hit: SpatialHit,
    from: Pos2,
    start: Vec<f32>,
    g0: SpatialGeom,
}

fn draw_crosshair(p: &egui::Painter, c: Pos2, col: Color32) {
    let arm = 8.0;
    let sh = Stroke::new(3.0_f32, Color32::from_black_alpha(155));
    let fg = Stroke::new(1.5_f32, col);
    for (a, b) in [
        (pos2(c.x - arm, c.y), pos2(c.x + arm, c.y)),
        (pos2(c.x, c.y - arm), pos2(c.x, c.y + arm)),
    ] {
        p.line_segment([a, b], sh);
        p.line_segment([a, b], fg);
    }
    p.circle_filled(c, 3.0, Color32::WHITE);
    p.circle_stroke(c, 3.0, Stroke::new(1.0_f32, Color32::from_gray(30)));
}

fn draw_handle(p: &egui::Painter, at: Pos2, col: Color32) {
    p.circle_filled(at, 5.0, col);
    p.circle_stroke(at, 5.0, Stroke::new(1.2_f32, Color32::from_gray(25)));
}

fn draw_cookie_silhouette(p: &egui::Painter, c: Pos2, r: f32, shape: i32, col: Color32) {
    let sh = Stroke::new(3.0_f32, Color32::from_black_alpha(150));
    let fg = Stroke::new(1.5_f32, col);
    match shape {
        1 => {
            let rect = Rect::from_center_size(c, vec2(r * 2.0, r * 2.0));
            p.rect_stroke(rect, 0.0, sh, egui::StrokeKind::Middle);
            p.rect_stroke(rect, 0.0, fg, egui::StrokeKind::Middle);
        }
        2 => {
            let pts = vec![
                pos2(c.x, c.y - r),
                pos2(c.x + r, c.y),
                pos2(c.x, c.y + r),
                pos2(c.x - r, c.y),
                pos2(c.x, c.y - r),
            ];
            p.add(Shape::line(pts.clone(), sh));
            p.add(Shape::line(pts, fg));
        }
        3 => {
            let mut pts = Vec::with_capacity(61);
            for i in 0..=60 {
                let a = (i as f32 / 60.0) * std::f32::consts::TAU;
                let k = 0.55 + 0.45 * (2.5 * a).cos().abs().powf(3.0);
                pts.push(c + vec2(a.cos(), a.sin()) * (r * k));
            }
            p.add(Shape::line(pts.clone(), sh));
            p.add(Shape::line(pts, fg));
        }
        _ => {
            p.circle_stroke(c, r, sh);
            p.circle_stroke(c, r, fg);
        }
    }
}

fn draw_hud_badge(
    p: &egui::Painter,
    img: Rect,
    anchor: Pos2,
    text: String,
    theme: &crate::theme::ThemeColors,
) {
    let galley = p.layout_no_wrap(text, FontId::proportional(11.0), theme.text_primary);
    let pad = vec2(6.0, 3.0);
    let bsize = galley.size() + pad * 2.0;
    let bx = (anchor.x - bsize.x * 0.5).clamp(
        img.left() + 4.0,
        (img.right() - bsize.x - 4.0).max(img.left() + 4.0),
    );
    let by = if anchor.y - bsize.y - 12.0 >= img.top() + 2.0 {
        anchor.y - bsize.y - 12.0
    } else {
        (anchor.y + 12.0).min((img.bottom() - bsize.y - 4.0).max(img.top() + 2.0))
    };
    let brect = Rect::from_min_size(pos2(bx, by), bsize);
    p.rect_filled(brect, 3.0, theme.menu_bg);
    p.rect_stroke(
        brect,
        3.0,
        Stroke::new(1.0_f32, theme.border_subtle),
        egui::StrokeKind::Inside,
    );
    p.galley(brect.min + pad, galley, theme.text_primary);
}

impl App {
    /// Controles interativos na Prévia de Vídeo para efeitos espaciais.
    pub(crate) fn spatial_fx_interacts(
        &mut self,
        ui: &mut egui::Ui,
        img: Rect,
        kind: FxKind,
    ) -> bool {
        let drag_id = ui.id().with("spatial_fx_interact_drag");
        let Some((target, slot, local_t, fx)) = self.active_fx(kind) else {
            ui.data_mut(|d| d.remove::<SpatialDrag>(drag_id));
            return false;
        };
        let vals = fx.values(local_t);
        let g = spatial_geom(kind, &vals, img);
        let area = img.intersect(ui.clip_rect());
        if !area.is_positive() {
            return true;
        }

        let resp = ui.interact(
            area,
            ui.id().with("spatial_fx_interact"),
            Sense::click_and_drag(),
        );
        let pointer = resp.hover_pos().or_else(|| resp.interact_pointer_pos());
        let mut drag: Option<SpatialDrag> = ui.data(|d| d.get_temp(drag_id));
        if drag.as_ref().is_some_and(|d| d.kind != kind) {
            drag = None;
        }

        if resp.drag_started_by(egui::PointerButton::Primary) {
            let from = ui.input(|i| i.pointer.press_origin()).or(pointer);
            drag = from.and_then(|from| {
                let hit = if kind == FxKind::OffsetWrap && img.contains(from) {
                    Some(SpatialHit::Center)
                } else {
                    spatial_hit(&g, from)
                };
                hit.map(|hit| SpatialDrag {
                    kind,
                    hit,
                    from,
                    start: vals.clone(),
                    g0: g.clone(),
                })
            });
        }

        let mut cur_vals = vals;
        if let (Some(dg), true, Some(to)) = (
            drag.as_ref(),
            resp.dragged_by(egui::PointerButton::Primary),
            pointer,
        ) {
            let updates = spatial_drag(kind, &dg.start, &dg.g0, img, dg.hit, dg.from, to);
            if !updates.is_empty() {
                for &(i, nv) in &updates {
                    if let Some(slot_v) = cur_vals.get_mut(i) {
                        *slot_v = nv;
                    }
                }
                self.write_fx_params(target, slot, local_t, &updates);
            }
        }
        if resp.drag_stopped() {
            drag = None;
        }
        match &drag {
            Some(dg) => ui.data_mut(|d| d.insert_temp(drag_id, dg.clone())),
            None => ui.data_mut(|d| d.remove::<SpatialDrag>(drag_id)),
        }

        let hover = pointer.and_then(|p| {
            if kind == FxKind::OffsetWrap && img.contains(p) {
                Some(SpatialHit::Center)
            } else {
                spatial_hit(&g, p)
            }
        });
        let active = drag.as_ref().map(|d| d.hit);
        if let Some(h) = active.or(hover) {
            let cur = match h {
                SpatialHit::Tip if matches!(kind, FxKind::Swirl | FxKind::BumpMap) => {
                    crate::cursors::NeovegCursor::Rotate
                }
                SpatialHit::BoxCorner(0 | 2) => {
                    crate::cursors::NeovegCursor::System(egui::CursorIcon::ResizeNwSe)
                }
                SpatialHit::BoxCorner(_) => {
                    crate::cursors::NeovegCursor::System(egui::CursorIcon::ResizeNeSw)
                }
                _ => crate::cursors::NeovegCursor::Move,
            };
            crate::cursors::render_cursor(ui.ctx(), cur, &self.theme, self.prefs.custom_cursors);
        }

        let p = ui.painter_at(ui.clip_rect());
        let ring_col = if active == Some(SpatialHit::Ring) {
            SIZE_COL
        } else if hover == Some(SpatialHit::Ring) {
            self.theme.accent
        } else {
            IDLE_COL
        };
        if g.radius > 0.0 {
            if let Some(shape) = g.cookie_shape {
                draw_cookie_silhouette(&p, g.center, g.radius, shape, ring_col);
            } else {
                p.circle_stroke(
                    g.center,
                    g.radius,
                    Stroke::new(3.0_f32, Color32::from_black_alpha(150)),
                );
                p.circle_stroke(g.center, g.radius, Stroke::new(1.5_f32, ring_col));
            }
            // Alça visível no lado direito do anel para indicar arraste de raio
            let rh = pos2(g.center.x + g.radius, g.center.y);
            draw_handle(&p, rh, Color32::WHITE);
        }

        if let Some(tip) = g.tip {
            let tcol = if active == Some(SpatialHit::Tip) {
                TURN_COL
            } else if hover == Some(SpatialHit::Tip) {
                self.theme.accent
            } else {
                IDLE_COL
            };
            p.line_segment(
                [g.center, tip],
                Stroke::new(3.0_f32, Color32::from_black_alpha(150)),
            );
            p.line_segment([g.center, tip], Stroke::new(1.6_f32, tcol));
            draw_handle(&p, tip, tcol);
        }

        if let Some(r) = g.box_rect {
            let bcol = match active {
                Some(SpatialHit::BoxInside) => MOVE_COL,
                Some(SpatialHit::BoxCorner(_)) => SIZE_COL,
                _ => IDLE_COL,
            };
            p.rect_stroke(
                r,
                0.0,
                Stroke::new(3.0_f32, Color32::from_black_alpha(150)),
                egui::StrokeKind::Middle,
            );
            p.rect_stroke(r, 0.0, Stroke::new(1.5_f32, bcol), egui::StrokeKind::Middle);
            for c in box_corners(r) {
                let hr = Rect::from_center_size(c, vec2(7.0, 7.0));
                p.rect_filled(hr, 0.0, Color32::WHITE);
                p.rect_stroke(
                    hr,
                    0.0,
                    Stroke::new(1.0_f32, Color32::from_gray(30)),
                    egui::StrokeKind::Inside,
                );
            }
        }

        let ccol = if active == Some(SpatialHit::Center) {
            MOVE_COL
        } else if hover == Some(SpatialHit::Center) {
            self.theme.accent
        } else {
            IDLE_COL
        };
        if g.movable_center || g.tip.is_some() {
            draw_crosshair(&p, g.center, ccol);
        }

        if let Some(dg) = &drag {
            let badge = match kind {
                FxKind::LensFlare => format!(
                    "X {:.0}%  Y {:.0}%  R {:.0}%",
                    val(&cur_vals, 0, 0.3) * 100.0,
                    val(&cur_vals, 1, 0.3) * 100.0,
                    val(&cur_vals, 3, 0.2) * 100.0
                ),
                FxKind::LightRays => format!(
                    "X {:.0}%  Y {:.0}%  L {:.0}%",
                    val(&cur_vals, 0, 0.5) * 100.0,
                    val(&cur_vals, 1, 0.5) * 100.0,
                    val(&cur_vals, 2, 0.4) * 100.0
                ),
                FxKind::CookieCutter => format!(
                    "X {:.0}%  Y {:.0}%  Tam {:.2}",
                    val(&cur_vals, 2, 0.5) * 100.0,
                    val(&cur_vals, 3, 0.5) * 100.0,
                    val(&cur_vals, 1, 0.5)
                ),
                FxKind::RadialBlur => format!(
                    "X {:.0}%  Y {:.0}%  {:.0}%",
                    val(&cur_vals, 1, 0.5) * 100.0,
                    val(&cur_vals, 2, 0.5) * 100.0,
                    val(&cur_vals, 0, 0.2) * 100.0
                ),
                FxKind::RadialPixelate => format!(
                    "X {:.0}%  Y {:.0}%",
                    val(&cur_vals, 2, 0.5) * 100.0,
                    val(&cur_vals, 3, 0.5) * 100.0
                ),
                FxKind::LensCorrection => format!(
                    "X {:.0}%  Y {:.0}%",
                    val(&cur_vals, 3, 0.5) * 100.0,
                    val(&cur_vals, 4, 0.5) * 100.0
                ),
                FxKind::Timecode => format!(
                    "X {:.0}%  Y {:.0}%  {:.0}%",
                    val(&cur_vals, 0, 50.0),
                    val(&cur_vals, 1, 88.0),
                    val(&cur_vals, 2, 100.0)
                ),
                FxKind::Swirl => format!(
                    "{:.0}°  R {:.2}",
                    val(&cur_vals, 0, 180.0),
                    val(&cur_vals, 1, 0.5)
                ),
                FxKind::Vignette | FxKind::Spherize | FxKind::PinchPunch => {
                    format!("R {:.2}", val(&cur_vals, 1, 0.5))
                }
                FxKind::LinearBlur => format!(
                    "{:.1}%  {:.0}°",
                    val(&cur_vals, 0, 2.0),
                    val(&cur_vals, 1, 0.0)
                ),
                FxKind::MotionBlur => format!(
                    "{:.1}%  {:.0}°",
                    val(&cur_vals, 1, 2.5),
                    val(&cur_vals, 0, 0.0)
                ),
                FxKind::DirectionalBlur => format!(
                    "{:.1}  {:.0}°",
                    val(&cur_vals, 0, 10.0),
                    val(&cur_vals, 1, 0.0)
                ),
                FxKind::BumpMap => format!("{:.0}°", val(&cur_vals, 1, 45.0)),
                FxKind::OffsetWrap => format!(
                    "X {:+.0}%  Y {:+.0}%",
                    val(&cur_vals, 0, 0.0),
                    val(&cur_vals, 1, 0.0)
                ),
                _ => String::new(),
            };
            if !badge.is_empty() {
                let anchor = if dg.hit == SpatialHit::Tip {
                    g.tip.unwrap_or(g.center)
                } else {
                    g.center
                };
                draw_hud_badge(&p, img, anchor, badge, &self.theme);
            }
        }
        true
    }

    /// Controle interativo de ângulo na Prévia de Vídeo para o gerador `GenSpec::Gradient`
    /// quando *Mídia gerada* está aberta e o evento aparece sob o cursor.
    pub(crate) fn gradient_gen_interacts(&mut self, ui: &mut egui::Ui, img: Rect) -> bool {
        let Some(mid) = self.dlg.gen_editor else {
            return false;
        };
        let Some(mi) = self.project.media.iter().position(|m| m.id == mid) else {
            return false;
        };
        let MediaSource::Generated(GenSpec::Gradient {
            a,
            b,
            angle,
            radial,
        }) = self.project.media[mi].source.clone()
        else {
            return false;
        };
        if radial {
            return false;
        }
        let under_cursor = self.project.tracks.iter().any(|t| {
            t.kind == TrackKind::Video
                && !t.mute
                && t.events.iter().any(|e| {
                    e.media_id == mid && self.cursor >= e.start && self.cursor <= e.start + e.length
                })
        });
        if !under_cursor {
            return false;
        }
        let center = img.center();
        let len = (img.width().min(img.height()) * 0.34).max(28.0);
        let rad = angle.to_radians();
        let tip = center + vec2(rad.cos(), rad.sin()) * len;
        let area = Rect::from_center_size(tip, vec2(26.0, 26.0)).intersect(ui.clip_rect());
        if !area.is_positive() {
            return true;
        }
        let resp = ui.interact(
            area,
            ui.id().with("gradient_angle_interact"),
            Sense::click_and_drag(),
        );
        let mut cur_angle = angle;
        if resp.dragged_by(egui::PointerButton::Primary) {
            if let Some(to) = resp.interact_pointer_pos() {
                if let Some(na) = gradient_angle_from_pointer(center, to) {
                    cur_angle = na;
                    self.apply_gradient_angle(mid, a, b, na, radial);
                }
            }
        }
        let active = resp.dragged_by(egui::PointerButton::Primary);
        if active || resp.hovered() {
            crate::cursors::render_cursor(
                ui.ctx(),
                crate::cursors::NeovegCursor::Rotate,
                &self.theme,
                self.prefs.custom_cursors,
            );
        }
        let col = if active {
            TURN_COL
        } else if resp.hovered() {
            self.theme.accent
        } else {
            IDLE_COL
        };
        let p = ui.painter_at(ui.clip_rect());
        let tip_now =
            center + vec2(cur_angle.to_radians().cos(), cur_angle.to_radians().sin()) * len;
        p.line_segment(
            [center, tip_now],
            Stroke::new(3.0_f32, Color32::from_black_alpha(150)),
        );
        p.line_segment([center, tip_now], Stroke::new(1.6_f32, col));
        draw_crosshair(&p, center, IDLE_COL);
        draw_handle(&p, tip_now, col);
        if active {
            draw_hud_badge(&p, img, tip_now, format!("{cur_angle:.0}°"), &self.theme);
        }
        true
    }

    fn apply_gradient_angle(
        &mut self,
        mid: Id,
        a: [f32; 4],
        b: [f32; 4],
        angle: f32,
        radial: bool,
    ) {
        let Some(mi) = self.project.media.iter().position(|m| m.id == mid) else {
            return;
        };
        if let Some(m) = self.project.media.get_mut(mi) {
            m.source = MediaSource::Generated(GenSpec::Gradient {
                a,
                b,
                angle,
                radial,
            });
        }
        self.media.invalidate_generated(mid);
        self.thumbs.remove(&mid);
        self.dialog_change();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img() -> Rect {
        Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 200.0))
    }

    #[test]
    fn lens_flare_e_cookie_cutter_movem_centro_e_raio() {
        let lf = vec![0.3, 0.3, 1.0, 0.2];
        let g = spatial_geom(FxKind::LensFlare, &lf, img());
        assert!(g.center.distance(pos2(120.0, 60.0)) < 1e-3);
        assert_eq!(spatial_hit(&g, pos2(120.0, 60.0)), Some(SpatialHit::Center));
        let u = spatial_drag(
            FxKind::LensFlare,
            &lf,
            &g,
            img(),
            SpatialHit::Center,
            pos2(120.0, 60.0),
            pos2(200.0, 100.0),
        );
        assert!((u[0].1 - 0.5).abs() < 1e-4 && (u[1].1 - 0.5).abs() < 1e-4);

        let cc = vec![3.0, 0.5, 0.5, 0.5, 0.01, 0.0];
        let gc = spatial_geom(FxKind::CookieCutter, &cc, img());
        assert_eq!(gc.cookie_shape, Some(3));
        let ur = spatial_drag(
            FxKind::CookieCutter,
            &cc,
            &gc,
            img(),
            SpatialHit::Ring,
            pos2(250.0, 100.0),
            pos2(300.0, 100.0),
        );
        assert_eq!(ur[0].0, 1);
        assert!((ur[0].1 - 1.0).abs() < 1e-3);
    }

    #[test]
    fn blur_direcional_swirl_timecode_e_gradiente() {
        let lb = vec![2.0, 0.0];
        let glb = spatial_geom(FxKind::LinearBlur, &lb, img());
        let tip = glb.tip.expect("ponta do vetor");
        assert_eq!(spatial_hit(&glb, tip), Some(SpatialHit::Tip));
        let u = spatial_drag(
            FxKind::LinearBlur,
            &lb,
            &glb,
            img(),
            SpatialHit::Tip,
            tip,
            pos2(200.0, 184.0),
        );
        assert_eq!(u[1].0, 1);
        assert!((u[1].1 - 90.0).abs() < 1.0);

        let tc = vec![50.0, 88.0, 100.0, 70.0, 0.0];
        let gtc = spatial_geom(FxKind::Timecode, &tc, img());
        let r = gtc.box_rect.expect("caixa timecode");
        let utc = spatial_drag(
            FxKind::Timecode,
            &tc,
            &gtc,
            img(),
            SpatialHit::BoxCorner(2),
            r.right_bottom(),
            gtc.center + (r.right_bottom() - gtc.center) * 2.0,
        );
        assert_eq!(utc[0].0, 2);
        assert!((utc[0].1 - 200.0).abs() < 0.5);

        assert_eq!(
            gradient_angle_from_pointer(pos2(100.0, 100.0), pos2(100.0, 150.0)),
            Some(90.0)
        );
        assert!(gradient_angle_from_pointer(pos2(100.0, 100.0), pos2(f32::NAN, 0.0)).is_none());
    }

    #[test]
    fn entradas_hostis_nunca_entram_em_panico() {
        let nan_v = [f32::NAN; 6];
        for kind in [
            FxKind::LensFlare,
            FxKind::LightRays,
            FxKind::CookieCutter,
            FxKind::RadialBlur,
            FxKind::Timecode,
            FxKind::Swirl,
            FxKind::LinearBlur,
            FxKind::MotionBlur,
            FxKind::DirectionalBlur,
            FxKind::BumpMap,
            FxKind::OffsetWrap,
        ] {
            assert!(supports_spatial_interact(kind));
            let g = spatial_geom(kind, &nan_v, img());
            assert!(finite(g.center));
            assert!(spatial_drag(
                kind,
                &nan_v,
                &g,
                img(),
                SpatialHit::Center,
                pos2(0.0, 0.0),
                pos2(f32::NAN, 1.0)
            )
            .is_empty());
        }
    }
}
