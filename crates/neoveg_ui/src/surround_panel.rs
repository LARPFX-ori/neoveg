//! Painel acoplável *Surround Panner* 5.1: escolhe o modo do Master (estéreo ou
//! 5.1) e posiciona trilhas de áudio e barramentos num pad 2D da sala, com os
//! alto-falantes nos ângulos da recomendação ITU-R BS.775. Arte vetorial
//! original desenhada com `egui::Painter`.

use super::App;
use crate::model::{ChannelLayout, Id, SurroundPan, TrackKind};
use eframe::egui;
use egui::{pos2, vec2, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, StrokeKind};
use neoveg_common::{tr, tr_args};

/// Origem do sinal posicionada no pad.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SurroundTarget {
    Track(Id),
    Bus(Id),
}

const PAD_SIDE: f32 = 180.0;

/// Converte um ponto do pad (`center`, raio `radius`) em posição da sala,
/// limitada ao círculo unitário. Raio nulo devolve o centro da sala.
pub(crate) fn pad_to_pan(p: Pos2, center: Pos2, radius: f32, base: SurroundPan) -> SurroundPan {
    if radius.is_nan() || radius <= 0.0 {
        return base;
    }
    let mut x = (p.x - center.x) / radius;
    let mut y = (p.y - center.y) / radius;
    if !x.is_finite() || !y.is_finite() {
        return base;
    }
    let r = (x * x + y * y).sqrt();
    if r > 1.0 {
        x /= r;
        y /= r;
    }
    SurroundPan { x, y, ..base }.sanitized()
}

/// Restrição de movimento no pad 5.1 Surround (VEGAS Pro: Livre / Horizontal / Vertical).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum SurroundMoveMode {
    #[default]
    Free,
    HorizontalOnly,
    VerticalOnly,
}

/// Converte ponto do pad respeitando a restrição de eixo selecionada.
pub(crate) fn pad_to_pan_constrained(
    p: Pos2,
    center: Pos2,
    radius: f32,
    base: SurroundPan,
    mode: SurroundMoveMode,
) -> SurroundPan {
    let raw = pad_to_pan(p, center, radius, base);
    match mode {
        SurroundMoveMode::Free => raw,
        SurroundMoveMode::HorizontalOnly => SurroundPan { y: base.y, ..raw }.sanitized(),
        SurroundMoveMode::VerticalOnly => SurroundPan { x: base.x, ..raw }.sanitized(),
    }
}

/// Formata o ganho linear de um alto-falante em dB para exibição no pad (VEGAS Pro 21, p. 62).
pub(crate) fn format_speaker_db(gain: f32) -> String {
    if !gain.is_finite() || gain <= 1e-4 {
        "-inf".to_string()
    } else {
        let db = (20.0 * gain.log10()).clamp(-60.0, 12.0);
        format!("{db:.1}")
    }
}

impl App {
    pub(crate) fn surround_panner_tab(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang();
        let layout = self.project.settings.channel_layout;
        ui.horizontal_wrapped(|ui| {
            ui.label(tr(lang, "Modo do Master:"));
            let mut sel = layout;
            egui::ComboBox::from_id_salt("surround_layout")
                .selected_text(sel.name_in(lang))
                .show_ui(ui, |ui| {
                    for l in ChannelLayout::ALL {
                        ui.selectable_value(&mut sel, l, l.name_in(lang));
                    }
                });
            if sel != layout {
                self.checkpoint();
                self.project.settings.channel_layout = sel;
                self.changed();
            }
        });
        if self.project.settings.channel_layout != ChannelLayout::Surround51 {
            ui.label(
                egui::RichText::new(tr(
                    lang,
                    "O projeto está em estéreo. Escolha 5.1 Surround no modo do Master \
                     para posicionar trilhas e barramentos na sala.",
                ))
                .small()
                .color(self.theme.text_muted),
            );
            return;
        }

        let mut choices: Vec<(SurroundTarget, String)> = self
            .project
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Audio)
            .map(|t| (SurroundTarget::Track(t.id), t.name.clone()))
            .collect();
        choices.extend(
            self.project
                .audio_buses
                .iter()
                .filter(|b| b.output_bus.is_none())
                .map(|b| {
                    (
                        SurroundTarget::Bus(b.id),
                        tr_args(lang, "Barramento: {name}", &[("name", &b.name)]),
                    )
                }),
        );
        let Some(&(first, _)) = choices.first() else {
            ui.label(tr(lang, "Não há trilhas de áudio para posicionar."));
            return;
        };
        let key = egui::Id::new("surround_panner_target");
        let stored: Option<SurroundTarget> = ui.data(|d| d.get_temp(key));
        let mut target = stored
            .filter(|t| choices.iter().any(|(c, _)| c == t))
            .unwrap_or(first);
        let sel_name = choices
            .iter()
            .find(|(c, _)| *c == target)
            .map(|(_, n)| n.clone())
            .unwrap_or_default();
        let Some(before) = self.surround_of(target) else {
            return;
        };
        let mut pan = before;
        let mut want_checkpoint = false;

        // Barra superior estilo VEGAS Pro 21 (p. 62): origem, modo LFE e botão Centro
        ui.horizontal_wrapped(|ui| {
            ui.label(tr(lang, "Origem:"));
            egui::ComboBox::from_id_salt("surround_target")
                .selected_text(sel_name)
                .show_ui(ui, |ui| {
                    for (c, name) in &choices {
                        ui.selectable_value(&mut target, *c, name);
                    }
                });
            let lfe_on = pan.lfe > 0.01;
            if ui
                .selectable_label(lfe_on, "LFE")
                .on_hover_text(tr(lang, "Alternar envio para canal de subgraves (LFE)"))
                .clicked()
            {
                want_checkpoint = true;
                pan.lfe = if lfe_on { 0.0 } else { 0.5 };
            }
            if ui
                .selectable_label(pan.use_center, "C")
                .on_hover_text(tr(
                    lang,
                    "Sem o central, a frente vira uma imagem fantasma entre L e R",
                ))
                .clicked()
            {
                want_checkpoint = true;
                pan.use_center = !pan.use_center;
            }
            ui.separator();
            let mode_key = egui::Id::new("surround_move_mode");
            let mut move_mode = ui
                .data(|d| d.get_temp::<SurroundMoveMode>(mode_key))
                .unwrap_or_default();
            for (m, lbl, tip) in [
                (
                    SurroundMoveMode::Free,
                    tr(lang, "Livre"),
                    tr(lang, "Mover livremente em X e Y"),
                ),
                (
                    SurroundMoveMode::HorizontalOnly,
                    "↔",
                    tr(lang, "Mover somente na horizontal (X)"),
                ),
                (
                    SurroundMoveMode::VerticalOnly,
                    "↕",
                    tr(lang, "Mover somente na vertical (Y)"),
                ),
            ] {
                if ui
                    .selectable_label(move_mode == m, lbl)
                    .on_hover_text(tip)
                    .clicked()
                {
                    move_mode = m;
                    ui.data_mut(|d| d.insert_temp(mode_key, move_mode));
                }
            }
        });
        ui.data_mut(|d| d.insert_temp(key, target));
        let move_mode = ui
            .data(|d| d.get_temp::<SurroundMoveMode>(egui::Id::new("surround_move_mode")))
            .unwrap_or_default();

        ui.horizontal_top(|ui| {
            let (resp, painter) =
                ui.allocate_painter(vec2(PAD_SIDE, PAD_SIDE), Sense::click_and_drag());
            let rect = resp.rect;
            let center = rect.center();
            let radius = PAD_SIDE * 0.5 - 16.0;
            self.paint_surround_pad(&painter, rect, center, radius, pan, lang);
            if resp.drag_started() || resp.clicked() {
                want_checkpoint = true;
            }
            if resp.dragged() || resp.clicked() {
                if let Some(p) = resp.interact_pointer_pos() {
                    pan = pad_to_pan_constrained(p, center, radius, pan, move_mode);
                }
            }
            if resp.double_clicked() {
                want_checkpoint = true;
                pan.x = 0.0;
                pan.y = 0.0;
            }
            resp.on_hover_text(tr(
                lang,
                "Arraste para posicionar a origem na sala (frente no topo; duplo clique centraliza)",
            ));

            ui.vertical(|ui| {
                if ui
                    .checkbox(&mut pan.use_center, tr(lang, "Usar canal central"))
                    .on_hover_text(tr(
                        lang,
                        "Sem o central, a frente vira uma imagem fantasma entre L e R",
                    ))
                    .changed()
                {
                    want_checkpoint = true;
                }
                ui.label(tr(lang, "LFE:"));
                let lfe = ui.add(egui::Slider::new(&mut pan.lfe, 0.0..=1.0).fixed_decimals(2));
                if lfe.drag_started() || (lfe.changed() && !lfe.dragged()) {
                    want_checkpoint = true;
                }
                let gains = neoveg_engine::engine::surround::gains(pan);
                ui.label(
                    egui::RichText::new(format!(
                        "L {}  C {}  R {}",
                        format_speaker_db(gains[neoveg_engine::engine::surround::FL]),
                        format_speaker_db(gains[neoveg_engine::engine::surround::C]),
                        format_speaker_db(gains[neoveg_engine::engine::surround::FR]),
                    ))
                    .small()
                    .monospace()
                    .color(self.theme.text_muted),
                );
                ui.label(
                    egui::RichText::new(format!(
                        "Ls {}  Rs {}  X{:+.2} Y{:+.2}",
                        format_speaker_db(gains[neoveg_engine::engine::surround::SL]),
                        format_speaker_db(gains[neoveg_engine::engine::surround::SR]),
                        pan.x,
                        pan.y
                    ))
                    .small()
                    .monospace()
                    .color(self.theme.text_muted),
                );
                if ui.button(tr(lang, "Frente central")).clicked() {
                    want_checkpoint = true;
                    pan = SurroundPan {
                        use_center: pan.use_center,
                        lfe: pan.lfe,
                        ..SurroundPan::default()
                    };
                }
            });
        });
        if pan != before {
            if want_checkpoint {
                self.checkpoint();
            }
            self.set_surround(target, pan);
            self.changed();
        }
    }

    fn paint_surround_pad(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        center: Pos2,
        radius: f32,
        pan: SurroundPan,
        lang: neoveg_common::Language,
    ) {
        let th = &self.theme;
        let gains = neoveg_engine::engine::surround::gains(pan);
        painter.rect_filled(rect, 2.0, th.extreme_bg);
        painter.rect_stroke(
            rect,
            2.0,
            Stroke::new(1.0_f32, th.border),
            StrokeKind::Inside,
        );

        // Grade 4×4 discreta da sala (VEGAS Pro 21, p. 62)
        let grid_st = Stroke::new(1.0_f32, th.border.gamma_multiply(0.35));
        for step in 1..4 {
            let f = step as f32 * 0.25;
            let gx = rect.left() + rect.width() * f;
            let gy = rect.top() + rect.height() * f;
            painter.line_segment(
                [pos2(gx, rect.top() + 2.0), pos2(gx, rect.bottom() - 2.0)],
                grid_st,
            );
            painter.line_segment(
                [pos2(rect.left() + 2.0, gy), pos2(rect.right() - 2.0, gy)],
                grid_st,
            );
        }

        // Arcos e leituras em dB dos 5 alto-falantes nos cantos/frente (p. 62)
        let spk_nodes: [(&str, Pos2, usize, bool); 5] = [
            (
                "L",
                pos2(rect.left() + 22.0, rect.top() + 18.0),
                neoveg_engine::engine::surround::FL,
                true,
            ),
            (
                "C",
                pos2(rect.center().x, rect.top() + 18.0),
                neoveg_engine::engine::surround::C,
                pan.use_center,
            ),
            (
                "R",
                pos2(rect.right() - 22.0, rect.top() + 18.0),
                neoveg_engine::engine::surround::FR,
                true,
            ),
            (
                "Ls",
                pos2(rect.left() + 22.0, rect.bottom() - 22.0),
                neoveg_engine::engine::surround::SL,
                true,
            ),
            (
                "Rs",
                pos2(rect.right() - 22.0, rect.bottom() - 22.0),
                neoveg_engine::engine::surround::SR,
                true,
            ),
        ];
        for (lbl, pos, ch_idx, active) in spk_nodes {
            let g = if active { gains[ch_idx] } else { 0.0 };
            let fill = if !active {
                th.panel_fill.gamma_multiply(0.4)
            } else if th.high_contrast {
                th.selection_bg
            } else {
                let alpha = (48.0 + g.clamp(0.0, 1.0) * 140.0) as u8;
                Color32::from_rgba_unmultiplied(th.accent.r(), th.accent.g(), th.accent.b(), alpha)
            };
            let badge_r = Rect::from_center_size(pos, vec2(38.0, 22.0));
            painter.rect_filled(badge_r, 4.0, fill);
            painter.rect_stroke(
                badge_r,
                4.0,
                Stroke::new(
                    1.0_f32,
                    if active {
                        th.border
                    } else {
                        th.border.gamma_multiply(0.4)
                    },
                ),
                StrokeKind::Inside,
            );
            let txt_col = if active {
                th.text_primary
            } else {
                th.text_muted
            };
            painter.text(
                pos2(pos.x, pos.y - 4.5),
                Align2::CENTER_CENTER,
                lbl,
                FontId::proportional(8.5),
                txt_col,
            );
            painter.text(
                pos2(pos.x, pos.y + 5.0),
                Align2::CENTER_CENTER,
                format_speaker_db(g),
                FontId::monospace(8.5),
                txt_col,
            );
        }

        // Legenda do modo de pan na base do pad (p. 62)
        painter.text(
            pos2(rect.center().x, rect.bottom() - 6.0),
            Align2::CENTER_CENTER,
            tr(lang, "0 dB centro"),
            FontId::proportional(8.5),
            th.text_muted,
        );

        // Marcador losango (puck) estilo VEGAS Pro 21 (p. 62)
        let p = pan.sanitized();
        let dot = pos2(center.x + radius * p.x, center.y + radius * p.y);
        painter.line_segment(
            [center, dot],
            Stroke::new(1.0_f32, th.accent.gamma_multiply(0.45)),
        );
        let d = 7.0_f32;
        let diamond = vec![
            pos2(dot.x, dot.y - d),
            pos2(dot.x + d, dot.y),
            pos2(dot.x, dot.y + d),
            pos2(dot.x - d, dot.y),
        ];
        painter.add(egui::Shape::convex_polygon(
            diamond,
            th.accent,
            Stroke::new(1.5_f32, th.text_primary),
        ));
    }

    pub(crate) fn surround_of(&self, t: SurroundTarget) -> Option<SurroundPan> {
        match t {
            SurroundTarget::Track(id) => self
                .project
                .tracks
                .iter()
                .find(|x| x.id == id)
                .map(|x| x.surround),
            SurroundTarget::Bus(id) => self
                .project
                .audio_buses
                .iter()
                .find(|b| b.id == id)
                .map(|b| b.surround),
        }
    }

    fn set_surround(&mut self, t: SurroundTarget, pan: SurroundPan) {
        let pan = pan.sanitized();
        match t {
            SurroundTarget::Track(id) => {
                if let Some(x) = self.project.tracks.iter_mut().find(|x| x.id == id) {
                    x.surround = pan;
                }
            }
            SurroundTarget::Bus(id) => {
                if let Some(b) = self.project.audio_buses.iter_mut().find(|b| b.id == id) {
                    b.surround = pan;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pad_maps_top_to_front_and_clamps_outside() {
        let c = pos2(100.0, 100.0);
        let p = pad_to_pan(pos2(100.0, 20.0), c, 80.0, SurroundPan::default());
        assert!((p.y + 1.0).abs() < 1e-5 && p.x.abs() < 1e-5);
        let far = pad_to_pan(pos2(500.0, 100.0), c, 80.0, SurroundPan::default());
        assert!((far.x - 1.0).abs() < 1e-5 && far.y.abs() < 1e-5);
    }

    #[test]
    fn pad_hostile_input_keeps_base() {
        let base = SurroundPan::default();
        let c = pos2(0.0, 0.0);
        assert_eq!(pad_to_pan(pos2(5.0, 5.0), c, 0.0, base), base);
        assert_eq!(pad_to_pan(pos2(f32::NAN, 5.0), c, 10.0, base), base);
        assert_eq!(pad_to_pan(pos2(5.0, 5.0), c, f32::NAN, base), base);
    }

    #[test]
    fn format_speaker_db_formata_e_trata_valores_hostis() {
        assert_eq!(format_speaker_db(1.0), "0.0");
        assert_eq!(format_speaker_db(0.5), "-6.0");
        assert_eq!(format_speaker_db(0.0), "-inf");
        assert_eq!(format_speaker_db(-1.0), "-inf");
        assert_eq!(format_speaker_db(f32::NAN), "-inf");
    }

    #[test]
    fn restricao_de_eixo_no_surround_panner_preserva_eixo_travado() {
        let base = SurroundPan {
            x: 0.2,
            y: -0.4,
            ..SurroundPan::default()
        };
        let c = pos2(100.0, 100.0);
        let h = pad_to_pan_constrained(
            pos2(160.0, 160.0),
            c,
            80.0,
            base,
            SurroundMoveMode::HorizontalOnly,
        );
        assert!((h.y - base.y).abs() < 1e-5);
        assert!(h.x > base.x);
        let v = pad_to_pan_constrained(
            pos2(160.0, 160.0),
            c,
            80.0,
            base,
            SurroundMoveMode::VerticalOnly,
        );
        assert!((v.x - base.x).abs() < 1e-5);
        assert!(v.y > base.y);
    }
}
