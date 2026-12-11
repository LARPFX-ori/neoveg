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
use crate::App;
use eframe::egui::{self, vec2, Color32, Pos2, Rect, Sense, Shape, Stroke, Vec2};
use neoveg_common::time::Ticks;
use neoveg_engine::mask::MaskPath;
use neoveg_engine::model::{FxInstance, FxKind};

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

/// Máscara Bézier na tela: caixa envolvente, centro e pontos da curva.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MaskGeom {
    /// Caixa envolvente: superior esquerdo, superior direito, inferior direito, inferior esquerdo.
    pub corners: [Pos2; 4],
    pub center: Pos2,
    pub ring: f32,
    pub points: Vec<Pos2>,
}

fn to_screen(img: Rect, p: [f32; 2]) -> Pos2 {
    img.min + vec2(p[0] * img.width(), p[1] * img.height())
}

pub(crate) fn mask_geom(path: &MaskPath, img: Rect) -> Option<MaskGeom> {
    let (lo, hi) = path.bounds()?;
    let (a, b) = (to_screen(img, lo), to_screen(img, hi));
    Some(MaskGeom {
        corners: [a, Pos2::new(b.x, a.y), b, Pos2::new(a.x, b.y)],
        center: mid(a, b),
        ring: ((b.x - a.x).abs().min((b.y - a.y).abs()) * 0.3).max(0.0),
        points: path
            .vertices
            .iter()
            .map(|v| to_screen(img, v.point))
            .collect(),
    })
}

/// O que está sob o ponteiro na máscara.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MaskHit {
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
            FxTarget::Track(_) => self.cursor,
            _ => return None,
        };
        let fx = self.fx_chain_mut(target)?.get(slot)?;
        (fx.kind == kind && fx.enabled).then(|| (target, slot, local_t, fx.clone()))
    }

    /// Controles do efeito selecionado na janela de efeitos sobre o quadro
    /// desenhado em `img`. Retorna `true` quando um controle de efeito está ativo.
    pub(crate) fn fx_interacts(&mut self, ui: &mut egui::Ui, img: Rect) -> bool {
        let kind = self
            .dlg
            .fx_target
            .zip(self.dlg.fx_selected_slot)
            .and_then(|(t, s)| self.fx_chain_mut(t)?.get(s).map(|f| f.kind));
        match kind {
            Some(FxKind::Crop) => self.crop_interacts(ui, img),
            Some(FxKind::BezierMasking) => self.mask_interacts(ui, img),
            Some(FxKind::PictureInPicture) => self.pip_interacts(ui, img),
            Some(k) if crate::spatial_fx_interact::supports_spatial_interact(k) => {
                self.spatial_fx_interacts(ui, img, k)
            }
            _ => false,
        }
    }

    fn crop_interacts(&mut self, ui: &mut egui::Ui, img: Rect) -> bool {
        let drag_id = ui.id().with("crop_interact_drag");
        let Some((target, slot, local_t, fx)) = self.active_fx(FxKind::Crop) else {
            ui.data_mut(|d| d.remove::<FxDrag<CropHit>>(drag_id));
            return false;
        };
        let vals = fx.values(local_t);
        let g = crop_geom(&vals, img);
        let area = Rect::from_points(&g.corners)
            .expand(HIT + 2.0)
            .intersect(ui.clip_rect());
        if !area.is_positive() {
            return true;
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
            let updates = crop_drag(&dg.start, img, dg.hit, dg.from, to);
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
        true
    }

    fn mask_interacts(&mut self, ui: &mut egui::Ui, img: Rect) -> bool {
        let drag_id = ui.id().with("mask_interact_drag");
        let Some((target, slot, local_t, fx)) = self.active_fx(FxKind::BezierMasking) else {
            ui.data_mut(|d| d.remove::<FxDrag<MaskHit>>(drag_id));
            return false;
        };
        let Some(md) = fx.bezier_mask.as_deref() else {
            return false;
        };
        let (path, feather, opacity, expansion) = md.evaluate_at(local_t);
        let Some(g) = mask_geom(&path, img) else {
            return false;
        };
        let mut pts: Vec<Pos2> = g.corners.to_vec();
        pts.extend(g.points.iter().copied());
        let area = Rect::from_points(&pts)
            .expand(HIT + 2.0)
            .intersect(ui.clip_rect());
        if !area.is_positive() {
            return true;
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
            let new_path = dg
                .start_path
                .as_ref()
                .and_then(|sp| mask_drag(sp, img, dg.hit, dg.from, to));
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
            Some(MaskHit::Point(_) | MaskHit::Corner(_) | MaskHit::Edge(_)) => SIZE_COL,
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
        for &q in &g.points {
            p.circle_filled(q, 3.5, Color32::from_rgb(255, 200, 60));
            p.circle_stroke(q, 3.5, Stroke::new(1.0_f32, Color32::from_gray(30)));
        }
        true
    }

    /// Grava valores de parâmetros como a janela de efeitos: quadro-chave no
    /// cursor quando o parâmetro é animado; um passo de desfazer por arraste.
    pub(crate) fn write_fx_params(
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
}
