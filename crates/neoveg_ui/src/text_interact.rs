//! Controles interativos de texto (`GenSpec::Text`) direto na Prévia de Vídeo
//! (VEGAS Pro: *Titles & Text* interacts).
//!
//! - Arrastar dentro da caixa move `x` e `y` com guias de encaixe no centro
//!   (`0.5`) e nas margens seguras de título (`0.1` / `0.9`); segurar `Alt`
//!   desativa o encaixe durante o arraste.
//! - Arrastar qualquer um dos 4 cantos redimensiona o tamanho da fonte (`size`)
//!   proporcionalmente a partir do centro do texto.
//! - Arrastar as alças laterais (esquerda/direita) ajusta a largura de quebra
//!   automática (`wrap_width`) e ativa `wrap`.
//! - Duplo clique sobre a caixa abre edição direta do texto sobre a Prévia de
//!   Vídeo (`Esc` ou `Ctrl+Enter` ou clique fora conclui).

use crate::App;
use eframe::egui::{self, pos2, vec2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke};
use neoveg_common::tr;
use neoveg_engine::media::generate::measure_text_bounds;
use neoveg_engine::model::{GenSpec, Id, MediaSource, TextSpec, TrackKind};

/// Raio em pixels para capturar cantos e alças laterais.
const HIT: f32 = 8.0;
/// Folga visual (em pixels) ao redor do bloco de texto medido.
const BOX_PAD: f32 = 6.0;
/// Tamanho mínimo da caixa na tela para manter textos curtos/vazios clicáveis.
const MIN_BOX_W: f32 = 36.0;
const MIN_BOX_H: f32 = 22.0;
/// Faixa de encaixe normalizada (1,5% da largura/altura do quadro).
const SNAP_THRESH: f32 = 0.015;
/// Linhas de encaixe: margem segura esquerda/topo, centro e direita/base.
const SNAP_TARGETS: [f32; 3] = [0.1, 0.5, 0.9];

const MOVE_COL: Color32 = Color32::from_rgb(70, 220, 90);
const SIZE_COL: Color32 = Color32::from_rgb(240, 70, 60);
const IDLE_COL: Color32 = Color32::from_rgb(235, 235, 235);

fn finite(p: Pos2) -> bool {
    p.x.is_finite() && p.y.is_finite()
}

/// Geometria na tela dos controles interativos de texto sobre `img`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TextGeom {
    /// Caixa envolvente com margem visual de respiro.
    pub rect: Rect,
    /// Centro lógico do texto na tela (`x`, `y` + deslocamento de animação).
    pub center: Pos2,
    /// Cantos: superior esquerdo, superior direito, inferior direito, inferior esquerdo.
    pub corners: [Pos2; 4],
    /// Alças laterais (0 = esquerda, 1 = direita) para ajustar `wrap_width`.
    pub sides: [Pos2; 2],
}

/// Calcula a geometria na tela a partir dos limites normalizados retornados por
/// `measure_text_bounds`.
pub(crate) fn text_geom(bounds: [f32; 4], anchor: [f32; 2], img: Rect) -> TextGeom {
    let w = img.width().max(1.0);
    let h = img.height().max(1.0);
    let x0 = if bounds[0].is_finite() {
        bounds[0]
    } else {
        0.4
    };
    let y0 = if bounds[1].is_finite() {
        bounds[1]
    } else {
        0.45
    };
    let x1 = if bounds[2].is_finite() {
        bounds[2]
    } else {
        0.6
    };
    let y1 = if bounds[3].is_finite() {
        bounds[3]
    } else {
        0.55
    };
    let cx = if anchor[0].is_finite() {
        anchor[0]
    } else {
        0.5
    };
    let cy = if anchor[1].is_finite() {
        anchor[1]
    } else {
        0.5
    };

    let mut min_x = img.min.x + x0.min(x1) * w - BOX_PAD;
    let mut max_x = img.min.x + x0.max(x1) * w + BOX_PAD;
    let mut min_y = img.min.y + y0.min(y1) * h - BOX_PAD;
    let mut max_y = img.min.y + y0.max(y1) * h + BOX_PAD;

    if max_x - min_x < MIN_BOX_W {
        let mid_x = (min_x + max_x) * 0.5;
        min_x = mid_x - MIN_BOX_W * 0.5;
        max_x = mid_x + MIN_BOX_W * 0.5;
    }
    if max_y - min_y < MIN_BOX_H {
        let mid_y = (min_y + max_y) * 0.5;
        min_y = mid_y - MIN_BOX_H * 0.5;
        max_y = mid_y + MIN_BOX_H * 0.5;
    }

    let rect = Rect::from_min_max(pos2(min_x, min_y), pos2(max_x, max_y));
    let center = pos2(img.min.x + cx * w, img.min.y + cy * h);
    let mid_y = rect.center().y;
    TextGeom {
        rect,
        center,
        corners: [
            rect.left_top(),
            rect.right_top(),
            rect.right_bottom(),
            rect.left_bottom(),
        ],
        sides: [pos2(rect.left(), mid_y), pos2(rect.right(), mid_y)],
    }
}

/// Alvo sob o ponteiro na caixa de texto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextHit {
    /// Canto `0..4` (redimensiona `size`).
    Corner(usize),
    /// Lado `0` (esquerda) ou `1` (direita) (ajusta `wrap_width` e ativa `wrap`).
    Side(usize),
    /// Interior da caixa (move `x`/`y` ou duplo clique para editar o texto).
    Inside,
}

pub(crate) fn text_hit(g: &TextGeom, p: Pos2) -> Option<TextHit> {
    if !finite(p) {
        return None;
    }
    if let Some(i) = (0..4).find(|&i| g.corners[i].distance(p) <= HIT) {
        return Some(TextHit::Corner(i));
    }
    if let Some(i) = (0..2).find(|&i| g.sides[i].distance(p) <= HIT) {
        return Some(TextHit::Side(i));
    }
    g.rect.contains(p).then_some(TextHit::Inside)
}

/// Resultado de um passo de arraste no texto, incluindo linhas de encaixe ativas.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TextDragResult {
    pub spec: TextSpec,
    pub snap_x: Option<f32>,
    pub snap_y: Option<f32>,
}

fn snap_axis_with_guides(v: f32, custom_guides: &[f32]) -> (f32, Option<f32>) {
    if let Some(g) = crate::preview_interact_tools::snap_to_custom_guides(v, custom_guides) {
        return (g, Some(g));
    }
    for &t in &SNAP_TARGETS {
        if (v - t).abs() <= SNAP_THRESH {
            return (t, Some(t));
        }
    }
    (v, None)
}

/// Calcula o novo `TextSpec` ao arrastar `hit` de `from` até `to`.
#[cfg(test)]
pub(crate) fn text_drag(
    start: &TextSpec,
    g0: &TextGeom,
    img: Rect,
    hit: TextHit,
    from: Pos2,
    to: Pos2,
    snap: bool,
) -> TextDragResult {
    text_drag_with_guides(start, g0, img, hit, from, to, snap, &[], &[])
}

/// Calcula o novo `TextSpec` ao arrastar `hit` de `from` até `to`, considerando
/// também guias personalizadas puxadas das réguas.
#[allow(clippy::too_many_arguments)]
pub(crate) fn text_drag_with_guides(
    start: &TextSpec,
    g0: &TextGeom,
    img: Rect,
    hit: TextHit,
    from: Pos2,
    to: Pos2,
    snap: bool,
    guides_v: &[f32],
    guides_h: &[f32],
) -> TextDragResult {
    let mut out = start.clone();
    if !finite(from) || !finite(to) || img.width() <= 0.0 || img.height() <= 0.0 {
        return TextDragResult {
            spec: out,
            snap_x: None,
            snap_y: None,
        };
    }
    let w = img.width().max(1.0);
    let h = img.height().max(1.0);
    let d = to - from;
    if !d.x.is_finite() || !d.y.is_finite() {
        return TextDragResult {
            spec: out,
            snap_x: None,
            snap_y: None,
        };
    }

    match hit {
        TextHit::Inside => {
            let sx = if start.x.is_finite() { start.x } else { 0.5 };
            let sy = if start.y.is_finite() { start.y } else { 0.5 };
            let raw_x = (sx + d.x / w).clamp(-0.5, 1.5);
            let raw_y = (sy + d.y / h).clamp(-0.5, 1.5);
            let (nx, snap_x) = if snap {
                snap_axis_with_guides(raw_x, guides_v)
            } else {
                (raw_x, None)
            };
            let (ny, snap_y) = if snap {
                snap_axis_with_guides(raw_y, guides_h)
            } else {
                (raw_y, None)
            };
            out.x = nx;
            out.y = ny;
            TextDragResult {
                spec: out,
                snap_x,
                snap_y,
            }
        }
        TextHit::Corner(_) => {
            let r0 = from.distance(g0.center);
            let r1 = to.distance(g0.center);
            if r0 >= 2.0 && r1.is_finite() {
                let base_size = if start.size.is_finite() {
                    start.size.clamp(1.0, 60.0)
                } else {
                    10.0
                };
                let factor = (r1 / r0).clamp(0.05, 20.0);
                out.size = (base_size * factor).clamp(1.0, 60.0);
            }
            TextDragResult {
                spec: out,
                snap_x: None,
                snap_y: None,
            }
        }
        TextHit::Side(_) => {
            let half_px = (to.x - g0.center.x).abs();
            if half_px.is_finite() {
                let pct = ((2.0 * half_px / w) * 100.0).clamp(10.0, 100.0);
                out.wrap = true;
                out.wrap_width = pct;
            }
            TextDragResult {
                spec: out,
                snap_x: None,
                snap_y: None,
            }
        }
    }
}

#[derive(Clone, Debug)]
struct TextDrag {
    mid: Id,
    hit: TextHit,
    from: Pos2,
    start: TextSpec,
    g0: TextGeom,
    snap_x: Option<f32>,
    snap_y: Option<f32>,
}

#[derive(Clone, Copy, Debug)]
struct TextInlineEdit {
    mid: Id,
    just_opened: bool,
}

fn draw_box_frame(p: &egui::Painter, corners: &[Pos2; 4], col: Color32) {
    let mut ring: Vec<Pos2> = corners.to_vec();
    ring.push(corners[0]);
    p.add(Shape::line(
        ring.clone(),
        Stroke::new(3.0_f32, Color32::from_black_alpha(150)),
    ));
    p.add(Shape::line(ring, Stroke::new(1.5_f32, col)));
}

fn draw_corner_handle(p: &egui::Painter, at: Pos2) {
    let r = Rect::from_center_size(at, vec2(7.0, 7.0));
    p.rect_filled(r, 0.0, Color32::WHITE);
    p.rect_stroke(
        r,
        0.0,
        Stroke::new(1.0_f32, Color32::from_gray(30)),
        egui::StrokeKind::Inside,
    );
}

fn draw_side_handle(p: &egui::Painter, at: Pos2) {
    let r = Rect::from_center_size(at, vec2(4.5, 13.0));
    p.rect_filled(r, 1.5, Color32::WHITE);
    p.rect_stroke(
        r,
        1.5,
        Stroke::new(1.0_f32, Color32::from_gray(30)),
        egui::StrokeKind::Inside,
    );
}

fn draw_crosshair(p: &egui::Painter, c: Pos2, col: Color32) {
    let arm = 5.0;
    let shadow = Stroke::new(2.5_f32, Color32::from_black_alpha(150));
    let fg = Stroke::new(1.2_f32, col);
    for (a, b) in [
        (pos2(c.x - arm, c.y), pos2(c.x + arm, c.y)),
        (pos2(c.x, c.y - arm), pos2(c.x, c.y + arm)),
    ] {
        p.line_segment([a, b], shadow);
        p.line_segment([a, b], fg);
    }
}

impl App {
    /// Localiza a mídia `GenSpec::Text` ativa sob o cursor da timeline:
    /// 1) edição inline em andamento;
    /// 2) janela *Mídia gerada* aberta cujo evento está sob o cursor;
    /// 3) evento de texto selecionado sob o cursor na trilha de vídeo visível mais alta.
    fn active_text_target(&self, inline_mid: Option<Id>) -> Option<(Id, f64, TextSpec)> {
        let any_video_solo = self
            .project
            .tracks
            .iter()
            .any(|t| t.kind == TrackKind::Video && t.solo);
        let track_visible = |t: &neoveg_engine::model::Track| -> bool {
            t.kind == TrackKind::Video && !t.mute && (!any_video_solo || t.solo)
        };
        let event_local_t_for_media = |mid: Id| -> Option<f64> {
            for t in &self.project.tracks {
                if !track_visible(t) {
                    continue;
                }
                for e in &t.events {
                    if e.media_id == mid
                        && self.cursor >= e.start
                        && self.cursor <= e.start + e.length
                    {
                        return Some((self.cursor - e.start).as_secs_f64());
                    }
                }
            }
            None
        };
        let text_spec_for = |mid: Id| -> Option<TextSpec> {
            self.project.media(mid).and_then(|m| match &m.source {
                MediaSource::Generated(GenSpec::Text(ts)) => Some(ts.clone()),
                _ => None,
            })
        };

        if let Some(mid) = inline_mid {
            if let Some(ts) = text_spec_for(mid) {
                let local_t = event_local_t_for_media(mid).unwrap_or(0.0);
                return Some((mid, local_t, ts));
            }
        }

        if let Some(mid) = self.dlg.gen_editor {
            if let (Some(ts), Some(local_t)) = (text_spec_for(mid), event_local_t_for_media(mid)) {
                return Some((mid, local_t, ts));
            }
        }

        for t in &self.project.tracks {
            if !track_visible(t) {
                continue;
            }
            for e in &t.events {
                if !self.sel_events.contains(&e.id) {
                    continue;
                }
                if self.cursor < e.start || self.cursor > e.start + e.length {
                    continue;
                }
                if let Some(ts) = text_spec_for(e.media_id) {
                    let local_t = (self.cursor - e.start).as_secs_f64();
                    return Some((e.media_id, local_t, ts));
                }
            }
        }
        None
    }

    /// Aplica alteração no `TextSpec` da mídia `mid`, sincroniza nomes, limpa cache
    /// gerado e registra um passo único de Desfazer via `dialog_change`.
    fn apply_text_spec(&mut self, mid: Id, new_spec: TextSpec) {
        let Some(mi) = self.project.media.iter().position(|m| m.id == mid) else {
            return;
        };
        let lang = self.lang();
        let spec = GenSpec::Text(new_spec);
        let label = spec.label_in(lang);
        if let Some(m) = self.project.media.get_mut(mi) {
            m.source = MediaSource::Generated(spec);
            m.name = label.clone();
        }
        for t in &mut self.project.tracks {
            for e in &mut t.events {
                if e.media_id == mid {
                    e.name = label.clone();
                }
            }
        }
        self.media.invalidate_generated(mid);
        self.thumbs.remove(&mid);
        self.dialog_change();
    }

    /// Desenha e trata os controles interativos de texto sobre a Prévia de Vídeo.
    pub(crate) fn text_interacts(&mut self, ui: &mut egui::Ui, img: Rect) {
        let drag_id = ui.id().with("text_interact_drag");
        let inline_id = ui.id().with("text_interact_inline");
        let mut inline: Option<TextInlineEdit> = ui.data(|d| d.get_temp(inline_id));

        let Some((mid, local_t, ts)) = self.active_text_target(inline.map(|i| i.mid)) else {
            ui.data_mut(|d| {
                d.remove::<TextDrag>(drag_id);
                d.remove::<TextInlineEdit>(inline_id);
            });
            return;
        };
        if inline.is_some_and(|i| i.mid != mid) {
            inline = None;
        }

        let pw = self.project.settings.width.max(1);
        let ph = self.project.settings.height.max(1);
        let (bounds, anchor) = measure_text_bounds(&ts, local_t, pw, ph, &self.media.fonts);
        let g = text_geom(bounds, anchor, img);

        // Modo de edição inline direto na Prévia de Vídeo (aberto por duplo clique)
        if let Some(mut ed) = inline {
            let p = ui.painter_at(ui.clip_rect());
            draw_box_frame(&p, &g.corners, self.theme.accent);
            let close = self.show_inline_text_editor(ui, img, &g, mid, &ts, &mut ed);
            if close {
                ui.data_mut(|d| d.remove::<TextInlineEdit>(inline_id));
            } else {
                ui.data_mut(|d| d.insert_temp(inline_id, ed));
            }
            ui.data_mut(|d| d.remove::<TextDrag>(drag_id));
            return;
        }

        let area = g.rect.expand(HIT + 2.0).intersect(ui.clip_rect());
        if !area.is_positive() {
            return;
        }
        let resp = ui.interact(area, ui.id().with("text_interact"), Sense::click_and_drag());
        let pointer = resp.hover_pos().or_else(|| resp.interact_pointer_pos());
        let mut drag: Option<TextDrag> = ui.data(|d| d.get_temp(drag_id));
        if drag.as_ref().is_some_and(|d| d.mid != mid) {
            drag = None;
        }

        if resp.double_clicked_by(egui::PointerButton::Primary) {
            let at = pointer.or_else(|| ui.input(|i| i.pointer.press_origin()));
            if at.and_then(|pos| text_hit(&g, pos)) == Some(TextHit::Inside) {
                ui.data_mut(|d| {
                    d.remove::<TextDrag>(drag_id);
                    d.insert_temp(
                        inline_id,
                        TextInlineEdit {
                            mid,
                            just_opened: true,
                        },
                    );
                });
                return;
            }
        }

        if resp.drag_started_by(egui::PointerButton::Primary) {
            let from = ui.input(|i| i.pointer.press_origin()).or(pointer);
            drag = from.and_then(|from| {
                text_hit(&g, from).map(|hit| TextDrag {
                    mid,
                    hit,
                    from,
                    start: ts.clone(),
                    g0: g,
                    snap_x: None,
                    snap_y: None,
                })
            });
        }

        let mut current_spec = ts;
        if let (Some(dg), true, Some(to)) = (
            drag.as_mut(),
            resp.dragged_by(egui::PointerButton::Primary),
            pointer,
        ) {
            let snap = !ui.input(|i| i.modifiers.alt);
            let res = text_drag_with_guides(
                &dg.start,
                &dg.g0,
                img,
                dg.hit,
                dg.from,
                to,
                snap,
                &self.preview_guides.vertical,
                &self.preview_guides.horizontal,
            );
            dg.snap_x = res.snap_x;
            dg.snap_y = res.snap_y;
            if res.spec != current_spec {
                current_spec = res.spec.clone();
                self.apply_text_spec(mid, res.spec);
            }
        }

        if resp.drag_stopped() {
            drag = None;
        }
        match &drag {
            Some(dg) => ui.data_mut(|d| d.insert_temp(drag_id, dg.clone())),
            None => ui.data_mut(|d| d.remove::<TextDrag>(drag_id)),
        }

        let hover = pointer.and_then(|pos| text_hit(&g, pos));
        let active = drag.as_ref().map(|d| d.hit);
        if let Some(h) = active.or(hover) {
            let cur = match h {
                TextHit::Inside => crate::cursors::NeovegCursor::Move,
                TextHit::Side(_) => {
                    crate::cursors::NeovegCursor::System(egui::CursorIcon::ResizeHorizontal)
                }
                TextHit::Corner(0 | 2) => {
                    crate::cursors::NeovegCursor::System(egui::CursorIcon::ResizeNwSe)
                }
                TextHit::Corner(_) => {
                    crate::cursors::NeovegCursor::System(egui::CursorIcon::ResizeNeSw)
                }
            };
            crate::cursors::render_cursor(ui.ctx(), cur, &self.theme, self.prefs.custom_cursors);
        }

        let col = match active {
            Some(TextHit::Inside) => MOVE_COL,
            Some(TextHit::Corner(_) | TextHit::Side(_)) => SIZE_COL,
            None => {
                if hover.is_some() {
                    self.theme.accent
                } else {
                    IDLE_COL
                }
            }
        };

        let p = ui.painter_at(ui.clip_rect());

        // Linhas-guia de encaixe (centro / margem segura) durante o arraste
        if let Some(dg) = &drag {
            let guide_shadow = Stroke::new(2.5_f32, Color32::from_black_alpha(150));
            let guide_fg = Stroke::new(1.0_f32, self.theme.accent);
            if let Some(sx) = dg.snap_x {
                let gx = img.min.x + sx * img.width();
                let seg = [pos2(gx, img.top()), pos2(gx, img.bottom())];
                p.line_segment(seg, guide_shadow);
                p.line_segment(seg, guide_fg);
            }
            if let Some(sy) = dg.snap_y {
                let gy = img.min.y + sy * img.height();
                let seg = [pos2(img.left(), gy), pos2(img.right(), gy)];
                p.line_segment(seg, guide_shadow);
                p.line_segment(seg, guide_fg);
            }
        }

        draw_box_frame(&p, &g.corners, col);
        draw_crosshair(&p, g.center, col);
        for &c in &g.corners {
            draw_corner_handle(&p, c);
        }
        for &s in &g.sides {
            draw_side_handle(&p, s);
        }

        // Indicador numérico compacto enquanto arrasta
        if let Some(dg) = &drag {
            let badge = match dg.hit {
                TextHit::Inside => {
                    format!(
                        "X {:.1}%  Y {:.1}%",
                        current_spec.x * 100.0,
                        current_spec.y * 100.0
                    )
                }
                TextHit::Corner(_) => format!("{:.1}%", current_spec.size),
                TextHit::Side(_) => format!("W {:.0}%", current_spec.wrap_width),
            };
            let font = FontId::proportional(11.0);
            let galley = p.layout_no_wrap(badge, font, self.theme.text_primary);
            let pad = vec2(6.0, 3.0);
            let bsize = galley.size() + pad * 2.0;
            let bx = (g.rect.center().x - bsize.x * 0.5).clamp(
                img.left() + 4.0,
                (img.right() - bsize.x - 4.0).max(img.left() + 4.0),
            );
            let by = if g.rect.top() - bsize.y - 6.0 >= img.top() + 2.0 {
                g.rect.top() - bsize.y - 6.0
            } else {
                (g.rect.bottom() + 6.0).min((img.bottom() - bsize.y - 4.0).max(img.top() + 2.0))
            };
            let brect = Rect::from_min_size(pos2(bx, by), bsize);
            p.rect_filled(brect, 3.0, self.theme.menu_bg);
            p.rect_stroke(
                brect,
                3.0,
                Stroke::new(1.0_f32, self.theme.border_subtle),
                egui::StrokeKind::Inside,
            );
            p.galley(brect.min + pad, galley, self.theme.text_primary);
        }
    }

    fn show_inline_text_editor(
        &mut self,
        ui: &egui::Ui,
        img: Rect,
        g: &TextGeom,
        mid: Id,
        ts: &TextSpec,
        ed: &mut TextInlineEdit,
    ) -> bool {
        let lang = self.lang();
        let max_w = (img.width() - 16.0).max(160.0);
        let box_w = g.rect.width().clamp(200.0, max_w.min(460.0));
        let lines = ts.text.split('\n').count().clamp(2, 6);
        let est_h = (lines as f32 * 20.0 + 44.0).min((img.height() - 16.0).max(80.0));

        let px = (g.rect.center().x - box_w * 0.5).clamp(
            img.left() + 8.0,
            (img.right() - box_w - 8.0).max(img.left() + 8.0),
        );
        let py = (g.rect.center().y - est_h * 0.5).clamp(
            img.top() + 8.0,
            (img.bottom() - est_h - 8.0).max(img.top() + 8.0),
        );

        let mut buf = ts.text.clone();
        let mut close = false;
        let mut open_gen_dialog = false;

        let frame = egui::Frame::popup(ui.style())
            .fill(self.theme.menu_bg)
            .stroke(Stroke::new(1.5_f32, self.theme.accent))
            .inner_margin(egui::Margin::same(6));

        let area_resp = egui::Area::new(ui.id().with("text_inline_area"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos2(px, py))
            .show(ui.ctx(), |ui| {
                frame.show(ui, |ui| {
                    ui.set_width(box_w);
                    ui.horizontal(|ui| {
                        if ui.small_button(tr(lang, "Mídia gerada")).clicked() {
                            open_gen_dialog = true;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("✕").clicked() {
                                close = true;
                            }
                            ui.label(
                                egui::RichText::new("Esc / Ctrl+Enter")
                                    .small()
                                    .color(self.theme.text_muted),
                            );
                        });
                    });
                    let edit_resp = ui.add(
                        egui::TextEdit::multiline(&mut buf)
                            .desired_width(box_w)
                            .desired_rows(lines),
                    );
                    if ed.just_opened {
                        edit_resp.request_focus();
                        ed.just_opened = false;
                    }
                    let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
                    let ctrl_enter =
                        ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter));
                    if esc || ctrl_enter {
                        close = true;
                    }
                });
            });

        if open_gen_dialog {
            self.dlg.gen_editor = Some(mid);
            close = true;
        }
        if buf != ts.text {
            let mut updated = ts.clone();
            updated.text = buf;
            self.apply_text_spec(mid, updated);
        }
        if !close && !ed.just_opened {
            let clicked_outside = ui.input(|i| {
                i.pointer.any_pressed()
                    && i.pointer
                        .interact_pos()
                        .is_some_and(|pos| !area_resp.response.rect.contains(pos))
            });
            if clicked_outside {
                close = true;
            }
        }
        close
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img() -> Rect {
        Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 200.0))
    }

    fn base_spec() -> TextSpec {
        TextSpec {
            text: "Neoveg".into(),
            size: 10.0,
            x: 0.5,
            y: 0.5,
            wrap: false,
            wrap_width: 80.0,
            ..TextSpec::default()
        }
    }

    fn base_geom() -> TextGeom {
        // Caixa de 25%..75% em X (100..300) e 40%..60% em Y (80..120)
        text_geom([0.25, 0.40, 0.75, 0.60], [0.5, 0.5], img())
    }

    #[test]
    fn texto_geometria_e_alvos_de_clique() {
        let g = base_geom();
        assert_eq!(g.center, pos2(200.0, 100.0));
        assert_eq!(text_hit(&g, g.corners[0]), Some(TextHit::Corner(0)));
        assert_eq!(text_hit(&g, g.corners[2]), Some(TextHit::Corner(2)));
        assert_eq!(text_hit(&g, g.sides[0]), Some(TextHit::Side(0)));
        assert_eq!(text_hit(&g, g.sides[1]), Some(TextHit::Side(1)));
        assert_eq!(text_hit(&g, pos2(200.0, 100.0)), Some(TextHit::Inside));
        assert_eq!(text_hit(&g, pos2(5.0, 5.0)), None);
        assert_eq!(text_hit(&g, pos2(f32::NAN, 10.0)), None);

        // Valores hostis geram geometria finita e clicável
        let gh = text_geom([f32::NAN; 4], [f32::INFINITY, f32::NEG_INFINITY], img());
        assert!(gh.corners.iter().all(|c| finite(*c)));
        assert!(gh.rect.width() >= MIN_BOX_W);
        assert!(gh.rect.height() >= MIN_BOX_H);
    }

    #[test]
    fn arrastar_texto_move_com_e_sem_encaixe() {
        let s = base_spec();
        let g = base_geom();

        // Mover 40 px em X (+0.10) e -20 px em Y (-0.10) sem encaixe
        let r = text_drag(
            &s,
            &g,
            img(),
            TextHit::Inside,
            pos2(200.0, 100.0),
            pos2(240.0, 80.0),
            false,
        );
        assert!((r.spec.x - 0.6).abs() < 1e-4);
        assert!((r.spec.y - 0.4).abs() < 1e-4);
        assert!(r.snap_x.is_none() && r.snap_y.is_none());

        // Mover perto do centro (0.505) com encaixe trava exatamente em 0.5
        let r_snap = text_drag(
            &s,
            &g,
            img(),
            TextHit::Inside,
            pos2(200.0, 100.0),
            pos2(202.0, 101.0),
            true,
        );
        assert_eq!(r_snap.spec.x, 0.5);
        assert_eq!(r_snap.spec.y, 0.5);
        assert_eq!(r_snap.snap_x, Some(0.5));
        assert_eq!(r_snap.snap_y, Some(0.5));

        // Margem segura (0.10) também encaixa
        let r_safe = text_drag(
            &s,
            &g,
            img(),
            TextHit::Inside,
            pos2(200.0, 100.0),
            pos2(42.0, 100.0),
            true,
        );
        assert_eq!(r_safe.spec.x, 0.1);
        assert_eq!(r_safe.snap_x, Some(0.1));
    }

    #[test]
    fn arrastar_canto_escala_tamanho_e_lado_ajusta_quebra() {
        let s = base_spec();
        let g = base_geom();

        // Dobrar a distância do centro ao canto dobra `size` (10 -> 20)
        let from = g.corners[2];
        let to = g.center + (from - g.center) * 2.0;
        let r = text_drag(&s, &g, img(), TextHit::Corner(2), from, to, true);
        assert!((r.spec.size - 20.0).abs() < 0.05);

        // Arrastar alça lateral direita para 150 px do centro (largura total 300/400 = 75%)
        let rw = text_drag(
            &s,
            &g,
            img(),
            TextHit::Side(1),
            g.sides[1],
            pos2(350.0, 100.0),
            true,
        );
        assert!(rw.spec.wrap);
        assert!((rw.spec.wrap_width - 75.0).abs() < 0.05);

        // Entradas hostis (NaN ou retângulo nulo) não alteram o texto nem entram em pânico
        let bad = text_drag(
            &s,
            &g,
            img(),
            TextHit::Inside,
            pos2(200.0, 100.0),
            pos2(f32::NAN, 100.0),
            true,
        );
        assert_eq!(bad.spec, s);
        let zero_rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(0.0, 0.0));
        let bad2 = text_drag(
            &s,
            &g,
            zero_rect,
            TextHit::Corner(0),
            pos2(0.0, 0.0),
            pos2(10.0, 10.0),
            true,
        );
        assert_eq!(bad2.spec, s);
    }
}
