//! Ferramentas interativas da Prévia de Vídeo (VEGAS Pro, manual p. 198):
//!
//! 1. **Guias personalizadas arrastáveis a partir das Réguas:**
//!    - Puxar para baixo a partir da régua superior cria uma guia horizontal;
//!    - Puxar para a direita a partir da régua esquerda cria uma guia vertical;
//!    - Arrastar qualquer guia existente reposiciona-a com leitura em pixels do
//!      projeto; arrastar de volta sobre a régua remove a guia;
//!    - As guias também alimentam o encaixe magnético de texto na prévia.
//! 2. **Conta-gotas (Eyedropper) direto na Prévia de Vídeo:**
//!    - Ativado na janela de efeitos para `ChromaKeyer`, `WhiteBalance`,
//!      `ColorCorrectorSecondary`, `Colorize` e `Border`;
//!    - Clicar ou arrastar um retângulo de amostragem média sobre o quadro
//!      amostra a cor real dos pixels com lupa RGB/Hex junto ao ponteiro.

use crate::App;
use eframe::egui::{self, pos2, vec2, Color32, FontId, Pos2, Rect, Sense, Stroke};
use neoveg_engine::model::FxKind;

/// Largura/altura da faixa das réguas na borda da Prévia (igual a `panels.rs`).
pub(crate) const RULER_THICKNESS: f32 = 14.0;
/// Raio em pixels para capturar uma guia personalizada existente.
const GUIDE_HIT: f32 = 5.0;
/// Limite de guias personalizadas por eixo (evita crescimento ilimitado).
const MAX_CUSTOM_GUIDES: usize = 32;
/// Faixa de encaixe magnético normalizada para guias personalizadas.
const GUIDE_SNAP_THRESH: f32 = 0.015;

const GUIDE_COL: Color32 = Color32::from_rgb(60, 210, 255);

fn finite(p: Pos2) -> bool {
    p.x.is_finite() && p.y.is_finite()
}

/// Guias personalizadas criadas arrastando das réguas da Prévia de Vídeo.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct PreviewGuidesState {
    /// Posições normalizadas (`0..1`) de guias horizontais (eixo Y).
    pub horizontal: Vec<f32>,
    /// Posições normalizadas (`0..1`) de guias verticais (eixo X).
    pub vertical: Vec<f32>,
}

impl PreviewGuidesState {
    pub(crate) fn is_empty(&self) -> bool {
        self.horizontal.is_empty() && self.vertical.is_empty()
    }

    pub(crate) fn clear(&mut self) {
        self.horizontal.clear();
        self.vertical.clear();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GuideAxis {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GuideHit {
    Horizontal(usize),
    Vertical(usize),
}

/// Detecta se o ponteiro está sobre a régua superior (guia horizontal) ou esquerda (vertical).
pub(crate) fn ruler_drag_axis(rect: Rect, p: Pos2) -> Option<GuideAxis> {
    if !finite(p) || !rect.contains(p) {
        return None;
    }
    let in_top = p.y <= rect.top() + RULER_THICKNESS && p.x >= rect.left() + RULER_THICKNESS;
    let in_left = p.x <= rect.left() + RULER_THICKNESS && p.y >= rect.top() + RULER_THICKNESS;
    if in_top {
        Some(GuideAxis::Horizontal)
    } else if in_left {
        Some(GuideAxis::Vertical)
    } else {
        None
    }
}

/// Detecta qual guia existente está sob o ponteiro `p`.
pub(crate) fn guide_hit(
    guides_h: &[f32],
    guides_v: &[f32],
    img: Rect,
    p: Pos2,
) -> Option<GuideHit> {
    if !finite(p) || img.width() <= 0.0 || img.height() <= 0.0 || !img.expand(GUIDE_HIT).contains(p)
    {
        return None;
    }
    for (i, &g) in guides_h.iter().enumerate() {
        if g.is_finite() {
            let y = img.top() + g * img.height();
            if (p.y - y).abs() <= GUIDE_HIT {
                return Some(GuideHit::Horizontal(i));
            }
        }
    }
    for (i, &g) in guides_v.iter().enumerate() {
        if g.is_finite() {
            let x = img.left() + g * img.width();
            if (p.x - x).abs() <= GUIDE_HIT {
                return Some(GuideHit::Vertical(i));
            }
        }
    }
    None
}

/// Converte a posição arrastada para fração válida `(0, 1)`; fora do quadro
/// (arrastada de volta sobre a régua ou além da borda) retorna `None` para remover.
pub(crate) fn apply_guide_drag(pos_norm: f32) -> Option<f32> {
    if pos_norm.is_finite() && pos_norm > 0.002 && pos_norm < 0.998 {
        Some(pos_norm)
    } else {
        None
    }
}

/// Encaixa `v` na guia personalizada mais próxima dentro de `GUIDE_SNAP_THRESH`.
pub(crate) fn snap_to_custom_guides(v: f32, guides: &[f32]) -> Option<f32> {
    if !v.is_finite() {
        return None;
    }
    let mut best: Option<(f32, f32)> = None;
    for &g in guides {
        if !g.is_finite() {
            continue;
        }
        let dist = (v - g).abs();
        if dist <= GUIDE_SNAP_THRESH && best.is_none_or(|(bd, _)| dist < bd) {
            best = Some((dist, g));
        }
    }
    best.map(|(_, g)| g)
}

#[derive(Clone, Copy, Debug)]
struct GuideDrag {
    axis: GuideAxis,
    index: usize,
}

// ---------------------------------------------------------------------------
// Conta-gotas (Eyedropper) na Prévia de Vídeo
// ---------------------------------------------------------------------------

/// Efeitos de vídeo que suportam amostragem de cor direta na Prévia de Vídeo.
pub(crate) fn supports_eyedropper(kind: FxKind) -> bool {
    matches!(
        kind,
        FxKind::ChromaKeyer
            | FxKind::WhiteBalance
            | FxKind::ColorCorrectorSecondary
            | FxKind::Colorize
            | FxKind::Border
    )
}

/// Amostra a cor RGB média (`0..1`) de um ponto ou retângulo normalizado `(u0,v0)..(u1,v1)`.
pub(crate) fn sample_rgba_region(
    img: &image::RgbaImage,
    u0: f32,
    v0: f32,
    u1: f32,
    v1: f32,
) -> Option<[f32; 3]> {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 || !u0.is_finite() || !v0.is_finite() || !u1.is_finite() || !v1.is_finite()
    {
        return None;
    }
    let min_u = u0.min(u1).clamp(0.0, 1.0);
    let max_u = u0.max(u1).clamp(0.0, 1.0);
    let min_v = v0.min(v1).clamp(0.0, 1.0);
    let max_v = v0.max(v1).clamp(0.0, 1.0);

    let x0 = ((min_u * (w - 1) as f32).round() as u32).min(w - 1);
    let x1 = ((max_u * (w - 1) as f32).round() as u32).min(w - 1);
    let y0 = ((min_v * (h - 1) as f32).round() as u32).min(h - 1);
    let y1 = ((max_v * (h - 1) as f32).round() as u32).min(h - 1);

    let span_x = (x1 - x0 + 1).max(1);
    let span_y = (y1 - y0 + 1).max(1);
    // Passo adaptativo para manter amostragem instantânea mesmo em áreas grandes
    let step_x = (span_x / 32).max(1);
    let step_y = (span_y / 32).max(1);

    let (mut sr, mut sg, mut sb, mut n) = (0.0f64, 0.0f64, 0.0f64, 0u64);
    let mut y = y0;
    while y <= y1 {
        let mut x = x0;
        while x <= x1 {
            if let Some(px) = img.get_pixel_checked(x, y) {
                sr += f64::from(px[0]) / 255.0;
                sg += f64::from(px[1]) / 255.0;
                sb += f64::from(px[2]) / 255.0;
                n = n.saturating_add(1);
            }
            x = x.saturating_add(step_x);
        }
        y = y.saturating_add(step_y);
    }
    if n == 0 {
        return None;
    }
    let inv = 1.0 / n as f64;
    Some([
        (sr * inv).clamp(0.0, 1.0) as f32,
        (sg * inv).clamp(0.0, 1.0) as f32,
        (sb * inv).clamp(0.0, 1.0) as f32,
    ])
}

/// Converte RGB (`0..1`) para matiz em graus (`0..360`) para `ColorCorrectorSecondary`.
pub(crate) fn rgb_to_hue_deg(rgb: [f32; 3]) -> f32 {
    let r = rgb[0].clamp(0.0, 1.0);
    let g = rgb[1].clamp(0.0, 1.0);
    let b = rgb[2].clamp(0.0, 1.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    if d <= 1e-6 {
        return 0.0;
    }
    let h = if (max - r).abs() <= 1e-6 {
        ((g - b) / d).rem_euclid(6.0)
    } else if (max - g).abs() <= 1e-6 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h * 60.0).rem_euclid(360.0)
}

/// Mapeia a cor RGB amostrada nos índices de parâmetros do efeito selecionado.
pub(crate) fn eyedropper_updates(kind: FxKind, rgb: [f32; 3]) -> Vec<(usize, f32)> {
    let [r, g, b] = [
        rgb[0].clamp(0.0, 1.0),
        rgb[1].clamp(0.0, 1.0),
        rgb[2].clamp(0.0, 1.0),
    ];
    match kind {
        FxKind::ChromaKeyer | FxKind::Colorize => vec![(0, r), (1, g), (2, b)],
        FxKind::WhiteBalance => vec![(0, r.max(0.05)), (1, g.max(0.05)), (2, b.max(0.05))],
        FxKind::ColorCorrectorSecondary => vec![(0, rgb_to_hue_deg([r, g, b]))],
        FxKind::Border => vec![(1, r), (2, g), (3, b)],
        _ => Vec::new(),
    }
}

fn draw_pill(
    p: &egui::Painter,
    bounds: Rect,
    anchor: Pos2,
    text: String,
    swatch: Option<Color32>,
    theme: &crate::theme::ThemeColors,
) {
    let galley = p.layout_no_wrap(text, FontId::proportional(11.0), theme.text_primary);
    let pad = vec2(6.0, 3.0);
    let sw_w = if swatch.is_some() { 15.0 } else { 0.0 };
    let bsize = vec2(
        galley.size().x + pad.x * 2.0 + sw_w,
        galley.size().y + pad.y * 2.0,
    );
    let bx = (anchor.x + 12.0).clamp(
        bounds.left() + 4.0,
        (bounds.right() - bsize.x - 4.0).max(bounds.left() + 4.0),
    );
    let by = (anchor.y - bsize.y - 8.0).clamp(
        bounds.top() + 4.0,
        (bounds.bottom() - bsize.y - 4.0).max(bounds.top() + 4.0),
    );
    let r = Rect::from_min_size(pos2(bx, by), bsize);
    p.rect_filled(r, 3.0, theme.menu_bg);
    p.rect_stroke(
        r,
        3.0,
        Stroke::new(1.0_f32, theme.border_subtle),
        egui::StrokeKind::Inside,
    );
    if let Some(c) = swatch {
        let sr = Rect::from_min_size(pos2(r.left() + pad.x, r.center().y - 5.5), vec2(11.0, 11.0));
        p.rect_filled(sr, 2.0, c);
        p.rect_stroke(
            sr,
            2.0,
            Stroke::new(1.0_f32, theme.border),
            egui::StrokeKind::Inside,
        );
    }
    p.galley(
        pos2(r.left() + pad.x + sw_w, r.top() + pad.y),
        galley,
        theme.text_primary,
    );
}

impl App {
    /// Conta-gotas interativo direto sobre a Prévia de Vídeo. Retorna `true` quando
    /// o conta-gotas está ativo e capturando a interação na área da imagem.
    pub(crate) fn preview_eyedropper_interact(&mut self, ui: &mut egui::Ui, img: Rect) -> bool {
        if !self.preview_eyedropper {
            return false;
        }
        let kind = self
            .dlg
            .fx_target
            .zip(self.dlg.fx_selected_slot)
            .and_then(|(t, s)| self.fx_chain_mut(t)?.get(s).map(|f| f.kind))
            .filter(|&k| supports_eyedropper(k));
        let Some(kind) = kind else {
            self.preview_eyedropper = false;
            return false;
        };
        let Some((target, slot, local_t, _)) = self.active_fx(kind) else {
            return false;
        };

        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.preview_eyedropper = false;
            return false;
        }

        let area = img.intersect(ui.clip_rect());
        if !area.is_positive() {
            return true;
        }
        let resp = ui.interact(
            area,
            ui.id().with("preview_eyedropper"),
            Sense::click_and_drag(),
        );
        if resp.secondary_clicked() {
            self.preview_eyedropper = false;
            return true;
        }

        let drag_start_id = ui.id().with("preview_eyedropper_start");
        let pointer = resp.hover_pos().or_else(|| resp.interact_pointer_pos());
        let mut start_pos: Option<Pos2> = ui.data(|d| d.get_temp(drag_start_id));

        if resp.hovered() || resp.dragged() {
            crate::cursors::render_cursor(
                ui.ctx(),
                crate::cursors::NeovegCursor::System(egui::CursorIcon::Crosshair),
                &self.theme,
                self.prefs.custom_cursors,
            );
        }

        if resp.drag_started_by(egui::PointerButton::Primary) {
            start_pos = ui.input(|i| i.pointer.press_origin()).or(pointer);
            if let Some(sp) = start_pos {
                ui.data_mut(|d| d.insert_temp(drag_start_id, sp));
            }
        }

        let norm = |p: Pos2| -> (f32, f32) {
            (
                ((p.x - img.left()) / img.width().max(1.0)).clamp(0.0, 1.0),
                ((p.y - img.top()) / img.height().max(1.0)).clamp(0.0, 1.0),
            )
        };

        let sample_rect = match (start_pos, pointer) {
            (Some(a), Some(b)) if resp.dragged_by(egui::PointerButton::Primary) => Some((a, b)),
            (_, Some(p)) if img.contains(p) => Some((p, p)),
            _ => None,
        };

        let sampled = sample_rect.and_then(|(a, b)| {
            let (u0, v0) = norm(a);
            let (u1, v1) = norm(b);
            self.preview_last_rgba
                .as_ref()
                .and_then(|rgba| sample_rgba_region(rgba, u0, v0, u1, v1))
        });

        let commit = resp.clicked_by(egui::PointerButton::Primary)
            || resp.drag_stopped_by(egui::PointerButton::Primary);
        if (resp.dragged_by(egui::PointerButton::Primary) || commit) && sampled.is_some() {
            if let Some(rgb) = sampled {
                let updates = eyedropper_updates(kind, rgb);
                self.write_fx_params(target, slot, local_t, &updates);
            }
        }
        if commit {
            ui.data_mut(|d| d.remove::<Pos2>(drag_start_id));
            self.preview_eyedropper = false;
        }

        let p = ui.painter_at(ui.clip_rect());
        if let (Some(a), Some(b)) = (start_pos, pointer) {
            if resp.dragged_by(egui::PointerButton::Primary) && a.distance(b) > 3.0 {
                let sel = Rect::from_two_pos(a, b).intersect(img);
                p.rect_stroke(
                    sel,
                    0.0,
                    Stroke::new(2.5_f32, Color32::from_black_alpha(150)),
                    egui::StrokeKind::Middle,
                );
                p.rect_stroke(
                    sel,
                    0.0,
                    Stroke::new(1.2_f32, self.theme.accent),
                    egui::StrokeKind::Middle,
                );
            }
        }
        if let (Some(ptr), Some(rgb)) = (pointer, sampled) {
            let [r8, g8, b8] = [
                (rgb[0] * 255.0).round() as u8,
                (rgb[1] * 255.0).round() as u8,
                (rgb[2] * 255.0).round() as u8,
            ];
            let label = format!("RGB({r8},{g8},{b8}) #{r8:02X}{g8:02X}{b8:02X}");
            draw_pill(
                &p,
                img,
                ptr,
                label,
                Some(Color32::from_rgb(r8, g8, b8)),
                &self.theme,
            );
        }
        true
    }

    /// Desenha e trata as guias personalizadas arrastáveis a partir das réguas.
    /// Retorna `true` enquanto o usuário estiver arrastando uma guia.
    pub(crate) fn preview_guides_interact(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        img: Rect,
        proj_w: u32,
        proj_h: u32,
    ) -> bool {
        let drag_id = ui.id().with("preview_guide_drag");
        let mut drag: Option<GuideDrag> = ui.data(|d| d.get_temp(drag_id));
        let rulers_on = self.prefs.safe_guides.rulers;
        if !rulers_on && self.preview_guides.is_empty() && drag.is_none() {
            return false;
        }

        let resp = ui.interact(
            rect.intersect(ui.clip_rect()),
            ui.id().with("preview_guides_interact"),
            Sense::click_and_drag(),
        );
        let pointer = resp.hover_pos().or_else(|| resp.interact_pointer_pos());

        if resp.drag_started_by(egui::PointerButton::Primary) {
            let from = ui.input(|i| i.pointer.press_origin()).or(pointer);
            if let Some(pos) = from {
                if let Some(hit) = guide_hit(
                    &self.preview_guides.horizontal,
                    &self.preview_guides.vertical,
                    img,
                    pos,
                ) {
                    drag = Some(match hit {
                        GuideHit::Horizontal(index) => GuideDrag {
                            axis: GuideAxis::Horizontal,
                            index,
                        },
                        GuideHit::Vertical(index) => GuideDrag {
                            axis: GuideAxis::Vertical,
                            index,
                        },
                    });
                } else if rulers_on {
                    if let Some(axis) = ruler_drag_axis(rect, pos) {
                        let list = match axis {
                            GuideAxis::Horizontal => &mut self.preview_guides.horizontal,
                            GuideAxis::Vertical => &mut self.preview_guides.vertical,
                        };
                        if list.len() < MAX_CUSTOM_GUIDES {
                            let norm = match axis {
                                GuideAxis::Horizontal => {
                                    ((pos.y - img.top()) / img.height().max(1.0)).clamp(0.01, 0.99)
                                }
                                GuideAxis::Vertical => {
                                    ((pos.x - img.left()) / img.width().max(1.0)).clamp(0.01, 0.99)
                                }
                            };
                            list.push(norm);
                            drag = Some(GuideDrag {
                                axis,
                                index: list.len() - 1,
                            });
                        }
                    }
                }
            }
        }

        if let (Some(dg), true, Some(to)) =
            (drag, resp.dragged_by(egui::PointerButton::Primary), pointer)
        {
            let norm = match dg.axis {
                GuideAxis::Horizontal => (to.y - img.top()) / img.height().max(1.0),
                GuideAxis::Vertical => (to.x - img.left()) / img.width().max(1.0),
            };
            let list = match dg.axis {
                GuideAxis::Horizontal => &mut self.preview_guides.horizontal,
                GuideAxis::Vertical => &mut self.preview_guides.vertical,
            };
            if let Some(slot) = list.get_mut(dg.index) {
                *slot = norm.clamp(-0.1, 1.1);
            }
        }

        if resp.drag_stopped() {
            if let Some(dg) = drag.take() {
                let list = match dg.axis {
                    GuideAxis::Horizontal => &mut self.preview_guides.horizontal,
                    GuideAxis::Vertical => &mut self.preview_guides.vertical,
                };
                if let Some(&val) = list.get(dg.index) {
                    if let Some(clean) = apply_guide_drag(val) {
                        if let Some(slot) = list.get_mut(dg.index) {
                            *slot = clean;
                        }
                    } else if dg.index < list.len() {
                        list.remove(dg.index);
                    }
                }
            }
        }

        match drag {
            Some(dg) => ui.data_mut(|d| d.insert_temp(drag_id, dg)),
            None => ui.data_mut(|d| d.remove::<GuideDrag>(drag_id)),
        }

        let hover = pointer.and_then(|pos| {
            guide_hit(
                &self.preview_guides.horizontal,
                &self.preview_guides.vertical,
                img,
                pos,
            )
        });
        let hover_axis = drag.map(|d| d.axis).or_else(|| match hover {
            Some(GuideHit::Horizontal(_)) => Some(GuideAxis::Horizontal),
            Some(GuideHit::Vertical(_)) => Some(GuideAxis::Vertical),
            None => pointer.and_then(|p| {
                if rulers_on {
                    ruler_drag_axis(rect, p)
                } else {
                    None
                }
            }),
        });
        if let Some(ax) = hover_axis {
            let icon = match ax {
                GuideAxis::Horizontal => egui::CursorIcon::ResizeVertical,
                GuideAxis::Vertical => egui::CursorIcon::ResizeHorizontal,
            };
            crate::cursors::render_cursor(
                ui.ctx(),
                crate::cursors::NeovegCursor::System(icon),
                &self.theme,
                self.prefs.custom_cursors,
            );
        }

        let p = ui.painter_at(ui.clip_rect());
        let sh = Stroke::new(2.5_f32, Color32::from_black_alpha(150));
        for (i, &g) in self.preview_guides.horizontal.iter().enumerate() {
            if !(0.0..=1.0).contains(&g) {
                continue;
            }
            let y = img.top() + g * img.height();
            let active = drag.is_some_and(|d| d.axis == GuideAxis::Horizontal && d.index == i)
                || hover == Some(GuideHit::Horizontal(i));
            let col = if active { self.theme.accent } else { GUIDE_COL };
            let seg = [pos2(img.left(), y), pos2(img.right(), y)];
            p.line_segment(seg, sh);
            p.line_segment(seg, Stroke::new(1.2_f32, col));
        }
        for (i, &g) in self.preview_guides.vertical.iter().enumerate() {
            if !(0.0..=1.0).contains(&g) {
                continue;
            }
            let x = img.left() + g * img.width();
            let active = drag.is_some_and(|d| d.axis == GuideAxis::Vertical && d.index == i)
                || hover == Some(GuideHit::Vertical(i));
            let col = if active { self.theme.accent } else { GUIDE_COL };
            let seg = [pos2(x, img.top()), pos2(x, img.bottom())];
            p.line_segment(seg, sh);
            p.line_segment(seg, Stroke::new(1.2_f32, col));
        }

        if let (Some(dg), Some(ptr)) = (drag, pointer) {
            let label = match dg.axis {
                GuideAxis::Horizontal => {
                    let v = self
                        .preview_guides
                        .horizontal
                        .get(dg.index)
                        .copied()
                        .unwrap_or(0.5);
                    if apply_guide_drag(v).is_some() {
                        format!("Y {} px", (v * proj_h as f32).round() as i32)
                    } else {
                        "✕".to_string()
                    }
                }
                GuideAxis::Vertical => {
                    let v = self
                        .preview_guides
                        .vertical
                        .get(dg.index)
                        .copied()
                        .unwrap_or(0.5);
                    if apply_guide_drag(v).is_some() {
                        format!("X {} px", (v * proj_w as f32).round() as i32)
                    } else {
                        "✕".to_string()
                    }
                }
            };
            draw_pill(&p, img, ptr, label, None, &self.theme);
        }

        drag.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guias_captura_regua_encaixe_e_remocao() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 200.0));
        let img = Rect::from_min_size(pos2(20.0, 20.0), vec2(360.0, 160.0));

        assert_eq!(
            ruler_drag_axis(rect, pos2(100.0, 6.0)),
            Some(GuideAxis::Horizontal)
        );
        assert_eq!(
            ruler_drag_axis(rect, pos2(6.0, 80.0)),
            Some(GuideAxis::Vertical)
        );
        assert_eq!(ruler_drag_axis(rect, pos2(100.0, 80.0)), None);

        assert_eq!(
            guide_hit(&[0.5], &[0.25], img, pos2(200.0, 100.0)),
            Some(GuideHit::Horizontal(0))
        );
        assert_eq!(
            guide_hit(&[0.5], &[0.25], img, pos2(110.0, 60.0)),
            Some(GuideHit::Vertical(0))
        );
        assert_eq!(guide_hit(&[0.5], &[0.25], img, pos2(f32::NAN, 0.0)), None);

        assert_eq!(apply_guide_drag(0.5), Some(0.5));
        assert_eq!(apply_guide_drag(-0.05), None);
        assert_eq!(apply_guide_drag(1.02), None);
        assert_eq!(apply_guide_drag(f32::NAN), None);

        assert_eq!(snap_to_custom_guides(0.305, &[0.30, 0.70]), Some(0.30));
        assert_eq!(snap_to_custom_guides(0.50, &[0.30, 0.70]), None);
    }

    #[test]
    fn conta_gotas_amostra_pixel_media_e_matiz() {
        let mut rgba = image::RgbaImage::new(4, 4);
        for y in 0..4 {
            for x in 0..4 {
                let px = if x < 2 {
                    image::Rgba([0, 255, 0, 255])
                } else {
                    image::Rgba([0, 0, 255, 255])
                };
                rgba.put_pixel(x, y, px);
            }
        }
        let g = sample_rgba_region(&rgba, 0.0, 0.0, 0.25, 0.5).expect("verde");
        assert!(g[1] > 0.99 && g[0] < 0.01 && g[2] < 0.01);

        // Média da imagem inteira (metade verde, metade azul)
        let avg = sample_rgba_region(&rgba, 0.0, 0.0, 1.0, 1.0).expect("media");
        assert!((avg[1] - 0.5).abs() < 0.05 && (avg[2] - 0.5).abs() < 0.05);

        assert!((rgb_to_hue_deg([0.0, 1.0, 0.0]) - 120.0).abs() < 0.5);
        assert!((rgb_to_hue_deg([0.0, 0.0, 1.0]) - 240.0).abs() < 0.5);

        let ck = eyedropper_updates(FxKind::ChromaKeyer, [0.0, 1.0, 0.0]);
        assert_eq!(ck, vec![(0, 0.0), (1, 1.0), (2, 0.0)]);
        let wb = eyedropper_updates(FxKind::WhiteBalance, [0.0, 0.5, 1.0]);
        assert_eq!(wb[0], (0, 0.05));
        let sec = eyedropper_updates(FxKind::ColorCorrectorSecondary, [0.0, 1.0, 0.0]);
        assert_eq!(sec[0].0, 0);
        assert!((sec[0].1 - 120.0).abs() < 0.5);
        let brd = eyedropper_updates(FxKind::Border, [1.0, 0.5, 0.25]);
        assert_eq!(brd, vec![(1, 1.0), (2, 0.5), (3, 0.25)]);

        // Entradas hostis não entram em pânico
        assert!(sample_rgba_region(&rgba, f32::NAN, 0.0, 1.0, 1.0).is_none());
        let empty = image::RgbaImage::new(0, 0);
        assert!(sample_rgba_region(&empty, 0.5, 0.5, 0.5, 0.5).is_none());
    }
}
