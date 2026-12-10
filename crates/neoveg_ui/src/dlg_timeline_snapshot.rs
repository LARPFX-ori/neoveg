//! Janela e botão de captura (*print*) em alta resolução da timeline.
//!
//! Permite capturar:
//! - a visão atual da timeline,
//! - o projeto inteiro (sequência ativa),
//! - todas as sequências em lote (um PNG por sequência), ou
//! - a região de loop selecionada.
//!
//! Inclui ajuste de zoom antes da captura, seleção de faixas de vídeo/áudio e
//! exportação PNG na melhor resolução (até 4× / 8K).

use crate::app::App;
use crate::theme::ThemeColors;
use eframe::egui;
use neoveg_common::{tr, tr_args, Ticks};
use neoveg_engine::timeline_snapshot::{
    export_timeline_snapshots, preview_plan, SnapshotPalette, TimelineSnapshotOptions,
    TimelineSnapshotQuality, TimelineSnapshotScope, TimelineSnapshotZoom,
};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum ZoomChoice {
    #[default]
    AutoFit,
    CurrentTimeline,
    Custom,
}

pub struct TimelineSnapshotUiState {
    pub open: bool,
    pub scope: TimelineSnapshotScope,
    zoom_choice: ZoomChoice,
    pub custom_px_per_sec: f32,
    pub quality: TimelineSnapshotQuality,
    pub show_video_tracks: bool,
    pub show_audio_tracks: bool,
    pub show_headers: bool,
    pub show_ruler_and_markers: bool,
    pub show_video_thumbnails: bool,
    pub show_fades_and_crossfades: bool,
    pub output_path: String,
    pub last_message: Option<String>,
    pub last_error: Option<String>,
}

impl Default for TimelineSnapshotUiState {
    fn default() -> Self {
        Self {
            open: false,
            scope: TimelineSnapshotScope::EntireProject,
            zoom_choice: ZoomChoice::AutoFit,
            custom_px_per_sec: 120.0,
            quality: TimelineSnapshotQuality::Best4x,
            show_video_tracks: true,
            show_audio_tracks: true,
            show_headers: true,
            show_ruler_and_markers: true,
            show_video_thumbnails: true,
            show_fades_and_crossfades: true,
            output_path: String::new(),
            last_message: None,
            last_error: None,
        }
    }
}

fn c32(c: egui::Color32) -> [u8; 4] {
    [c.r(), c.g(), c.b(), c.a()]
}

fn palette_from_theme(t: &ThemeColors) -> SnapshotPalette {
    SnapshotPalette {
        bg: c32(t.tl_bg),
        header_bg: c32(t.tl_header_bg),
        ruler_bg: c32(t.tl_ruler_bg),
        lane_even: c32(t.tl_lane_even),
        lane_odd: c32(t.tl_lane_odd),
        grid_line: c32(t.tl_grid_line),
        border: c32(t.border),
        text_primary: c32(t.text_primary),
        text_muted: c32(t.text_muted),
        marker: c32(t.tl_marker),
        region: c32(t.tl_region),
        loop_band: c32(t.tl_sel_band),
        playhead: c32(t.tl_playhead_edit),
        fade: c32(t.tl_fade),
        crossfade: c32(t.tl_crossfade),
    }
}

fn default_output_for_scope(app: &App, scope: TimelineSnapshotScope) -> String {
    let base_dir = app
        .path
        .as_deref()
        .and_then(|p| p.parent())
        .filter(|p| !p.as_os_str().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| app.explorer_dir.clone());
    match scope {
        TimelineSnapshotScope::AllSequences => base_dir
            .join("prints_sequencias")
            .to_string_lossy()
            .to_string(),
        TimelineSnapshotScope::LoopRegion => base_dir
            .join("timeline_loop.png")
            .to_string_lossy()
            .to_string(),
        TimelineSnapshotScope::VisibleRange => base_dir
            .join("timeline_visivel.png")
            .to_string_lossy()
            .to_string(),
        TimelineSnapshotScope::EntireProject => base_dir
            .join("timeline_projeto.png")
            .to_string_lossy()
            .to_string(),
    }
}

/// Abre a janela de captura da timeline com o zoom atual sincronizado.
pub fn open_timeline_snapshot_dialog(app: &mut App) {
    let st = &mut app.dlg.timeline_snapshot;
    st.custom_px_per_sec = app.tl.px_per_sec.clamp(2.0, 2000.0);
    st.last_error = None;
    st.last_message = None;
    if st.output_path.trim().is_empty() {
        let scope = st.scope;
        app.dlg.timeline_snapshot.output_path = default_output_for_scope(app, scope);
    }
    app.dlg.timeline_snapshot.open = true;
}

fn build_options(app: &App, screen_w: f32) -> TimelineSnapshotOptions {
    let st = &app.dlg.timeline_snapshot;
    let pps = app.tl.px_per_sec.max(1.0);
    let visible_w = (screen_w - 220.0).max(320.0);
    let visible_secs = f64::from(visible_w / pps).max(1.0);
    let visible_start = app.tl.scroll_x.max(Ticks::ZERO);
    let visible_end = visible_start + Ticks::from_secs_f64_clamped(visible_secs);
    let zoom = match st.zoom_choice {
        ZoomChoice::AutoFit => TimelineSnapshotZoom::AutoFit,
        ZoomChoice::CurrentTimeline => TimelineSnapshotZoom::CurrentTimeline,
        ZoomChoice::Custom => TimelineSnapshotZoom::CustomPxPerSec(st.custom_px_per_sec),
    };
    TimelineSnapshotOptions {
        scope: st.scope,
        zoom,
        quality: st.quality,
        show_video_tracks: st.show_video_tracks,
        show_audio_tracks: st.show_audio_tracks,
        show_headers: st.show_headers,
        show_ruler_and_markers: st.show_ruler_and_markers,
        show_video_thumbnails: st.show_video_thumbnails,
        show_fades_and_crossfades: st.show_fades_and_crossfades,
        visible_start,
        visible_end,
        current_px_per_sec: app.tl.px_per_sec,
        cursor: app.cursor,
        time_format: app.opts.time_format,
        palette: palette_from_theme(&app.theme),
    }
}

/// Exibe a janela de configuração e exportação da captura da timeline.
pub fn show_timeline_snapshot_window(app: &mut App, ctx: &egui::Context) {
    if !app.dlg.timeline_snapshot.open {
        return;
    }
    let lang = app.lang();
    let has_loop = app
        .project
        .loop_region
        .is_some_and(|(a, b)| a.max(b) > a.min(b));
    let total_sequences = 1 + app.project.sequences.len();
    let screen_w = ctx.screen_rect().width().max(800.0);
    let theme = app.theme.clone();

    let mut open = true;
    let mut close_now = false;
    let mut do_capture = false;
    let mut browse_output = false;
    let mut apply_zoom_to_timeline: Option<f32> = None;
    let mut reset_path_for_scope: Option<TimelineSnapshotScope> = None;

    // Se o usuário tinha LoopRegion selecionado mas removeu o loop, volta ao projeto inteiro.
    if app.dlg.timeline_snapshot.scope == TimelineSnapshotScope::LoopRegion && !has_loop {
        app.dlg.timeline_snapshot.scope = TimelineSnapshotScope::EntireProject;
    }

    let plan = {
        let opts = build_options(app, screen_w);
        preview_plan(&app.project, &opts)
    };
    let start_fmt = app.fmt_time(plan.start);
    let end_fmt = app.fmt_time(plan.end);
    let current_tl_pps = app.tl.px_per_sec;

    crate::dialog_window::DialogWindow::new(tr(lang, "Capturar imagem da timeline"))
        .id(egui::Id::new("timeline_snapshot_win"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(500.0)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.screen_rect().center())
        .show(ctx, |ui| {
            let st = &mut app.dlg.timeline_snapshot;
            let prev_scope = st.scope;

            ui.strong(tr(lang, "O que capturar"));
            ui.radio_value(
                &mut st.scope,
                TimelineSnapshotScope::VisibleRange,
                tr(lang, "Visão atual da timeline"),
            );
            ui.radio_value(
                &mut st.scope,
                TimelineSnapshotScope::EntireProject,
                tr(lang, "Projeto inteiro (sequência ativa)"),
            );
            let seq_lbl = tr_args(
                lang,
                "Todas as sequências ({n} arquivos PNG)",
                &[("n", &total_sequences)],
            );
            ui.radio_value(&mut st.scope, TimelineSnapshotScope::AllSequences, seq_lbl);
            ui.add_enabled(
                has_loop,
                egui::RadioButton::new(
                    st.scope == TimelineSnapshotScope::LoopRegion,
                    tr(lang, "Região de loop selecionada"),
                ),
            )
            .on_disabled_hover_text(tr(
                lang,
                "Selecione uma região de loop na timeline para habilitar esta opção",
            ))
            .clicked()
            .then(|| {
                st.scope = TimelineSnapshotScope::LoopRegion;
            });

            if st.scope != prev_scope {
                reset_path_for_scope = Some(st.scope);
            }

            ui.separator();
            ui.strong(tr(lang, "Zoom antes de capturar"));
            ui.horizontal_wrapped(|ui| {
                ui.radio_value(
                    &mut st.zoom_choice,
                    ZoomChoice::AutoFit,
                    tr(lang, "Auto-ajustar ao escopo"),
                );
                ui.radio_value(
                    &mut st.zoom_choice,
                    ZoomChoice::CurrentTimeline,
                    tr(lang, "Zoom atual da timeline"),
                );
                ui.radio_value(
                    &mut st.zoom_choice,
                    ZoomChoice::Custom,
                    tr(lang, "Zoom personalizado"),
                );
            });
            ui.horizontal(|ui| {
                ui.label(tr(lang, "Zoom (px/s):"));
                let mut log_z = st.custom_px_per_sec.clamp(2.0, 2000.0).ln();
                if ui
                    .add(
                        egui::Slider::new(&mut log_z, 2.0_f32.ln()..=2000.0_f32.ln())
                            .custom_formatter(|v, _| format!("{:.0}", v.exp())),
                    )
                    .changed()
                {
                    st.custom_px_per_sec = log_z.exp().clamp(2.0, 2000.0);
                    st.zoom_choice = ZoomChoice::Custom;
                }
                if ui
                    .small_button(tr(lang, "Aplicar na timeline"))
                    .on_hover_text(tr(
                        lang,
                        "Ajusta imediatamente o zoom horizontal da timeline antes de capturar",
                    ))
                    .clicked()
                {
                    apply_zoom_to_timeline = Some(st.custom_px_per_sec);
                }
            });
            ui.label(
                egui::RichText::new(tr_args(
                    lang,
                    "Zoom atual na timeline: {pps} px/s",
                    &[("pps", &format!("{:.0}", current_tl_pps))],
                ))
                .small()
                .color(theme.text_muted),
            );

            ui.separator();
            ui.strong(tr(lang, "Faixas e detalhes visíveis"));
            ui.columns(2, |cols| {
                cols[0].checkbox(
                    &mut st.show_video_tracks,
                    tr(lang, "Mostrar faixas de vídeo"),
                );
                cols[0].checkbox(
                    &mut st.show_audio_tracks,
                    tr(lang, "Mostrar faixas de áudio"),
                );
                cols[0].checkbox(
                    &mut st.show_headers,
                    tr(lang, "Mostrar cabeçalhos de trilha"),
                );
                cols[1].checkbox(
                    &mut st.show_ruler_and_markers,
                    tr(lang, "Mostrar régua, marcadores e regiões"),
                );
                cols[1].checkbox(
                    &mut st.show_video_thumbnails,
                    tr(lang, "Mostrar miniaturas de vídeo"),
                );
                cols[1].checkbox(
                    &mut st.show_fades_and_crossfades,
                    tr(lang, "Mostrar fades e crossfades"),
                );
            });

            ui.separator();
            ui.horizontal(|ui| {
                ui.strong(tr(lang, "Resolução:"));
                let quality_label = |q: TimelineSnapshotQuality| match q {
                    TimelineSnapshotQuality::Standard1x => tr(lang, "1× Padrão (1920 px)"),
                    TimelineSnapshotQuality::High2x => tr(lang, "2× Alta / 4K (3840 px)"),
                    TimelineSnapshotQuality::Ultra3x => tr(lang, "3× Ultra / 6K (5760 px)"),
                    TimelineSnapshotQuality::Best4x => {
                        tr(lang, "4× Melhor resolução / 8K (7680 px)")
                    }
                };
                egui::ComboBox::from_id_salt("tl_snap_quality")
                    .selected_text(quality_label(st.quality))
                    .show_ui(ui, |ui| {
                        for q in TimelineSnapshotQuality::ALL {
                            ui.selectable_value(&mut st.quality, q, quality_label(q));
                        }
                    });
            });

            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(tr_args(
                    lang,
                    "Prévia da saída: {w}×{h} px  •  {tracks} faixa(s)  •  {start} → {end}",
                    &[
                        ("w", &plan.width_px),
                        ("h", &plan.height_px),
                        ("tracks", &plan.visible_tracks),
                        ("start", &start_fmt),
                        ("end", &end_fmt),
                    ],
                ))
                .small()
                .color(theme.accent),
            );

            ui.separator();
            let path_lbl = if st.scope == TimelineSnapshotScope::AllSequences {
                tr(lang, "Pasta de destino:")
            } else {
                tr(lang, "Arquivo PNG:")
            };
            ui.horizontal(|ui| {
                ui.label(path_lbl);
                ui.add(egui::TextEdit::singleline(&mut st.output_path).desired_width(270.0));
                if ui.button(tr(lang, "Escolher...")).clicked() {
                    browse_output = true;
                }
            });

            if !st.show_video_tracks && !st.show_audio_tracks {
                ui.colored_label(
                    theme.offline_fg,
                    tr(lang, "Ative ao menos faixas de vídeo ou faixas de áudio."),
                );
            }
            if let Some(err) = &st.last_error {
                ui.colored_label(theme.offline_fg, err);
            } else if let Some(msg) = &st.last_message {
                ui.colored_label(theme.accent, msg);
            }

            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(tr(lang, "Fechar")).clicked() {
                    close_now = true;
                }
                let can_run = (st.show_video_tracks || st.show_audio_tracks)
                    && !st.output_path.trim().is_empty();
                if ui
                    .add_enabled(
                        can_run,
                        egui::Button::new(egui::RichText::new(tr(lang, "Capturar agora")).strong()),
                    )
                    .clicked()
                {
                    do_capture = true;
                }
            });
        });

    if let Some(new_scope) = reset_path_for_scope {
        app.dlg.timeline_snapshot.output_path = default_output_for_scope(app, new_scope);
    }
    if let Some(pps) = apply_zoom_to_timeline {
        app.tl.px_per_sec = crate::timeline::TimelineState::clamp_pps(pps);
    }
    if browse_output {
        if app.dlg.timeline_snapshot.scope == TimelineSnapshotScope::AllSequences {
            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                app.dlg.timeline_snapshot.output_path = dir.to_string_lossy().to_string();
            }
        } else if let Some(file) = rfd::FileDialog::new()
            .add_filter("PNG", &["png"])
            .set_file_name("timeline_print.png")
            .save_file()
        {
            app.dlg.timeline_snapshot.output_path = file.to_string_lossy().to_string();
        }
    }
    if do_capture {
        let opts = build_options(app, screen_w);
        let target = PathBuf::from(app.dlg.timeline_snapshot.output_path.trim());
        match export_timeline_snapshots(&app.project, Some(&app.media), &opts, &target) {
            Ok(paths) => {
                let summary = if paths.len() == 1 {
                    let p_str = paths
                        .first()
                        .map(|p| p.to_string_lossy().to_string())
                        .unwrap_or_default();
                    tr_args(lang, "Captura salva em: {path}", &[("path", &p_str)])
                } else {
                    let count = paths.len();
                    tr_args(
                        lang,
                        "{n} capturas de sequências salvas com sucesso.",
                        &[("n", &count)],
                    )
                };
                app.dlg.timeline_snapshot.last_error = None;
                app.dlg.timeline_snapshot.last_message = Some(summary.clone());
                app.set_status(summary);
            }
            Err(e) => {
                let err_s = e.to_string();
                app.dlg.timeline_snapshot.last_error = Some(err_s.clone());
                app.dlg.timeline_snapshot.last_message = None;
                app.set_status(err_s);
            }
        }
    }
    if !open || close_now {
        app.dlg.timeline_snapshot.open = false;
    }
}
