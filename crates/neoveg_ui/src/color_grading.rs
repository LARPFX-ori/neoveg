//! Painel acoplável de Color Grading estilo VEGAS Pro, com controles vetoriais
//! originais (Lift / Gamma / Gain / Balanço Temp × Tinta / Saturação) ligados em
//! tempo real a `FxKind::ColorCorrector` no evento, trilha ou saída Master.

use super::{App, DockTab, FxTarget};
use crate::icons::{self, Icon};
use crate::model::{ColorGradeCurves, FxInstance, FxKind, Ticks, TrackKind};
use crate::theme::ThemeColors;
use eframe::egui;
use egui::{pos2, vec2, Color32, Pos2, Rect, Sense, Stroke, StrokeKind};
use neoveg_common::{tr, tr_args, Language};

/// Seções de trabalho do painel Color Grading (paridade com a barra lateral do VEGAS Pro 21/2026).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ColorGradingSection {
    #[default]
    All,
    Wheels,
    RlWheels,
    Utilities,
    Luts,
    Curves,
    Hsl,
}

impl ColorGradingSection {
    pub(crate) const ALL: [Self; 7] = [
        Self::All,
        // ordem da lateral do VEGAS Pro: LUTs, Rodas, Rodas RL, Utilitários, Curvas
        Self::Luts,
        Self::Wheels,
        Self::RlWheels,
        Self::Utilities,
        Self::Curves,
        Self::Hsl,
    ];

    pub(crate) fn label_in(self, lang: Language) -> &'static str {
        let key = match self {
            Self::All => "Tudo",
            Self::Wheels => "Rodas de Cor",
            Self::RlWheels => "Rodas RL",
            Self::Utilities => "Utilitários",
            Self::Luts => "LUTs",
            Self::Curves => "Curvas",
            Self::Hsl => "HSL",
        };
        tr(lang, key)
    }

    pub(crate) fn show_wheels(self) -> bool {
        matches!(self, Self::All | Self::Wheels)
    }

    pub(crate) fn show_rl_wheels(self) -> bool {
        matches!(self, Self::All | Self::RlWheels)
    }

    pub(crate) fn show_utilities(self) -> bool {
        matches!(self, Self::All | Self::Utilities)
    }

    pub(crate) fn show_luts(self) -> bool {
        matches!(self, Self::All | Self::Luts)
    }

    pub(crate) fn show_curves(self) -> bool {
        matches!(self, Self::All | Self::Curves)
    }

    pub(crate) fn show_hsl(self) -> bool {
        matches!(self, Self::All | Self::Hsl)
    }
}

#[derive(Clone, Copy)]
struct GradingPreset {
    label: &'static str,
    /// [lift, gamma, gain, temperatura, tonalidade, saturacao]
    values: [f32; 6],
}

const GRADING_PRESETS: &[GradingPreset] = &[
    GradingPreset {
        label: "Neutro",
        values: [0.0, 1.0, 1.0, 0.0, 0.0, 1.0],
    },
    GradingPreset {
        label: "Cinema Quente",
        values: [-0.04, 1.06, 1.08, 0.28, -0.04, 1.12],
    },
    GradingPreset {
        label: "Frio Noturno",
        values: [-0.06, 0.94, 0.96, -0.35, 0.06, 0.88],
    },
    GradingPreset {
        label: "Contraste Punch",
        values: [-0.10, 1.12, 1.18, 0.05, 0.0, 1.22],
    },
    GradingPreset {
        label: "Vintage Suave",
        values: [0.06, 0.90, 0.94, 0.22, 0.08, 0.78],
    },
];

struct ResolvedTarget {
    target: FxTarget,
    label: String,
    local_t: Ticks,
}

/// Seletor explícito de nível do alvo no painel Color Grading (VEGAS Pro 22–2026).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ColorGradingScope {
    #[default]
    Auto,
    Event,
    Track,
    Master,
}

impl ColorGradingScope {
    const ALL: [Self; 4] = [Self::Auto, Self::Event, Self::Track, Self::Master];

    fn label_in(self, lang: Language) -> &'static str {
        let key = match self {
            Self::Auto => "Automático",
            Self::Event => "Evento",
            Self::Track => "Trilha",
            Self::Master => "Saída Master",
        };
        tr(lang, key)
    }
}

/// Exporta uma LUT 3D padrão `.cube` de 65×65×65 pontos a partir da instância de `ColorCorrector`.
pub(crate) fn build_cube_lut_65(
    fx: &FxInstance,
    local_t: Ticks,
    fps: crate::model::FrameRate,
) -> String {
    const N: usize = 65;
    let total = N * N * N;
    let mut frame = neoveg_engine::engine::Frame::filled(N, N * N, [0.0, 0.0, 0.0, 1.0]);
    let mut idx = 0usize;
    let denom = (N - 1) as f32;
    for b in 0..N {
        let bv = b as f32 / denom;
        for g in 0..N {
            let gv = g as f32 / denom;
            for r in 0..N {
                let rv = r as f32 / denom;
                if let Some(px) = frame.px.get_mut(idx) {
                    *px = [rv, gv, bv, 1.0];
                }
                idx += 1;
            }
        }
    }
    let mut active_fx = fx.clone();
    active_fx.enabled = true;
    neoveg_engine::engine::vfx::apply(&active_fx, &mut frame, local_t, fps);
    let mut out = String::with_capacity(total * 28 + 128);
    out.push_str("# Exportado pelo Neoveg (LUT 3D 65 pontos)\n");
    out.push_str("TITLE \"Neoveg Color Grading\"\n");
    out.push_str("LUT_3D_SIZE 65\n");
    out.push_str("DOMAIN_MIN 0.0 0.0 0.0\n");
    out.push_str("DOMAIN_MAX 1.0 1.0 1.0\n");
    let safe_ch = |v: f32| {
        if v.is_finite() {
            v.clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    for px in frame.px.iter().take(total) {
        let rf = safe_ch(px[0]);
        let gf = safe_ch(px[1]);
        let bf = safe_ch(px[2]);
        use std::fmt::Write;
        let _ = writeln!(out, "{rf:.6} {gf:.6} {bf:.6}");
    }
    out
}

impl App {
    fn resolve_color_grading_target(&self, scope: ColorGradingScope) -> ResolvedTarget {
        let lang = self.lang();
        if matches!(scope, ColorGradingScope::Auto | ColorGradingScope::Event) {
            if let Some(ev_id) = self.sel_events.iter().copied().next() {
                if let Some((ti, _)) = self.project.find_event(ev_id) {
                    if self
                        .project
                        .tracks
                        .get(ti)
                        .is_some_and(|t| t.kind == TrackKind::Video)
                    {
                        if let Some(ev) = self.project.event(ev_id) {
                            let local_t =
                                (self.cursor - ev.start).clamp_safe(Ticks::ZERO, ev.length);
                            return ResolvedTarget {
                                target: FxTarget::Event(ev_id),
                                label: tr_args(lang, "Evento: {name}", &[("name", &ev.name)]),
                                local_t,
                            };
                        }
                    }
                }
            }
        }
        if matches!(scope, ColorGradingScope::Auto | ColorGradingScope::Track) {
            if let Some(ti) = self.sel_track {
                if let Some(t) = self.project.tracks.get(ti) {
                    if t.kind == TrackKind::Video {
                        return ResolvedTarget {
                            target: FxTarget::Track(t.id),
                            label: tr_args(lang, "Trilha: {name}", &[("name", &t.name)]),
                            local_t: self.cursor,
                        };
                    }
                }
            }
        }
        ResolvedTarget {
            target: FxTarget::MasterVideo,
            label: tr(lang, "Saída Master de Vídeo").to_string(),
            local_t: self.cursor,
        }
    }

    /// Conteúdo da aba `Color Grading` no painel acoplável / janela flutuante.
    pub(crate) fn color_grading_tab(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang();
        let scope_id = egui::Id::new("cg_target_scope");
        let mut scope = ui.ctx().data_mut(|d| {
            d.get_temp::<ColorGradingScope>(scope_id)
                .unwrap_or_default()
        });
        let resolved = self.resolve_color_grading_target(scope);
        let target = resolved.target;
        let local_t = resolved.local_t;
        let tol = self.project.settings.frame_dur().div_i64(2);

        let existing_idx = self.fx_chain_mut(target).and_then(|chain| {
            chain
                .iter()
                .position(|fx| fx.kind == FxKind::ColorCorrector)
        });

        // Como no VEGAS Pro, o painel abre completo mesmo sem o efeito na
        // cadeia: começa neutro e o Corretor de Cor entra na primeira edição.
        let fx_idx = existing_idx;
        let fx = match fx_idx {
            Some(i) => {
                let Some(chain) = self.fx_chain_mut(target) else {
                    return;
                };
                let Some(fx) = chain.get(i).cloned() else {
                    return;
                };
                fx
            }
            None => FxInstance::new(FxKind::ColorCorrector),
        };

        let mut fx_work = fx;
        let specs = FxKind::ColorCorrector.params();
        let mut vals = fx_work.values(local_t);
        if vals.len() < 6 {
            return;
        }

        let mut modified = false;
        let mut reset_all = false;
        let mut remove_fx = false;
        let mut checkpoint_op = false;

        // Barra superior única e enxuta estilo VEGAS Pro 2026: alvo + escopo +
        // Bypass + conta-gotas + predefinições rápidas à esquerda, ferramentas
        // (Escopos, Cadeia FX, Zerar, Remover, Mais) à direita.
        let mut export_lut_now = false;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            icons::icon_label(
                ui,
                Icon::ColorWheels,
                15.0,
                tr(lang, "Color Grading"),
                &self.theme,
            );
            ui.separator();
            egui::ComboBox::from_id_salt("cg_scope_combo")
                .width(92.0)
                .selected_text(scope.label_in(lang))
                .show_ui(ui, |ui| {
                    for s in ColorGradingScope::ALL {
                        ui.selectable_value(&mut scope, s, s.label_in(lang));
                    }
                })
                .response
                .on_hover_text(tr(lang, "Nível do alvo do Color Grading"));
            ui.ctx().data_mut(|d| d.insert_temp(scope_id, scope));
            ui.label(egui::RichText::new(&resolved.label).strong());
            let bypassed = !fx_work.enabled;
            if icons::small_icon_button(
                ui,
                Icon::SplitPreview,
                Some(tr(lang, "Ignorar")),
                bypassed,
                &self.theme,
            )
            .on_hover_text(tr(
                lang,
                "Ignorar Color Grading (Bypass) para comparar antes e depois",
            ))
            .clicked()
            {
                fx_work.enabled = !fx_work.enabled;
                checkpoint_op = true;
                modified = true;
            }
            if icons::small_icon_button(
                ui,
                Icon::Eyedropper,
                Some(tr(lang, "WB")),
                false,
                &self.theme,
            )
            .on_hover_text(tr(
                lang,
                "Conta-gotas: equilibrar Balanço de Branco / Neutro automaticamente",
            ))
            .clicked()
            {
                if let Some(slot) = vals.get_mut(3) {
                    *slot = 0.0;
                }
                if let Some(slot) = vals.get_mut(4) {
                    *slot = 0.0;
                }
                let cg = fx_work.color_grade.get_or_insert_with(Default::default);
                cg.temperature = 0.0;
                cg.tint = 0.0;
                checkpoint_op = true;
                modified = true;
            }
            ui.separator();
            for preset in GRADING_PRESETS {
                if ui.small_button(tr(lang, preset.label)).clicked() {
                    for (i, &pv) in preset.values.iter().enumerate() {
                        if let Some(slot) = vals.get_mut(i) {
                            *slot = pv;
                        }
                    }
                    checkpoint_op = true;
                    modified = true;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.menu_button("…", |ui| {
                    if ui
                        .button(tr(lang, "Exportar LUT (.cube 65 pontos)..."))
                        .clicked()
                    {
                        export_lut_now = true;
                        ui.close_menu();
                    }
                    if ui
                        .selectable_label(bypassed, tr(lang, "Ignorar Color Grading (Bypass)"))
                        .clicked()
                    {
                        fx_work.enabled = !fx_work.enabled;
                        checkpoint_op = true;
                        modified = true;
                        ui.close_menu();
                    }
                    if ui.button(tr(lang, "Restaurar tudo (Zerar)")).clicked() {
                        reset_all = true;
                        ui.close_menu();
                    }
                })
                .response
                .on_hover_text(tr(lang, "Mais opções do Color Grading"));
                if fx_idx.is_some()
                    && icons::small_icon_button(
                        ui,
                        Icon::CloseX,
                        Some(tr(lang, "Remover")),
                        false,
                        &self.theme,
                    )
                    .on_hover_text(tr(lang, "Remover Color Corrector da cadeia"))
                    .clicked()
                {
                    remove_fx = true;
                }
                if icons::small_icon_button(
                    ui,
                    Icon::ResetSpin,
                    Some(tr(lang, "Zerar")),
                    false,
                    &self.theme,
                )
                .on_hover_text(tr(lang, "Restaurar valores neutros de cor"))
                .clicked()
                {
                    reset_all = true;
                }
                if icons::small_icon_button(ui, Icon::ExportLut, None, false, &self.theme)
                    .on_hover_text(tr(lang, "Exportar LUT 3D (.cube 65 pontos)"))
                    .clicked()
                {
                    export_lut_now = true;
                }
                if icons::small_icon_button(
                    ui,
                    Icon::ScopesWave,
                    Some(tr(lang, "Escopos")),
                    self.is_panel_open(DockTab::Scopes),
                    &self.theme,
                )
                .on_hover_text(tr(lang, "Abrir painel de Escopos"))
                .clicked()
                {
                    self.exec_cmd(Some(ui.ctx()), "view.tab.scopes");
                }
                if icons::small_icon_button(
                    ui,
                    Icon::FxSparkle,
                    Some(tr(lang, "Cadeia FX...")),
                    self.dlg.fx_target == Some(target),
                    &self.theme,
                )
                .on_hover_text(tr(lang, "Abrir cadeia completa de efeitos do alvo"))
                .clicked()
                {
                    self.dlg.fx_target = Some(target);
                }
            });
        });
        if export_lut_now {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("LUT Cube", &["cube"])
                .set_file_name("neoveg_grade_65.cube")
                .save_file()
            {
                let cube = build_cube_lut_65(&fx_work, local_t, self.project.settings.fps);
                match std::fs::write(&path, cube) {
                    Ok(()) => self.set_status(format!(
                        "{}: {}",
                        tr(lang, "LUT .cube (65 pontos) exportada"),
                        path.display()
                    )),
                    Err(e) => self.set_status(format!("Erro ao exportar LUT: {e}")),
                }
            }
        }
        ui.separator();

        if remove_fx {
            self.checkpoint();
            if let (Some(c), Some(i)) = (self.fx_chain_mut(target), fx_idx) {
                if i < c.len() {
                    c.remove(i);
                }
            }
            self.changed();
            self.set_status(tr(lang, "Color Corrector removido."));
            return;
        }

        if reset_all {
            if let Some(first) = GRADING_PRESETS.first() {
                for (i, &pv) in first.values.iter().enumerate() {
                    if let Some(slot) = vals.get_mut(i) {
                        *slot = pv;
                    }
                }
                fx_work.color_grade = None;
                checkpoint_op = true;
                modified = true;
            }
        }

        let sec_id = egui::Id::new("cg_active_section");
        let mut section = ui.ctx().data_mut(|d| {
            d.get_temp::<ColorGradingSection>(sec_id)
                .unwrap_or_default()
        });

        let wheels_active = specs.iter().enumerate().any(|(i, spec)| {
            vals.get(i)
                .is_some_and(|v| v.is_finite() && (*v - spec.default).abs() > 1e-4)
        });
        let rl_active = fx_work
            .color_grade
            .as_ref()
            .is_some_and(|c| c.has_rl_edits());
        let util_active = fx_work
            .color_grade
            .as_ref()
            .is_some_and(|c| c.has_utility_edits());
        let lut_active = fx_work
            .color_grade
            .as_ref()
            .is_some_and(|c| c.lut_path.is_some());
        let curves_active = fx_work.color_grade.as_ref().is_some_and(|c| {
            !c.master.is_empty() || !c.red.is_empty() || !c.green.is_empty() || !c.blue.is_empty()
        });
        let hsl_active = fx_work.color_grade.as_ref().is_some_and(|c| {
            c.hsl_bands
                .iter()
                .any(|b| b[0].abs() > 1e-4 || b[1].abs() > 1e-4 || b[2].abs() > 1e-4)
        });

        ui.add_space(2.0);
        let theme = self.theme.clone();
        let avail_total_w = ui.available_width();
        let show_right_curves = section == ColorGradingSection::All && avail_total_w >= 680.0;

        let render_main_column = |ui: &mut egui::Ui,
                                  active_sec: ColorGradingSection,
                                  fx_work: &mut FxInstance,
                                  vals: &mut [f32],
                                  modified: &mut bool,
                                  checkpoint_op: &mut bool| {
            egui::ScrollArea::vertical()
                .id_salt("cg_content_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let avail_w = ui.available_width();
                    if active_sec.show_wheels() {
                        // Grade 2×2 estilo VEGAS Pro 2026 para Lift, Gamma, Gain e Offset
                        let wheel_d = if avail_w >= 460.0 {
                            104.0_f32
                        } else if avail_w >= 340.0 {
                            88.0_f32
                        } else {
                            74.0_f32
                        };
                        let cols = if avail_w >= 260.0 { 2 } else { 1 };
                        egui::Grid::new("cg_wheels_grid")
                            .num_columns(cols)
                            .spacing([8.0, 8.0])
                            .show(ui, |ui| {
                                if let Some(spec) = specs.first() {
                                    *modified |= draw_tone_wheel(
                                        ui,
                                        lang,
                                        "tone_lift",
                                        tr(lang, "Lift (Sombras)"),
                                        &mut vals[0],
                                        spec.min,
                                        spec.max,
                                        spec.default,
                                        Color32::from_rgb(90, 145, 225),
                                        wheel_d,
                                        &theme,
                                    );
                                }
                                if cols == 1 {
                                    ui.end_row();
                                }
                                if let Some(spec) = specs.get(1) {
                                    *modified |= draw_tone_wheel(
                                        ui,
                                        lang,
                                        "tone_gamma",
                                        tr(lang, "Gamma (Médios)"),
                                        &mut vals[1],
                                        spec.min,
                                        spec.max,
                                        spec.default,
                                        Color32::from_rgb(95, 200, 145),
                                        wheel_d,
                                        &theme,
                                    );
                                }
                                ui.end_row();
                                if let Some(spec) = specs.get(2) {
                                    *modified |= draw_tone_wheel(
                                        ui,
                                        lang,
                                        "tone_gain",
                                        tr(lang, "Gain (Realces)"),
                                        &mut vals[2],
                                        spec.min,
                                        spec.max,
                                        spec.default,
                                        Color32::from_rgb(235, 175, 80),
                                        wheel_d,
                                        &theme,
                                    );
                                }
                                if cols == 1 {
                                    ui.end_row();
                                }
                                let mut offset_lum = fx_work
                                    .color_grade
                                    .as_ref()
                                    .map(|c| c.rl_offset[3])
                                    .unwrap_or(0.0);
                                if draw_tone_wheel(
                                    ui,
                                    lang,
                                    "tone_offset",
                                    tr(lang, "Offset"),
                                    &mut offset_lum,
                                    -1.0,
                                    1.0,
                                    0.0,
                                    Color32::from_rgb(185, 130, 235),
                                    wheel_d,
                                    &theme,
                                ) {
                                    let cg =
                                        fx_work.color_grade.get_or_insert_with(Default::default);
                                    cg.rl_offset[3] = offset_lum;
                                    cg.sanitize();
                                    if cg.is_identity() {
                                        fx_work.color_grade = None;
                                    }
                                    *modified = true;
                                }
                                ui.end_row();
                            });

                        ui.add_space(6.0);
                        ui.horizontal_top(|ui| {
                            let mut temp = vals[3];
                            let mut tint = vals[4];
                            if draw_balance_pad(ui, lang, &mut temp, &mut tint, 84.0, &theme) {
                                vals[3] = temp;
                                vals[4] = tint;
                                *modified = true;
                            }
                            ui.vertical(|ui| {
                                egui::Grid::new("cg_sliders")
                                    .num_columns(3)
                                    .spacing([6.0, 3.0])
                                    .show(ui, |ui| {
                                        for (i, spec) in specs.iter().enumerate() {
                                            let Some(val) = vals.get_mut(i) else {
                                                continue;
                                            };
                                            ui.label(
                                                egui::RichText::new(spec.name_in(lang)).small(),
                                            );
                                            let mut cur = *val;
                                            let r = ui.add(
                                                egui::Slider::new(&mut cur, spec.min..=spec.max)
                                                    .fixed_decimals(2),
                                            );
                                            if r.changed() && cur.is_finite() {
                                                *val = cur.clamp(spec.min, spec.max);
                                                *modified = true;
                                            }
                                            let def_str = format!("{:.2}", spec.default);
                                            if ui
                                                .small_button(tr(lang, "Padrão"))
                                                .on_hover_text(tr_args(
                                                    lang,
                                                    "Restaurar para {val}",
                                                    &[("val", &def_str)],
                                                ))
                                                .clicked()
                                            {
                                                *val = spec.default;
                                                *checkpoint_op = true;
                                                *modified = true;
                                            }
                                            ui.end_row();
                                        }
                                    });
                            });
                        });
                    }

                    let show_curves_inline = !show_right_curves && active_sec.show_curves();
                    let show_hsl_inline = !show_right_curves && active_sec.show_hsl();
                    if active_sec.show_rl_wheels()
                        || active_sec.show_utilities()
                        || active_sec.show_luts()
                        || show_curves_inline
                        || show_hsl_inline
                    {
                        if active_sec.show_wheels() {
                            ui.add_space(6.0);
                            ui.separator();
                        }
                        let mut cg = fx_work.color_grade.take().unwrap_or_default();
                        let (cg_changed, cg_ckpt) = draw_lut_curves_hsl_section_opts(
                            ui,
                            lang,
                            active_sec,
                            &mut cg,
                            &theme,
                            show_curves_inline,
                            show_hsl_inline,
                        );
                        if cg_changed {
                            cg.sanitize();
                            *modified = true;
                            if cg_ckpt {
                                *checkpoint_op = true;
                            }
                        }
                        fx_work.color_grade = (!cg.is_identity()).then_some(cg);
                    }
                });
        };

        if avail_total_w >= 420.0 {
            ui.horizontal_top(|ui| {
                let h = ui.available_height().max(120.0);
                // 1. Árvore lateral expansível estilo VEGAS Pro 2026
                ui.allocate_ui_with_layout(
                    vec2(134.0, h),
                    egui::Layout::top_down(egui::Align::LEFT),
                    |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("cg_sidebar_tree")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                let edit_flags = [
                                    (
                                        ColorGradingSection::All,
                                        wheels_active
                                            || rl_active
                                            || util_active
                                            || lut_active
                                            || curves_active
                                            || hsl_active,
                                    ),
                                    (ColorGradingSection::Luts, lut_active),
                                    (ColorGradingSection::Wheels, wheels_active),
                                    (ColorGradingSection::RlWheels, rl_active),
                                    (ColorGradingSection::Utilities, util_active),
                                    (ColorGradingSection::Curves, curves_active),
                                    (ColorGradingSection::Hsl, hsl_active),
                                ];
                                for (sec, has_edit) in edit_flags {
                                    let children: &[&str] = match sec {
                                        ColorGradingSection::Luts => {
                                            &["LUT de Câmera", "LUT de Look"]
                                        }
                                        ColorGradingSection::Wheels => {
                                            &["Lift", "Gamma", "Gain", "Offset"]
                                        }
                                        ColorGradingSection::RlWheels => {
                                            &["Sombras", "Médios", "Realces", "Offset"]
                                        }
                                        ColorGradingSection::Utilities => &[
                                            "Exposição (EV)",
                                            "Contraste",
                                            "Balanço de branco",
                                            "Saturação",
                                        ],
                                        ColorGradingSection::Curves => &["Curvas de Cor"],
                                        ColorGradingSection::Hsl => &["Curvas HSL"],
                                        ColorGradingSection::All => &[],
                                    };
                                    let exp_id = egui::Id::new(("cg_tree_exp", sec as u8));
                                    let mut expanded = ui.ctx().data_mut(|d| {
                                        d.get_temp::<bool>(exp_id).unwrap_or(matches!(
                                            sec,
                                            ColorGradingSection::Wheels
                                                | ColorGradingSection::RlWheels
                                        ))
                                    });
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 2.0;
                                        if !children.is_empty() {
                                            let glyph = if expanded { "▾" } else { "▸" };
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        egui::RichText::new(glyph)
                                                            .small()
                                                            .color(theme.text_muted),
                                                    )
                                                    .frame(false),
                                                )
                                                .clicked()
                                            {
                                                expanded = !expanded;
                                            }
                                        } else {
                                            ui.add_space(12.0);
                                        }
                                        if ui
                                            .selectable_label(section == sec, sec.label_in(lang))
                                            .clicked()
                                        {
                                            section = sec;
                                        }
                                        if has_edit {
                                            let (dot_r, _) = ui.allocate_exact_size(
                                                vec2(8.0, 14.0),
                                                Sense::hover(),
                                            );
                                            ui.painter().circle_filled(
                                                dot_r.center(),
                                                2.5_f32,
                                                theme.accent,
                                            );
                                        }
                                    });
                                    if expanded && !children.is_empty() {
                                        for &child in children {
                                            ui.horizontal(|ui| {
                                                ui.add_space(18.0);
                                                let lbl = egui::RichText::new(tr(lang, child))
                                                    .small()
                                                    .color(if section == sec {
                                                        theme.text_primary
                                                    } else {
                                                        theme.text_muted
                                                    });
                                                if ui
                                                    .add(egui::Button::new(lbl).frame(false))
                                                    .clicked()
                                                {
                                                    section = sec;
                                                }
                                            });
                                        }
                                    }
                                    ui.ctx().data_mut(|d| d.insert_temp(exp_id, expanded));
                                }
                            });
                    },
                );
                ui.separator();

                if show_right_curves {
                    let right_w = ((avail_total_w - 150.0) * 0.36).clamp(220.0, 310.0);
                    let center_w = (avail_total_w - 156.0 - right_w).max(260.0);
                    ui.allocate_ui_with_layout(
                        vec2(center_w, h),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            render_main_column(
                                ui,
                                section,
                                &mut fx_work,
                                &mut vals,
                                &mut modified,
                                &mut checkpoint_op,
                            );
                        },
                    );
                    ui.separator();
                    // 3. Coluna direita acoplada simultaneamente: Curvas RGB + Curvas HSL (espectro)
                    ui.allocate_ui_with_layout(
                        vec2(right_w, h),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt("cg_right_curves_scroll")
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    let mut cg = fx_work.color_grade.take().unwrap_or_default();
                                    let (c_chg, c_ckpt) =
                                        draw_rgb_curves_panel(ui, lang, &mut cg, &theme);
                                    ui.add_space(6.0);
                                    ui.separator();
                                    let (h_chg, h_ckpt) =
                                        draw_hsl_spectrum_panel(ui, lang, &mut cg, &theme);
                                    if c_chg || h_chg {
                                        cg.sanitize();
                                        modified = true;
                                        if c_ckpt || h_ckpt {
                                            checkpoint_op = true;
                                        }
                                    }
                                    fx_work.color_grade = (!cg.is_identity()).then_some(cg);
                                });
                        },
                    );
                } else {
                    ui.vertical(|ui| {
                        render_main_column(
                            ui,
                            section,
                            &mut fx_work,
                            &mut vals,
                            &mut modified,
                            &mut checkpoint_op,
                        );
                    });
                }
            });
        } else {
            ui.horizontal_wrapped(|ui| {
                for sec in ColorGradingSection::ALL {
                    if ui
                        .selectable_label(section == sec, sec.label_in(lang))
                        .clicked()
                    {
                        section = sec;
                    }
                }
            });
            ui.separator();
            render_main_column(
                ui,
                section,
                &mut fx_work,
                &mut vals,
                &mut modified,
                &mut checkpoint_op,
            );
        }
        ui.ctx().data_mut(|d| d.insert_temp(sec_id, section));

        if modified {
            // a primeira edição coloca o efeito na cadeia (um passo de Desfazer)
            let inserting = fx_idx.is_none();
            if checkpoint_op || inserting {
                self.checkpoint();
            }
            for (i, spec) in specs.iter().enumerate() {
                let Some(&new_val) = vals.get(i) else {
                    continue;
                };
                if let Some(p) = fx_work.params.get_mut(i) {
                    let clamped = if new_val.is_finite() {
                        new_val.clamp(spec.min, spec.max)
                    } else {
                        spec.default
                    };
                    p.edit_at(local_t, clamped, tol);
                }
            }
            if let Some(chain) = self.fx_chain_mut(target) {
                match fx_idx.and_then(|i| chain.get_mut(i)) {
                    Some(slot) => *slot = fx_work,
                    None => chain.push(fx_work),
                }
            }
            if checkpoint_op || inserting {
                self.changed();
            } else {
                self.dialog_change();
            }
        }
    }
}

fn hue_to_rgb(h: f32) -> Color32 {
    let h = if h.is_finite() {
        h.rem_euclid(1.0)
    } else {
        0.0
    };
    let sector = (h * 6.0).floor() as i32;
    let f = h * 6.0 - sector as f32;
    let (r, g, b) = match sector.rem_euclid(6) {
        0 => (1.0, f, 0.0),
        1 => (1.0 - f, 1.0, 0.0),
        2 => (0.0, 1.0, f),
        3 => (0.0, 1.0 - f, 1.0),
        4 => (f, 0.0, 1.0),
        _ => (1.0, 0.0, 1.0 - f),
    };
    Color32::from_rgb(
        (r * 235.0).round() as u8,
        (g * 235.0).round() as u8,
        (b * 235.0).round() as u8,
    )
}

fn paint_chromatic_ring(painter: &egui::Painter, center: Pos2, radius: f32, thickness: f32) {
    const SEGS: usize = 36;
    for i in 0..SEGS {
        let a0 = (i as f32 / SEGS as f32) * std::f32::consts::TAU;
        let a1 = ((i + 1) as f32 / SEGS as f32) * std::f32::consts::TAU;
        let p0 = center + vec2(a0.cos(), a0.sin()) * radius;
        let p1 = center + vec2(a1.cos(), a1.sin()) * radius;
        let col = hue_to_rgb((i as f32 + 0.5) / SEGS as f32);
        painter.line_segment([p0, p1], Stroke::new(thickness, col));
    }
}

/// Roda vetorial original para parâmetros tonais (`Lift`, `Gamma`, `Gain`),
/// com anel cromático, barra vertical de ajuste fino e redefinição individual.
/// Arraste vertical ou horizontal ajusta o valor; duplo clique restaura `default`.
#[allow(clippy::too_many_arguments)]
fn draw_tone_wheel(
    ui: &mut egui::Ui,
    lang: Language,
    id_salt: &str,
    title: &str,
    value: &mut f32,
    min_v: f32,
    max_v: f32,
    default_v: f32,
    accent: Color32,
    diameter: f32,
    theme: &ThemeColors,
) -> bool {
    let mut changed = false;
    let d = if diameter.is_finite() {
        diameter.clamp(48.0, 160.0)
    } else {
        88.0
    };
    let (lo, hi) = if min_v < max_v && min_v.is_finite() && max_v.is_finite() {
        (min_v, max_v)
    } else {
        (0.0, 1.0)
    };
    let def = if default_v.is_finite() {
        default_v.clamp(lo, hi)
    } else {
        (lo + hi) * 0.5
    };
    let span = (hi - lo).max(1e-4);
    let cur = if value.is_finite() {
        (*value).clamp(lo, hi)
    } else {
        def
    };

    ui.group(|ui| {
        ui.vertical(|ui| {
            ui.set_width((d + 22.0).max(94.0));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                ui.add(egui::Label::new(egui::RichText::new(title).small().strong()).truncate());
                let reset_lbl = tr_args(lang, "Redefinir {name}", &[("name", &title)]);
                let is_modified = (cur - def).abs() > 1e-4;
                if icons::icon_button_named(
                    ui,
                    Icon::ResetSpin,
                    &reset_lbl,
                    false,
                    is_modified,
                    theme,
                )
                .clicked()
                {
                    *value = def;
                    changed = true;
                }
            });
            ui.horizontal(|ui| {
                let (rect, resp) = ui.allocate_exact_size(vec2(d, d), Sense::click_and_drag());
                let _ = ui.id().with(id_salt);
                if resp.dragged() {
                    let delta = resp.drag_delta();
                    let step = (delta.x - delta.y) * (span / 140.0);
                    let next = (cur + step).clamp(lo, hi);
                    if (next - *value).abs() > 1e-5 {
                        *value = next;
                        changed = true;
                    }
                }
                if resp.double_clicked() {
                    *value = def;
                    changed = true;
                }
                if ui.is_rect_visible(rect) {
                    paint_tone_wheel_art(ui.painter(), rect, *value, lo, hi, def, accent, theme);
                }
                resp.on_hover_text(tr(
                    lang,
                    "Arraste para ajustar; duplo clique restaura o padrão",
                ));
                ui.scope(|ui| {
                    ui.spacing_mut().slider_width = (d - 8.0).max(40.0);
                    let mut sv = if value.is_finite() {
                        (*value).clamp(lo, hi)
                    } else {
                        def
                    };
                    let sr = ui.add(
                        egui::Slider::new(&mut sv, lo..=hi)
                            .vertical()
                            .show_value(false),
                    );
                    if sr.changed() && sv.is_finite() {
                        *value = sv.clamp(lo, hi);
                        changed = true;
                    }
                    if sr.double_clicked() {
                        *value = def;
                        changed = true;
                    }
                });
            });
            let disp = if value.is_finite() {
                (*value).clamp(lo, hi)
            } else {
                def
            };
            ui.label(
                egui::RichText::new(format!("{disp:.2}"))
                    .small()
                    .monospace(),
            );
        });
    });
    changed
}

#[allow(clippy::too_many_arguments)]
fn paint_tone_wheel_art(
    painter: &egui::Painter,
    rect: Rect,
    value: f32,
    lo: f32,
    hi: f32,
    default_v: f32,
    accent: Color32,
    theme: &ThemeColors,
) {
    if rect.width() <= 8.0 || rect.height() <= 8.0 {
        return;
    }
    let center = rect.center();
    let r = (rect.width().min(rect.height()) * 0.44).max(6.0);
    let ring_col = if theme.high_contrast {
        theme.accent
    } else {
        accent
    };
    let face_col = if theme.high_contrast {
        theme.extreme_bg
    } else {
        theme.extreme_bg.gamma_multiply(0.9)
    };
    painter.circle_filled(center, r, face_col);
    if theme.high_contrast {
        painter.circle_stroke(center, r, Stroke::new(1.5_f32, theme.border));
    } else {
        paint_chromatic_ring(painter, center, r, 2.2_f32);
    }

    // Mira central discreta
    let cross_col = theme.border.gamma_multiply(0.5);
    painter.line_segment(
        [
            pos2(center.x - r * 0.56, center.y),
            pos2(center.x + r * 0.56, center.y),
        ],
        Stroke::new(0.8_f32, cross_col),
    );
    painter.line_segment(
        [
            pos2(center.x, center.y - r * 0.56),
            pos2(center.x, center.y + r * 0.56),
        ],
        Stroke::new(0.8_f32, cross_col),
    );

    // Marca de referência padrão e arco proporcional ao valor atual
    let t = if value.is_finite() {
        ((value - lo) / (hi - lo).max(1e-4)).clamp(0.0, 1.0)
    } else {
        0.5
    };
    let t_def = ((default_v - lo) / (hi - lo).max(1e-4)).clamp(0.0, 1.0);
    let ang_min = std::f32::consts::FRAC_PI_2 + 0.55;
    let ang_span = std::f32::consts::TAU - 1.10;
    let cur_ang = ang_min + t * ang_span;
    let def_ang = ang_min + t_def * ang_span;

    // Pontos de arco vetorial (24 segmentos)
    let segments = 24usize;
    let mut track_pts = Vec::with_capacity(segments + 1);
    for i in 0..=segments {
        let a = ang_min + (i as f32 / segments as f32) * ang_span;
        track_pts.push(center + vec2(a.cos(), a.sin()) * (r * 0.76));
    }
    painter.add(egui::Shape::line(
        track_pts,
        Stroke::new(2.0_f32, theme.border.gamma_multiply(0.7)),
    ));

    let fill_segs = ((t * segments as f32).round() as usize).max(1);
    let mut fill_pts = Vec::with_capacity(fill_segs + 1);
    for i in 0..=fill_segs {
        let f = (i as f32 / segments as f32).min(t);
        let a = ang_min + f * ang_span;
        fill_pts.push(center + vec2(a.cos(), a.sin()) * (r * 0.76));
    }
    if fill_pts.len() >= 2 {
        painter.add(egui::Shape::line(fill_pts, Stroke::new(2.8_f32, ring_col)));
    }

    let def_dir = vec2(def_ang.cos(), def_ang.sin());
    painter.line_segment(
        [center + def_dir * (r * 0.62), center + def_dir * (r * 0.88)],
        Stroke::new(1.2_f32, theme.text_muted),
    );

    let knob = center + vec2(cur_ang.cos(), cur_ang.sin()) * (r * 0.76);
    painter.line_segment([center, knob], Stroke::new(1.8_f32, theme.text_primary));
    painter.circle_filled(knob, 4.0_f32, ring_col);
    painter.circle_stroke(knob, 4.0_f32, Stroke::new(1.0_f32, theme.text_primary));
    painter.circle_filled(center, 2.8_f32, theme.text_primary);
}

/// Pad bidimensional vetorial original para Temperatura (X) × Tonalidade (Y).
fn draw_balance_pad(
    ui: &mut egui::Ui,
    lang: Language,
    temp: &mut f32,
    tint: &mut f32,
    diameter: f32,
    theme: &ThemeColors,
) -> bool {
    let mut changed = false;
    let d = if diameter.is_finite() {
        diameter.clamp(48.0, 160.0)
    } else {
        88.0
    };
    let cur_t = if temp.is_finite() {
        (*temp).clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let cur_n = if tint.is_finite() {
        (*tint).clamp(-1.0, 1.0)
    } else {
        0.0
    };
    ui.group(|ui| {
        ui.vertical(|ui| {
            ui.set_width((d + 12.0).max(86.0));
            let title = tr(lang, "Temp × Tinta");
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                ui.add(egui::Label::new(egui::RichText::new(title).small().strong()).truncate());
                let reset_lbl = tr_args(lang, "Redefinir {name}", &[("name", &title)]);
                let is_modified = cur_t.abs() > 1e-4 || cur_n.abs() > 1e-4;
                if icons::icon_button_named(
                    ui,
                    Icon::ResetSpin,
                    &reset_lbl,
                    false,
                    is_modified,
                    theme,
                )
                .clicked()
                {
                    *temp = 0.0;
                    *tint = 0.0;
                    changed = true;
                }
            });
            let (rect, resp) = ui.allocate_exact_size(vec2(d, d), Sense::click_and_drag());
            let center = rect.center();
            let radius = (rect.width().min(rect.height()) * 0.44).max(6.0);
            if resp.dragged() || resp.clicked() {
                if let Some(pointer) = resp.interact_pointer_pos() {
                    let dx = ((pointer.x - center.x) / radius).clamp(-1.0, 1.0);
                    let dy = (-(pointer.y - center.y) / radius).clamp(-1.0, 1.0);
                    if dx.is_finite() && dy.is_finite() {
                        *temp = dx;
                        *tint = dy;
                        changed = true;
                    }
                }
            }
            if resp.double_clicked() {
                *temp = 0.0;
                *tint = 0.0;
                changed = true;
            }
            if ui.is_rect_visible(rect) {
                paint_balance_pad_art(ui.painter(), rect, *temp, *tint, theme);
            }
            resp.on_hover_text(tr(
                lang,
                "Arraste para ajustar; duplo clique restaura o padrão",
            ));
            let dt = if temp.is_finite() {
                (*temp).clamp(-1.0, 1.0)
            } else {
                0.0
            };
            let dn = if tint.is_finite() {
                (*tint).clamp(-1.0, 1.0)
            } else {
                0.0
            };
            ui.label(
                egui::RichText::new(format!("{dt:+.2} / {dn:+.2}"))
                    .small()
                    .monospace(),
            );
        });
    });
    changed
}

fn paint_balance_pad_art(
    painter: &egui::Painter,
    rect: Rect,
    temp: f32,
    tint: f32,
    theme: &ThemeColors,
) {
    if rect.width() <= 8.0 || rect.height() <= 8.0 {
        return;
    }
    let center = rect.center();
    let r = (rect.width().min(rect.height()) * 0.44).max(6.0);
    let bg = if theme.high_contrast {
        theme.extreme_bg
    } else {
        theme.extreme_bg.gamma_multiply(0.9)
    };
    painter.circle_filled(center, r, bg);
    if theme.high_contrast {
        painter.circle_stroke(center, r, Stroke::new(1.5_f32, theme.border));
    } else {
        // Pontos de referência de cor nos 4 polos (Frio, Quente, Verde, Magenta)
        painter.circle_filled(
            pos2(center.x - r * 0.64, center.y),
            r * 0.15,
            Color32::from_rgb(70, 145, 240).gamma_multiply(0.50),
        );
        painter.circle_filled(
            pos2(center.x + r * 0.64, center.y),
            r * 0.15,
            Color32::from_rgb(245, 160, 65).gamma_multiply(0.50),
        );
        painter.circle_filled(
            pos2(center.x, center.y - r * 0.64),
            r * 0.15,
            Color32::from_rgb(80, 210, 120).gamma_multiply(0.50),
        );
        painter.circle_filled(
            pos2(center.x, center.y + r * 0.64),
            r * 0.15,
            Color32::from_rgb(220, 95, 195).gamma_multiply(0.50),
        );
        paint_chromatic_ring(painter, center, r, 2.2_f32);
    }
    painter.line_segment(
        [
            pos2(center.x - r * 0.92, center.y),
            pos2(center.x + r * 0.92, center.y),
        ],
        Stroke::new(0.9_f32, theme.border.gamma_multiply(0.6)),
    );
    painter.line_segment(
        [
            pos2(center.x, center.y - r * 0.92),
            pos2(center.x, center.y + r * 0.92),
        ],
        Stroke::new(0.9_f32, theme.border.gamma_multiply(0.6)),
    );

    let tx = if temp.is_finite() {
        temp.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let ty = if tint.is_finite() {
        tint.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let pos = pos2(center.x + tx * r * 0.84, center.y - ty * r * 0.84);
    painter.line_segment([center, pos], Stroke::new(1.5_f32, theme.accent));
    painter.circle_filled(pos, 4.5_f32, theme.accent);
    painter.circle_stroke(pos, 4.5_f32, Stroke::new(1.2_f32, theme.text_primary));
}

fn lut_display_name(lut_path: Option<&str>, lang: Language) -> String {
    let Some(p) = lut_path.filter(|s| !s.trim().is_empty()) else {
        return tr(lang, "Nenhuma").to_string();
    };
    if let Some((_, label)) = ColorGradeCurves::BUILTIN_LUTS
        .iter()
        .find(|(id, _)| *id == p)
    {
        return tr(lang, label).to_string();
    }
    std::path::Path::new(p)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.to_string())
}

/// Projeção matemática de deslocamento cromático `[r, g, b]` (`-1..1`) para
/// coordenadas `(x, y)` no disco unitário da roda de cor (vermelho a 0°,
/// verde a 120°, azul a 240°).
fn rgb_to_wheel_xy(rgb: [f32; 3]) -> (f32, f32) {
    let r = if rgb[0].is_finite() {
        rgb[0].clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let g = if rgb[1].is_finite() {
        rgb[1].clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let b = if rgb[2].is_finite() {
        rgb[2].clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let mut x = (r - 0.5 * g - 0.5 * b) / 1.5;
    let mut y = (0.866_025_4 * (g - b)) / 1.5;
    let len = (x * x + y * y).sqrt();
    if len > 1.0 && len.is_finite() {
        x /= len;
        y /= len;
    }
    (x, y)
}

/// Conversão inversa do disco unitário `(x, y)` para deslocamento cromático
/// `[r, g, b]` com soma zero (sem alterar a luminância `Y`).
fn wheel_xy_to_rgb(x: f32, y: f32) -> [f32; 3] {
    let mut x = if x.is_finite() { x } else { 0.0 };
    let mut y = if y.is_finite() { y } else { 0.0 };
    let len = (x * x + y * y).sqrt();
    if len > 1.0 && len.is_finite() {
        x /= len;
        y /= len;
    }
    let r = x.clamp(-1.0, 1.0);
    let g = (-0.5 * x + 0.866_025_4 * y).clamp(-1.0, 1.0);
    let b = (-0.5 * x - 0.866_025_4 * y).clamp(-1.0, 1.0);
    [r, g, b]
}

/// Barra vertical de duplo cursor *Limiar* (Threshold) das Rodas RL, como no
/// painel Color Grading do VEGAS Pro 2026: realces no topo, sombras na base.
fn draw_rl_threshold_bar(
    ui: &mut egui::Ui,
    lang: Language,
    shadow_thresh: &mut f32,
    highlight_thresh: &mut f32,
    height: f32,
    theme: &ThemeColors,
) -> (bool, bool) {
    let mut changed = false;
    let mut ckpt = false;
    let mut sh = if shadow_thresh.is_finite() {
        (*shadow_thresh).clamp(0.05, 0.60)
    } else {
        0.33
    };
    let mut hi = if highlight_thresh.is_finite() {
        (*highlight_thresh).clamp(0.40, 0.95)
    } else {
        0.67
    };
    if hi < sh + 0.05 {
        hi = (sh + 0.05).min(0.95);
    }

    ui.vertical(|ui| {
        ui.set_width(52.0);
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.label(
            egui::RichText::new(tr(lang, "Limiar"))
                .small()
                .strong()
                .color(theme.text_muted),
        );
        if ui
            .add(
                egui::DragValue::new(&mut hi)
                    .range(0.40..=0.95)
                    .speed(0.005)
                    .fixed_decimals(3),
            )
            .on_hover_text(tr(lang, "Limiar de realces:"))
            .changed()
        {
            changed = true;
        }
        let rail_h = height.clamp(110.0, 260.0);
        let (rect, resp) = ui.allocate_exact_size(vec2(44.0, rail_h), Sense::click_and_drag());
        let top_y = rect.top() + 8.0;
        let bot_y = (rect.bottom() - 8.0).max(top_y + 1.0);
        let span_y = (bot_y - top_y).max(1.0);
        let to_y = |v: f32| bot_y - v.clamp(0.0, 1.0) * span_y;
        let hi_y = to_y(hi);
        let sh_y = to_y(sh);

        let drag_id = ui.id().with("cg_rl_thresh_drag");
        if resp.drag_started() {
            if let Some(pos) = resp.interact_pointer_pos() {
                let which = if (pos.y - hi_y).abs() <= (pos.y - sh_y).abs() {
                    1u8
                } else {
                    0u8
                };
                ui.ctx().data_mut(|d| d.insert_temp(drag_id, which));
            }
            ckpt = true;
        }
        if resp.dragged() {
            if let Some(pos) = resp.interact_pointer_pos() {
                let which = ui
                    .ctx()
                    .data_mut(|d| d.get_temp::<u8>(drag_id).unwrap_or(0));
                let v = ((bot_y - pos.y) / span_y).clamp(0.0, 1.0);
                if which == 1 {
                    let nv = v.clamp((sh + 0.05).max(0.40), 0.95);
                    if (nv - hi).abs() > 1e-4 {
                        hi = nv;
                        changed = true;
                    }
                } else {
                    let nv = v.clamp(0.05, (hi - 0.05).min(0.60));
                    if (nv - sh).abs() > 1e-4 {
                        sh = nv;
                        changed = true;
                    }
                }
            }
        }
        if resp.double_clicked() {
            sh = 0.33;
            hi = 0.67;
            changed = true;
            ckpt = true;
        }
        if ui.is_rect_visible(rect) {
            let p = ui.painter();
            let cx = rect.center().x;
            p.line_segment(
                [pos2(cx, top_y), pos2(cx, bot_y)],
                Stroke::new(2.0_f32, theme.border),
            );
            // Faixa de médios destacada entre os dois limiares
            p.line_segment(
                [pos2(cx, hi_y), pos2(cx, sh_y)],
                Stroke::new(3.0_f32, theme.accent),
            );
            for (ty, side) in [(hi_y, -1.0_f32), (sh_y, 1.0_f32)] {
                let thumb = Rect::from_center_size(pos2(cx + side * 6.0, ty), vec2(12.0, 8.0));
                p.rect_filled(thumb, 1.5, theme.text_primary);
                p.line_segment(
                    [
                        pos2(thumb.left() + 2.5, thumb.center().y - 1.2),
                        pos2(thumb.right() - 2.5, thumb.center().y - 1.2),
                    ],
                    Stroke::new(1.0_f32, theme.extreme_bg),
                );
                p.line_segment(
                    [
                        pos2(thumb.left() + 2.5, thumb.center().y + 1.2),
                        pos2(thumb.right() - 2.5, thumb.center().y + 1.2),
                    ],
                    Stroke::new(1.0_f32, theme.extreme_bg),
                );
            }
        }
        if ui
            .add(
                egui::DragValue::new(&mut sh)
                    .range(0.05..=0.60)
                    .speed(0.005)
                    .fixed_decimals(3),
            )
            .on_hover_text(tr(lang, "Limiar de sombras:"))
            .changed()
        {
            changed = true;
        }
    });

    if changed {
        *shadow_thresh = sh.clamp(0.05, 0.60);
        *highlight_thresh = hi.clamp((sh + 0.05).max(0.40), 0.95);
    }
    (changed, ckpt)
}

/// Roda de cor cromática 2D estilo VEGAS Pro 2026 com campos numéricos `R/G/B`,
/// barra vertical de luminância `Y`, redefinição individual e vetor cromático.
fn draw_rl_color_wheel(
    ui: &mut egui::Ui,
    lang: Language,
    id_salt: &str,
    title: &str,
    rgba: &mut [f32; 4],
    diameter: f32,
    theme: &ThemeColors,
) -> (bool, bool) {
    let mut changed = false;
    let mut ckpt = false;
    let d = if diameter.is_finite() {
        diameter.clamp(68.0, 140.0)
    } else {
        92.0
    };
    let is_modified = rgba.iter().any(|v| v.is_finite() && v.abs() > 1e-4);

    ui.group(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(title).small().strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let reset_lbl = tr_args(lang, "Redefinir {name}", &[("name", &title)]);
                    if icons::icon_button_named(
                        ui,
                        Icon::ResetSpin,
                        &reset_lbl,
                        false,
                        is_modified,
                        theme,
                    )
                    .clicked()
                    {
                        *rgba = [0.0; 4];
                        changed = true;
                        ckpt = true;
                    }
                });
            });
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                // Disco cromático interativo 2D
                let (rect, resp) = ui.allocate_exact_size(vec2(d, d), Sense::click_and_drag());
                let _ = ui.id().with(id_salt);
                let center = rect.center();
                let radius = (d * 0.45).max(12.0);
                if resp.drag_started() {
                    ckpt = true;
                }
                if resp.dragged() || resp.clicked() {
                    if let Some(pos) = resp.interact_pointer_pos() {
                        let dx = (pos.x - center.x) / radius;
                        let dy = -(pos.y - center.y) / radius;
                        let [nr, ng, nb] = wheel_xy_to_rgb(dx, dy);
                        rgba[0] = nr;
                        rgba[1] = ng;
                        rgba[2] = nb;
                        changed = true;
                    }
                }
                if resp.double_clicked() {
                    rgba[0] = 0.0;
                    rgba[1] = 0.0;
                    rgba[2] = 0.0;
                    changed = true;
                    ckpt = true;
                }
                if ui.is_rect_visible(rect) {
                    let p = ui.painter();
                    let face = if theme.high_contrast {
                        theme.extreme_bg
                    } else {
                        theme.extreme_bg.gamma_multiply(0.92)
                    };
                    p.circle_filled(center, radius, face);
                    if theme.high_contrast {
                        p.circle_stroke(center, radius, Stroke::new(1.5_f32, theme.border));
                    } else {
                        paint_chromatic_ring(p, center, radius, 2.6_f32);
                    }
                    // Mira central sutil
                    let cross = theme.border.gamma_multiply(0.45);
                    p.line_segment(
                        [
                            pos2(center.x - radius * 0.85, center.y),
                            pos2(center.x + radius * 0.85, center.y),
                        ],
                        Stroke::new(0.75_f32, cross),
                    );
                    p.line_segment(
                        [
                            pos2(center.x, center.y - radius * 0.85),
                            pos2(center.x, center.y + radius * 0.85),
                        ],
                        Stroke::new(0.75_f32, cross),
                    );
                    // Vetor cromático + ponto branco
                    let (wx, wy) = rgb_to_wheel_xy([rgba[0], rgba[1], rgba[2]]);
                    let dot = pos2(center.x + wx * radius * 0.88, center.y - wy * radius * 0.88);
                    let ang =
                        wy.atan2(wx).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU;
                    let vec_col = if wx * wx + wy * wy > 0.002 {
                        hue_to_rgb(ang)
                    } else {
                        theme.text_muted
                    };
                    p.line_segment([center, dot], Stroke::new(2.0_f32, vec_col));
                    p.circle_filled(dot, 3.8_f32, theme.text_primary);
                    p.circle_stroke(dot, 3.8_f32, Stroke::new(1.0_f32, theme.extreme_bg));
                }
                resp.on_hover_text(tr(
                    lang,
                    "Arraste na roda para ajustar cor; duplo clique zera",
                ));

                // Coluna à direita da roda: R / G / B + barra vertical Y + valor Y
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for (idx, lbl) in [(0usize, "R:"), (1, "G:"), (2, "B:")] {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 3.0;
                            ui.label(
                                egui::RichText::new(lbl)
                                    .small()
                                    .monospace()
                                    .color(theme.text_muted),
                            );
                            let mut v = if rgba[idx].is_finite() {
                                rgba[idx].clamp(-1.0, 1.0)
                            } else {
                                0.0
                            };
                            let dr = ui.add(
                                egui::DragValue::new(&mut v)
                                    .range(-1.0..=1.0)
                                    .speed(0.005)
                                    .fixed_decimals(3),
                            );
                            if dr.drag_started() {
                                ckpt = true;
                            }
                            if dr.changed() {
                                rgba[idx] = v;
                                changed = true;
                            }
                        });
                    }
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 3.0;
                        ui.label(
                            egui::RichText::new("Y:")
                                .small()
                                .monospace()
                                .color(theme.text_muted),
                        );
                        let mut yv = if rgba[3].is_finite() {
                            rgba[3].clamp(-1.0, 1.0)
                        } else {
                            0.0
                        };
                        let yr = ui.add(
                            egui::DragValue::new(&mut yv)
                                .range(-1.0..=1.0)
                                .speed(0.005)
                                .fixed_decimals(3),
                        );
                        if yr.drag_started() {
                            ckpt = true;
                        }
                        if yr.changed() {
                            rgba[3] = yv;
                            changed = true;
                        }
                    });
                });
                // Barra vertical dedicada de luminância Y
                ui.scope(|ui| {
                    ui.spacing_mut().slider_width = (d - 8.0).max(48.0);
                    let mut yv = if rgba[3].is_finite() {
                        rgba[3].clamp(-1.0, 1.0)
                    } else {
                        0.0
                    };
                    let sr = ui.add(
                        egui::Slider::new(&mut yv, -1.0..=1.0)
                            .vertical()
                            .show_value(false),
                    );
                    if sr.drag_started() {
                        ckpt = true;
                    }
                    if sr.double_clicked() {
                        rgba[3] = 0.0;
                        changed = true;
                        ckpt = true;
                    } else if sr.changed() && yv.is_finite() {
                        rgba[3] = yv.clamp(-1.0, 1.0);
                        changed = true;
                    }
                });
            });
        });
    });
    (changed, ckpt)
}

/// Seção de LUT (.cube ou integrada), Curvas RGB e 6 bandas HSL no painel Color Grading.
#[cfg_attr(not(test), allow(dead_code))]
fn draw_lut_curves_hsl_section(
    ui: &mut egui::Ui,
    lang: Language,
    section: ColorGradingSection,
    cg: &mut ColorGradeCurves,
    theme: &ThemeColors,
) -> (bool, bool) {
    draw_lut_curves_hsl_section_opts(
        ui,
        lang,
        section,
        cg,
        theme,
        section.show_curves(),
        section.show_hsl(),
    )
}

fn draw_lut_curves_hsl_section_opts(
    ui: &mut egui::Ui,
    lang: Language,
    section: ColorGradingSection,
    cg: &mut ColorGradeCurves,
    theme: &ThemeColors,
    show_curves: bool,
    show_hsl: bool,
) -> (bool, bool) {
    let mut changed = false;
    let mut ckpt = false;
    let mut drew_prev = false;

    if section.show_rl_wheels() {
        ui.horizontal(|ui| {
            ui.strong(tr(lang, "Rodas de Cor RL (Limite de Faixa)"));
            if ui.small_button(tr(lang, "Zerar RL")).clicked() {
                cg.rl_shadows = [0.0; 4];
                cg.rl_midtones = [0.0; 4];
                cg.rl_highlights = [0.0; 4];
                cg.rl_offset = [0.0; 4];
                cg.rl_shadow_thresh = 0.33;
                cg.rl_highlight_thresh = 0.67;
                changed = true;
                ckpt = true;
            }
        });
        ui.add_space(4.0);
        let avail_w = ui.available_width();
        let wheel_d = if avail_w >= 480.0 {
            96.0_f32
        } else if avail_w >= 360.0 {
            82.0_f32
        } else {
            70.0_f32
        };
        ui.horizontal_top(|ui| {
            let (t_chg, t_ckpt) = draw_rl_threshold_bar(
                ui,
                lang,
                &mut cg.rl_shadow_thresh,
                &mut cg.rl_highlight_thresh,
                wheel_d * 2.0 + 36.0,
                theme,
            );
            changed |= t_chg;
            ckpt |= t_ckpt;

            let cols = if avail_w >= 360.0 { 2 } else { 1 };
            egui::Grid::new("cg_rl_wheels_grid")
                .num_columns(cols)
                .spacing([6.0, 6.0])
                .show(ui, |ui| {
                    let (c0, k0) = draw_rl_color_wheel(
                        ui,
                        lang,
                        "rl_shadows",
                        tr(lang, "Sombras RL"),
                        &mut cg.rl_shadows,
                        wheel_d,
                        theme,
                    );
                    changed |= c0;
                    ckpt |= k0;
                    if cols == 1 {
                        ui.end_row();
                    }
                    let (c1, k1) = draw_rl_color_wheel(
                        ui,
                        lang,
                        "rl_midtones",
                        tr(lang, "Médios RL"),
                        &mut cg.rl_midtones,
                        wheel_d,
                        theme,
                    );
                    changed |= c1;
                    ckpt |= k1;
                    ui.end_row();
                    let (c2, k2) = draw_rl_color_wheel(
                        ui,
                        lang,
                        "rl_highlights",
                        tr(lang, "Realces RL"),
                        &mut cg.rl_highlights,
                        wheel_d,
                        theme,
                    );
                    changed |= c2;
                    ckpt |= k2;
                    if cols == 1 {
                        ui.end_row();
                    }
                    let (c3, k3) = draw_rl_color_wheel(
                        ui,
                        lang,
                        "rl_offset",
                        tr(lang, "Offset RL"),
                        &mut cg.rl_offset,
                        wheel_d,
                        theme,
                    );
                    changed |= c3;
                    ckpt |= k3;
                    ui.end_row();
                });
        });
        drew_prev = true;
    }

    if section.show_utilities() {
        if drew_prev {
            ui.add_space(6.0);
            ui.separator();
        }
        ui.horizontal(|ui| {
            ui.strong(tr(lang, "Utilitários de Cor"));
            if ui.small_button(tr(lang, "Zerar utilitários")).clicked() {
                cg.exposure = 0.0;
                cg.contrast = 0.0;
                cg.saturation = 0.0;
                cg.temperature = 0.0;
                cg.tint = 0.0;
                changed = true;
                ckpt = true;
            }
        });
        egui::Grid::new("cg_utilities_grid")
            .num_columns(2)
            .spacing([8.0, 4.0])
            .show(ui, |ui| {
                ui.label(tr(lang, "Exposição (EV)"));
                changed |= ui
                    .add(egui::Slider::new(&mut cg.exposure, -3.0..=3.0).fixed_decimals(2))
                    .changed();
                ui.end_row();
                ui.label(tr(lang, "Contraste"));
                changed |= ui
                    .add(egui::Slider::new(&mut cg.contrast, -1.0..=1.0).fixed_decimals(2))
                    .changed();
                ui.end_row();
                ui.label(tr(lang, "Saturação"));
                changed |= ui
                    .add(egui::Slider::new(&mut cg.saturation, -1.0..=1.0).fixed_decimals(2))
                    .changed();
                ui.end_row();
                ui.label(tr(lang, "Temperatura"));
                changed |= ui
                    .add(egui::Slider::new(&mut cg.temperature, -1.0..=1.0).fixed_decimals(2))
                    .changed();
                ui.end_row();
                ui.label(tr(lang, "Tinta"));
                changed |= ui
                    .add(egui::Slider::new(&mut cg.tint, -1.0..=1.0).fixed_decimals(2))
                    .changed();
                ui.end_row();
            });
        drew_prev = true;
    }

    if section.show_luts() {
        if drew_prev {
            ui.add_space(6.0);
            ui.separator();
        }
        ui.strong(tr(lang, "LUT de Câmera / Look (.cube)"));
        ui.horizontal_wrapped(|ui| {
            let cur_label = lut_display_name(cg.lut_path.as_deref(), lang);
            egui::ComboBox::from_id_salt("cg_lut_combo")
                .selected_text(cur_label)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(cg.lut_path.is_none(), tr(lang, "Nenhuma"))
                        .clicked()
                    {
                        cg.lut_path = None;
                        changed = true;
                        ckpt = true;
                    }
                    for (id, name) in ColorGradeCurves::BUILTIN_LUTS {
                        let active = cg.lut_path.as_deref() == Some(id);
                        if ui.selectable_label(active, tr(lang, name)).clicked() {
                            cg.lut_path = Some(id.to_string());
                            changed = true;
                            ckpt = true;
                        }
                    }
                });
            if ui
                .button(tr(lang, "Carregar .cube..."))
                .on_hover_text(tr(lang, "Selecionar arquivo de LUT 1D/3D no formato .cube"))
                .clicked()
            {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("LUT Cube", &["cube", "CUBE"])
                    .pick_file()
                {
                    cg.lut_path = Some(path.display().to_string());
                    changed = true;
                    ckpt = true;
                }
            }
            if ui
                .add_enabled(cg.lut_path.is_some(), egui::Button::new(tr(lang, "Limpar")))
                .clicked()
            {
                cg.lut_path = None;
                changed = true;
                ckpt = true;
            }
        });
        ui.horizontal(|ui| {
            ui.label(tr(lang, "Intensidade da LUT"));
            if ui
                .add(egui::Slider::new(&mut cg.lut_strength, 0.0..=1.0).fixed_decimals(2))
                .changed()
            {
                changed = true;
            }
            if ui
                .checkbox(
                    &mut cg.lut_tetrahedral,
                    tr(lang, "Interpolação tetraédrica"),
                )
                .on_hover_text(tr(
                    lang,
                    "Usa interpolação tetraédrica de maior precisão na aplicação de LUTs 3D (VEGAS Pro 22–2026)",
                ))
                .changed()
            {
                changed = true;
                ckpt = true;
            }
        });
        drew_prev = true;
    }

    if show_curves {
        if drew_prev {
            ui.add_space(4.0);
            ui.separator();
        }
        let (c_chg, c_ckpt) = draw_rgb_curves_panel(ui, lang, cg, theme);
        changed |= c_chg;
        ckpt |= c_ckpt;
        drew_prev = true;
    }

    if show_hsl {
        if drew_prev {
            ui.add_space(4.0);
            ui.separator();
        }
        let (h_chg, h_ckpt) = draw_hsl_spectrum_panel(ui, lang, cg, theme);
        changed |= h_chg;
        ckpt |= h_ckpt;
    }

    (changed, ckpt)
}

/// Painel *Curvas RGB* com sobreposição visual dos 4 canais (Master, R, G, B).
fn draw_rgb_curves_panel(
    ui: &mut egui::Ui,
    lang: Language,
    cg: &mut ColorGradeCurves,
    theme: &ThemeColors,
) -> (bool, bool) {
    let mut changed = false;
    let mut ckpt = false;
    ui.horizontal_wrapped(|ui| {
        ui.strong(tr(lang, "Curvas RGB"));
        if ui.small_button(tr(lang, "Zerar curvas")).clicked() {
            cg.master.clear();
            cg.red.clear();
            cg.green.clear();
            cg.blue.clear();
            changed = true;
            ckpt = true;
        }
    });
    let ch_id = egui::Id::new("cg_curve_channel_state");
    let mut active_ch = ui
        .ctx()
        .data_mut(|d| d.get_temp::<usize>(ch_id).unwrap_or(0));
    let channels = [
        (0usize, tr(lang, "Master"), theme.text_primary),
        (1, tr(lang, "Vermelho"), Color32::from_rgb(235, 95, 95)),
        (2, tr(lang, "Verde"), Color32::from_rgb(95, 220, 120)),
        (3, tr(lang, "Azul"), Color32::from_rgb(95, 165, 240)),
    ];
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for &(ci, name, col) in &channels {
            let text = egui::RichText::new(name).small().color(if active_ch == ci {
                theme.accent
            } else {
                col
            });
            if ui.selectable_label(active_ch == ci, text).clicked() {
                active_ch = ci;
            }
        }
        if ui.small_button(tr(lang, "Redefinir curva")).clicked() {
            match active_ch {
                1 => cg.red.clear(),
                2 => cg.green.clear(),
                3 => cg.blue.clear(),
                _ => cg.master.clear(),
            }
            changed = true;
            ckpt = true;
        }
    });
    ui.ctx().data_mut(|d| d.insert_temp(ch_id, active_ch));

    // Cópias das curvas inativas para exibir sobreposição simultânea (VEGAS 2026)
    let ghosts: [(Vec<[f32; 2]>, Color32); 3] = match active_ch {
        1 => [
            (cg.master.clone(), channels[0].2),
            (cg.green.clone(), channels[2].2),
            (cg.blue.clone(), channels[3].2),
        ],
        2 => [
            (cg.master.clone(), channels[0].2),
            (cg.red.clone(), channels[1].2),
            (cg.blue.clone(), channels[3].2),
        ],
        3 => [
            (cg.master.clone(), channels[0].2),
            (cg.red.clone(), channels[1].2),
            (cg.green.clone(), channels[2].2),
        ],
        _ => [
            (cg.red.clone(), channels[1].2),
            (cg.green.clone(), channels[2].2),
            (cg.blue.clone(), channels[3].2),
        ],
    };

    let line_col = channels
        .get(active_ch)
        .map(|c| c.2)
        .unwrap_or(theme.text_primary);
    let curve_pts = match active_ch {
        1 => &mut cg.red,
        2 => &mut cg.green,
        3 => &mut cg.blue,
        _ => &mut cg.master,
    };
    if draw_rgb_curve_editor(ui, lang, curve_pts, line_col, &ghosts, theme) {
        changed = true;
    }
    (changed, ckpt)
}

/// Painel *Curvas HSL (6 setores)* com gráfico interativo de espectro cromático
/// (Matiz × Matiz / Matiz × Saturação / Matiz × Luminância) estilo VEGAS Pro 2026.
fn draw_hsl_spectrum_panel(
    ui: &mut egui::Ui,
    lang: Language,
    cg: &mut ColorGradeCurves,
    theme: &ThemeColors,
) -> (bool, bool) {
    let mut changed = false;
    let mut ckpt = false;
    let mode_id = egui::Id::new("cg_hsl_curve_mode");
    let mut mode = ui
        .ctx()
        .data_mut(|d| d.get_temp::<usize>(mode_id).unwrap_or(0))
        .min(2);
    let mode_names = [
        tr(lang, "Matiz × Matiz"),
        tr(lang, "Matiz × Saturação"),
        tr(lang, "Matiz × Luminância"),
    ];
    ui.horizontal_wrapped(|ui| {
        ui.strong(tr(lang, "Curvas HSL (6 setores)"));
        if ui.small_button(tr(lang, "Zerar HSL")).clicked() {
            cg.hsl_bands.clear();
            changed = true;
            ckpt = true;
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (mi, &mname) in mode_names.iter().enumerate() {
            if ui
                .selectable_label(mode == mi, egui::RichText::new(mname).small())
                .clicked()
            {
                mode = mi;
            }
        }
    });
    ui.ctx().data_mut(|d| d.insert_temp(mode_id, mode));

    let band_id = egui::Id::new("cg_hsl_band_state");
    let mut active_band = ui
        .ctx()
        .data_mut(|d| d.get_temp::<usize>(band_id).unwrap_or(0))
        .min(5);
    let band_colors = [
        Color32::from_rgb(235, 80, 80),
        Color32::from_rgb(235, 210, 75),
        Color32::from_rgb(80, 210, 110),
        Color32::from_rgb(75, 210, 225),
        Color32::from_rgb(85, 135, 235),
        Color32::from_rgb(220, 85, 200),
    ];

    // Gráfico espectral interativo (6 nós distribuídos no arco-íris)
    let w = ui.available_width().clamp(140.0, 290.0);
    let h = 112.0_f32;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click_and_drag());
    let max_abs = if mode == 0 { 0.5_f32 } else { 1.0_f32 };
    let sector_x = |i: usize| -> f32 { rect.left() + ((i as f32 + 0.5) / 6.0) * rect.width() };
    let val_y = |v: f32| -> f32 {
        let n = (v / max_abs).clamp(-1.0, 1.0);
        rect.center().y - n * (rect.height() * 0.42)
    };
    let drag_band_id = ui.id().with("cg_hsl_drag_band");
    if resp.drag_started() || resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let best = (0..6usize)
                .min_by(|&a, &b| {
                    (sector_x(a) - pos.x)
                        .abs()
                        .total_cmp(&(sector_x(b) - pos.x).abs())
                })
                .unwrap_or(0);
            active_band = best;
            ui.ctx().data_mut(|d| d.insert_temp(drag_band_id, best));
            if resp.drag_started() {
                ckpt = true;
            }
        }
    }
    if resp.dragged() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let bi = ui
                .ctx()
                .data_mut(|d| d.get_temp::<usize>(drag_band_id).unwrap_or(active_band))
                .min(5);
            active_band = bi;
            let norm =
                ((rect.center().y - pos.y) / (rect.height() * 0.42).max(1.0)).clamp(-1.0, 1.0);
            let new_val = norm * max_abs;
            if cg.hsl_bands.len() < 6 {
                cg.hsl_bands.resize(6, [0.0, 0.0, 0.0]);
            }
            if let Some(slot) = cg.hsl_bands.get_mut(bi) {
                slot[mode] = new_val;
                changed = true;
            }
        }
    }
    if resp.double_clicked() {
        if let Some(slot) = cg.hsl_bands.get_mut(active_band) {
            slot[mode] = 0.0;
            changed = true;
            ckpt = true;
        }
    }
    if ui.is_rect_visible(rect) {
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 2.0, theme.extreme_bg);
        // Fundo com faixas suaves do espectro cromático
        if !theme.high_contrast {
            const STRIPS: usize = 36;
            let sw = rect.width() / STRIPS as f32;
            for i in 0..STRIPS {
                let col = hue_to_rgb(i as f32 / STRIPS as f32).gamma_multiply(0.24);
                let sr = Rect::from_min_size(
                    pos2(rect.left() + i as f32 * sw, rect.top()),
                    vec2(sw + 1.0, rect.height()),
                );
                p.rect_filled(sr, 0.0, col);
            }
        }
        p.rect_stroke(
            rect,
            2.0,
            Stroke::new(1.0_f32, theme.border),
            StrokeKind::Inside,
        );
        // Linha central de identidade
        p.line_segment(
            [
                pos2(rect.left(), rect.center().y),
                pos2(rect.right(), rect.center().y),
            ],
            Stroke::new(1.0_f32, theme.border.gamma_multiply(0.8)),
        );
        // Curva suave passando pelos 6 setores
        let mut pts = Vec::with_capacity(6);
        for bi in 0..6usize {
            let v = cg.hsl_bands.get(bi).map(|b| b[mode]).unwrap_or(0.0);
            let pt = pos2(sector_x(bi), val_y(v));
            let bcol = band_colors.get(bi).copied().unwrap_or(theme.text_primary);
            if bi == active_band || v.abs() > 1e-4 {
                p.line_segment(
                    [pos2(pt.x, rect.top()), pos2(pt.x, rect.bottom())],
                    Stroke::new(1.0_f32, bcol.gamma_multiply(0.65)),
                );
            }
            pts.push(pt);
        }
        if pts.len() >= 2 {
            p.add(egui::Shape::line(
                pts.clone(),
                Stroke::new(1.8_f32, theme.text_primary),
            ));
        }
        for (bi, pt) in pts.into_iter().enumerate() {
            let bcol = band_colors.get(bi).copied().unwrap_or(theme.text_primary);
            let r = if bi == active_band { 4.8_f32 } else { 3.6_f32 };
            p.circle_filled(pt, r, bcol);
            p.circle_stroke(pt, r, Stroke::new(1.1_f32, theme.text_primary));
        }
    }

    // Seletor de setor + sliders precisos
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        for (bi, &name) in ColorGradeCurves::HSL_BAND_NAMES.iter().enumerate() {
            let bcol = band_colors.get(bi).copied().unwrap_or(theme.text_primary);
            let lbl = egui::RichText::new(tr(lang, name))
                .small()
                .color(if active_band == bi {
                    theme.accent
                } else {
                    bcol
                });
            if ui.selectable_label(active_band == bi, lbl).clicked() {
                active_band = bi;
            }
        }
    });
    ui.ctx().data_mut(|d| d.insert_temp(band_id, active_band));

    let mut band = cg.hsl_bands.get(active_band).copied().unwrap_or([0.0; 3]);
    let mut band_changed = false;
    egui::Grid::new("cg_hsl_sliders")
        .num_columns(2)
        .spacing([6.0, 3.0])
        .show(ui, |ui| {
            ui.label(egui::RichText::new(tr(lang, "Matiz")).small());
            band_changed |= ui
                .add(egui::Slider::new(&mut band[0], -0.5..=0.5).fixed_decimals(2))
                .changed();
            ui.end_row();
            ui.label(egui::RichText::new(tr(lang, "Saturação")).small());
            band_changed |= ui
                .add(egui::Slider::new(&mut band[1], -1.0..=1.0).fixed_decimals(2))
                .changed();
            ui.end_row();
            ui.label(egui::RichText::new(tr(lang, "Luminância")).small());
            band_changed |= ui
                .add(egui::Slider::new(&mut band[2], -1.0..=1.0).fixed_decimals(2))
                .changed();
            ui.end_row();
        });
    if band_changed {
        if cg.hsl_bands.len() < 6 {
            cg.hsl_bands.resize(6, [0.0, 0.0, 0.0]);
        }
        if let Some(slot) = cg.hsl_bands.get_mut(active_band) {
            *slot = band;
        }
        changed = true;
    }
    (changed, ckpt)
}

fn draw_rgb_curve_editor(
    ui: &mut egui::Ui,
    lang: Language,
    pts: &mut Vec<[f32; 2]>,
    line_col: Color32,
    ghosts: &[(Vec<[f32; 2]>, Color32)],
    theme: &ThemeColors,
) -> bool {
    let side = ui.available_width().clamp(110.0, 210.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(side, side), Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 3.0, theme.tl_ruler_bg);
    painter.rect_stroke(
        rect,
        3.0,
        Stroke::new(1.0_f32, theme.border),
        StrokeKind::Inside,
    );

    for step in 1..4 {
        let f = step as f32 * 0.25;
        let gx = rect.left() + f * rect.width();
        let gy = rect.top() + f * rect.height();
        let grid_stroke = Stroke::new(0.8_f32, theme.border.gamma_multiply(0.45));
        painter.line_segment([pos2(gx, rect.top()), pos2(gx, rect.bottom())], grid_stroke);
        painter.line_segment([pos2(rect.left(), gy), pos2(rect.right(), gy)], grid_stroke);
    }
    painter.line_segment(
        [rect.left_bottom(), rect.right_top()],
        Stroke::new(1.0_f32, theme.border.gamma_multiply(0.7)),
    );

    let drag_id = ui.id().with("cg_curve_drag_idx");
    let mut changed = false;
    let to_screen = |x: f32, y: f32| -> Pos2 {
        let sx = rect.left() + x.clamp(0.0, 1.0) * rect.width();
        let sy = rect.bottom() - y.clamp(0.0, 1.0) * rect.height();
        pos2(sx, sy)
    };
    let to_norm = |p: Pos2| -> [f32; 2] {
        let w = rect.width().max(1.0);
        let h = rect.height().max(1.0);
        let nx = ((p.x - rect.left()) / w).clamp(0.0, 1.0);
        let ny = ((rect.bottom() - p.y) / h).clamp(0.0, 1.0);
        [nx, ny]
    };

    if resp.drag_started() {
        if let Some(pos) = resp.interact_pointer_pos() {
            if pts.is_empty() {
                *pts = ColorGradeCurves::default_curve();
            }
            let hit = pts
                .iter()
                .enumerate()
                .filter_map(|(i, p)| {
                    let d = to_screen(p[0], p[1]).distance(pos);
                    (d <= 14.0).then_some((i, d))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i);
            let idx = if let Some(i) = hit {
                i
            } else if pts.len() < 32 {
                let np = to_norm(pos);
                pts.push(np);
                pts.len() - 1
            } else {
                0
            };
            ui.ctx().data_mut(|d| d.insert_temp(drag_id, Some(idx)));
        }
    }
    if resp.dragged() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let drag_idx = ui
                .ctx()
                .data_mut(|d| d.get_temp::<Option<usize>>(drag_id).unwrap_or(None));
            if let Some(idx) = drag_idx {
                if let Some(slot) = pts.get_mut(idx) {
                    *slot = to_norm(pos);
                    changed = true;
                }
            }
        }
    } else if resp.drag_stopped() {
        ui.ctx().data_mut(|d| d.insert_temp(drag_id, None::<usize>));
        if !pts.is_empty() {
            pts.sort_by(|a, b| a[0].total_cmp(&b[0]));
            changed = true;
        }
    } else if resp.secondary_clicked() && pts.len() > 2 {
        if let Some(pos) = resp.interact_pointer_pos() {
            if let Some((i, _)) = pts
                .iter()
                .enumerate()
                .filter(|(i, _)| *i > 0 && *i + 1 < pts.len())
                .filter_map(|(i, p)| {
                    let d = to_screen(p[0], p[1]).distance(pos);
                    (d <= 12.0).then_some((i, d))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
            {
                pts.remove(i);
                changed = true;
            }
        }
    }

    // Curvas dos outros canais editados desenhadas ao fundo (sobreposição RGB)
    for (g_pts, g_col) in ghosts {
        if g_pts.is_empty() {
            continue;
        }
        let mut g_samp = Vec::with_capacity(33);
        for s in 0..=32 {
            let x = s as f32 / 32.0;
            let y = ColorGradeCurves::eval_curve(g_pts, x);
            g_samp.push(to_screen(x, y));
        }
        for w in g_samp.windows(2) {
            painter.line_segment(
                [w[0], w[1]],
                Stroke::new(1.1_f32, g_col.gamma_multiply(0.65)),
            );
        }
    }

    let mut sampled = Vec::with_capacity(33);
    for s in 0..=32 {
        let x = s as f32 / 32.0;
        let y = ColorGradeCurves::eval_curve(pts, x);
        sampled.push(to_screen(x, y));
    }
    for w in sampled.windows(2) {
        painter.line_segment([w[0], w[1]], Stroke::new(1.8_f32, line_col));
    }
    let display_pts = if pts.is_empty() {
        vec![[0.0, 0.0], [0.5, 0.5], [1.0, 1.0]]
    } else {
        pts.clone()
    };
    for pt in display_pts {
        let c = to_screen(pt[0], pt[1]);
        painter.circle_filled(c, 4.0, line_col);
        painter.circle_stroke(c, 4.0, Stroke::new(1.0_f32, theme.text_primary));
    }
    resp.on_hover_text(tr(
        lang,
        "Arraste pontos para ajustar (clique em área vazia para adicionar; botão direito remove)",
    ));
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{palette, ThemeId};

    #[test]
    fn widgets_color_grading_desenham_em_todos_os_temas_e_dimensoes_hostis() {
        let ctx = egui::Context::default();
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                for tid in ThemeId::ALL {
                    let th = palette(tid);
                    let mut v = f32::NAN;
                    let _ = draw_tone_wheel(
                        ui,
                        Language::PtBr,
                        "test_wheel",
                        "Lift",
                        &mut v,
                        -0.5,
                        0.5,
                        0.0,
                        Color32::BLUE,
                        f32::NAN,
                        &th,
                    );
                    let mut temp = f32::INFINITY;
                    let mut tint = f32::NEG_INFINITY;
                    let _ = draw_balance_pad(ui, Language::PtBr, &mut temp, &mut tint, -10.0, &th);

                    let tiny = Rect::from_min_size(pos2(0.0, 0.0), vec2(2.0, 2.0));
                    paint_tone_wheel_art(
                        ui.painter(),
                        tiny,
                        f32::NAN,
                        -0.5,
                        0.5,
                        0.0,
                        Color32::WHITE,
                        &th,
                    );
                    paint_balance_pad_art(ui.painter(), tiny, f32::NAN, f32::INFINITY, &th);
                    let mut cg = ColorGradeCurves {
                        master: vec![[f32::NAN, f32::INFINITY], [0.5, 0.7]],
                        ..Default::default()
                    };
                    let _ = draw_lut_curves_hsl_section(
                        ui,
                        Language::PtBr,
                        ColorGradingSection::All,
                        &mut cg,
                        &th,
                    );
                }
            });
        });
    }

    #[test]
    fn secoes_color_grading_e_anel_cromatico_resistem_a_entradas_hostis() {
        assert_eq!(ColorGradingSection::ALL.len(), 7);
        assert!(ColorGradingSection::All.show_wheels());
        assert!(ColorGradingSection::All.show_rl_wheels());
        assert!(ColorGradingSection::All.show_utilities());
        assert!(ColorGradingSection::All.show_luts());
        assert!(ColorGradingSection::All.show_curves());
        assert!(ColorGradingSection::All.show_hsl());

        assert!(ColorGradingSection::RlWheels.show_rl_wheels());
        assert!(!ColorGradingSection::RlWheels.show_utilities());
        assert!(ColorGradingSection::Utilities.show_utilities());
        assert!(ColorGradingSection::Luts.show_luts());
        assert!(!ColorGradingSection::Luts.show_curves());
        assert!(!ColorGradingSection::Curves.show_wheels());
        assert!(ColorGradingSection::Hsl.show_hsl());

        for sec in ColorGradingSection::ALL {
            assert!(!sec.label_in(Language::PtBr).is_empty());
            assert!(!sec.label_in(Language::En).is_empty());
        }

        // Entradas hostis para hue_to_rgb e lut_display_name não entram em pânico
        let _ = hue_to_rgb(f32::NAN);
        let _ = hue_to_rgb(f32::INFINITY);
        let _ = hue_to_rgb(-3.75);
        assert_eq!(lut_display_name(None, Language::En), "None");
        assert_eq!(
            lut_display_name(Some("builtin:rec709"), Language::En),
            "Camera: Log -> Rec.709"
        );
    }

    #[test]
    fn roda_cromatica_rgb_ida_e_volta_e_entradas_hostis() {
        for (x, y) in [(0.0_f32, 0.0), (0.6, 0.0), (-0.3, 0.5), (0.25, -0.4)] {
            let rgb = wheel_xy_to_rgb(x, y);
            let sum = rgb[0] + rgb[1] + rgb[2];
            assert!(
                sum.abs() < 1e-4,
                "deslocamento cromático deve ter soma zero: {sum}"
            );
            let (rx, ry) = rgb_to_wheel_xy(rgb);
            assert!(
                (rx - x).abs() < 1e-4 && (ry - y).abs() < 1e-4,
                "{x},{y} -> {rx},{ry}"
            );
        }
        // Fora do disco unitário é projetado no limite e entradas hostis nunca entram em pânico
        let clamped = wheel_xy_to_rgb(10.0, -10.0);
        assert!(clamped
            .iter()
            .all(|v| v.is_finite() && (-1.0..=1.0).contains(v)));
        let (hx, hy) = rgb_to_wheel_xy([f32::NAN, f32::INFINITY, f32::NEG_INFINITY]);
        assert!(hx.is_finite() && hy.is_finite());
        let h_rgb = wheel_xy_to_rgb(f32::NAN, f32::INFINITY);
        assert_eq!(h_rgb, [0.0, 0.0, 0.0]);
    }

    #[test]
    fn exportar_cube_lut_65_gera_tabela_valida() {
        let fx = FxInstance::new(FxKind::ColorCorrector);
        let cube = build_cube_lut_65(&fx, Ticks::ZERO, crate::model::FrameRate::FPS_30);
        let mut lines = cube.lines();
        assert!(lines.next().unwrap().starts_with('#'));
        assert_eq!(lines.next().unwrap(), "TITLE \"Neoveg Color Grading\"");
        assert_eq!(lines.next().unwrap(), "LUT_3D_SIZE 65");
        assert_eq!(lines.next().unwrap(), "DOMAIN_MIN 0.0 0.0 0.0");
        assert_eq!(lines.next().unwrap(), "DOMAIN_MAX 1.0 1.0 1.0");
        let data_lines: Vec<&str> = lines.collect();
        assert_eq!(data_lines.len(), 65 * 65 * 65);
        assert_eq!(data_lines[0], "0.000000 0.000000 0.000000");
        assert_eq!(
            data_lines[data_lines.len() - 1],
            "1.000000 1.000000 1.000000"
        );
    }
}
