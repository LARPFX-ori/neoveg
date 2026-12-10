//! Diálogo de verificação e atualização do Neoveg.
//!
//! Ao abrir o programa (quando `prefs.check_updates_on_startup` está ativo),
//! consulta a última release em segundo plano sob `catch_unwind` (§0.6). Se
//! existir uma versão mais nova (e não ignorada), abre automaticamente uma
//! janela perguntando ao usuário se deseja atualizar agora.

use crate::app::App;
use eframe::egui;
use neoveg_common::{tr, tr_args};
use neoveg_engine::updater::{
    check_for_updates, download_and_verify_installer, launch_installer, UpdateCheckResult,
    UpdateInfo, CURRENT_VERSION, RELEASES_PAGE_URL,
};
use std::path::PathBuf;
use std::sync::mpsc;

type CheckMsg = (bool, Result<UpdateCheckResult, String>);
type DownloadMsg = Result<(String, PathBuf), String>;

#[derive(Default)]
pub enum UpdateUiPhase {
    #[default]
    Idle,
    Checking,
    UpToDate {
        current: String,
        latest: String,
    },
    Available(Box<UpdateInfo>),
    Downloading(Box<UpdateInfo>),
    Launched {
        version: String,
        path: PathBuf,
    },
    Error(String),
}

#[derive(Default)]
pub struct UpdaterUiState {
    pub open: bool,
    pub phase: UpdateUiPhase,
    check_rx: Option<mpsc::Receiver<CheckMsg>>,
    download_rx: Option<mpsc::Receiver<DownloadMsg>>,
}

/// Inicia a verificação da última release em segundo plano (sem travar a UI).
///
/// Quando `silent_startup` é `true`, erros de rede ou versão já atualizada
/// permanecem silenciosos; havendo versão mais nova (não ignorada), a janela
/// perguntando se o usuário deseja atualizar abre automaticamente.
pub fn start_update_check(app: &mut App, silent_startup: bool, ctx: Option<egui::Context>) {
    if app.dlg.updater.check_rx.is_some() || app.dlg.updater.download_rx.is_some() {
        if !silent_startup {
            app.dlg.updater.open = true;
        }
        return;
    }
    if !silent_startup {
        app.dlg.updater.open = true;
        app.dlg.updater.phase = UpdateUiPhase::Checking;
    }
    let (tx, rx) = mpsc::channel();
    app.dlg.updater.check_rx = Some(rx);
    let _ = std::thread::Builder::new()
        .name("neoveg-update-check".into())
        .spawn(move || {
            let res = std::panic::catch_unwind(|| {
                check_for_updates(CURRENT_VERSION).map_err(|e| e.to_string())
            })
            .unwrap_or_else(|_| Err("erro interno ao verificar atualizações".into()));
            let _ = tx.send((silent_startup, res));
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
}

fn start_download_and_install(app: &mut App, info: UpdateInfo, ctx: egui::Context) {
    if app.dlg.updater.download_rx.is_some() {
        return;
    }
    app.dlg.updater.phase = UpdateUiPhase::Downloading(Box::new(info.clone()));
    let (tx, rx) = mpsc::channel();
    app.dlg.updater.download_rx = Some(rx);
    let _ = std::thread::Builder::new()
        .name("neoveg-update-download".into())
        .spawn(move || {
            let version = info.version.clone();
            let res = std::panic::catch_unwind(|| {
                download_and_verify_installer(&info)
                    .map(|p| (version, p))
                    .map_err(|e| e.to_string())
            })
            .unwrap_or_else(|_| Err("erro interno ao baixar atualização".into()));
            let _ = tx.send(res);
            ctx.request_repaint();
        });
}

/// Processa uma resposta de verificação de atualização recebida do worker (ou teste).
pub(crate) fn apply_check_result(
    app: &mut App,
    silent_startup: bool,
    res: Result<UpdateCheckResult, String>,
) {
    match res {
        Ok(UpdateCheckResult::Available(info)) => {
            if silent_startup && app.prefs.ignored_update_version == info.version {
                return;
            }
            app.dlg.updater.phase = UpdateUiPhase::Available(info);
            app.dlg.updater.open = true;
        }
        Ok(UpdateCheckResult::UpToDate { current, latest }) => {
            if !silent_startup {
                app.dlg.updater.phase = UpdateUiPhase::UpToDate { current, latest };
                app.dlg.updater.open = true;
            }
        }
        Err(msg) => {
            if !silent_startup {
                app.dlg.updater.phase = UpdateUiPhase::Error(msg);
                app.dlg.updater.open = true;
            }
        }
    }
}

fn poll_workers(app: &mut App) {
    if let Some(rx) = &app.dlg.updater.check_rx {
        match rx.try_recv() {
            Ok((silent, res)) => {
                app.dlg.updater.check_rx = None;
                apply_check_result(app, silent, res);
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                app.dlg.updater.check_rx = None;
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }

    if let Some(rx) = &app.dlg.updater.download_rx {
        match rx.try_recv() {
            Ok(res) => {
                app.dlg.updater.download_rx = None;
                match res {
                    Ok((version, path)) => match launch_installer(&path) {
                        Ok(()) => {
                            app.dlg.updater.phase = UpdateUiPhase::Launched { version, path };
                            app.dlg.updater.open = true;
                        }
                        Err(e) => {
                            app.dlg.updater.phase = UpdateUiPhase::Error(e.to_string());
                        }
                    },
                    Err(e) => {
                        app.dlg.updater.phase = UpdateUiPhase::Error(e);
                    }
                }
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                app.dlg.updater.download_rx = None;
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }
}

/// Atualiza o estado dos workers em segundo plano e desenha a janela de atualização.
pub fn poll_and_show_update_window(app: &mut App, ctx: &egui::Context) {
    poll_workers(app);
    if !app.dlg.updater.open {
        return;
    }

    let lang = app.lang();
    let mut open = true;
    let mut start_download: Option<UpdateInfo> = None;
    let mut open_browser_url: Option<String> = None;
    let mut ignore_version: Option<String> = None;
    let mut retry_check = false;
    let mut close_now = false;
    let dirty = app.dirty;
    let theme = app.theme.clone();

    crate::dialog_window::DialogWindow::new(tr(lang, "Atualização do Neoveg"))
        .id(egui::Id::new("neoveg_update_win"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(470.0)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.screen_rect().center())
        .show(ctx, |ui| match &app.dlg.updater.phase {
            UpdateUiPhase::Idle | UpdateUiPhase::Checking => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(tr(lang, "Verificando se há uma nova versão do Neoveg..."));
                });
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(tr(lang, "Fechar")).clicked() {
                        close_now = true;
                    }
                });
            }
            UpdateUiPhase::UpToDate { current, latest } => {
                ui.strong(tr(lang, "O Neoveg já está atualizado."));
                ui.add_space(4.0);
                ui.label(tr_args(
                    lang,
                    "Versão instalada: v{current} (mais recente publicada: v{latest}).",
                    &[("current", current), ("latest", latest)],
                ));
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(tr(lang, "OK")).clicked() {
                        close_now = true;
                    }
                    if ui.button(tr(lang, "Abrir página de releases")).clicked() {
                        open_browser_url = Some(RELEASES_PAGE_URL.to_string());
                    }
                });
            }
            UpdateUiPhase::Available(info) => {
                ui.strong(tr(
                    lang,
                    "Uma nova versão do Neoveg está disponível. Deseja atualizar agora?",
                ));
                ui.add_space(4.0);
                ui.label(tr_args(
                    lang,
                    "Versão atual: v{current}  →  Nova versão: v{new}",
                    &[("current", &CURRENT_VERSION), ("new", &info.version)],
                ));
                if !info.notes.is_empty() {
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new(tr(lang, "Novidades desta versão:"))
                            .small()
                            .color(theme.text_muted),
                    );
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("update_notes_scroll")
                            .auto_shrink([false, true])
                            .max_height(180.0)
                            .show(ui, |ui| {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&info.notes).small(),
                                    )
                                    .wrap(),
                                );
                            });
                    });
                }
                if dirty {
                    ui.add_space(6.0);
                    ui.colored_label(
                        theme.offline_fg,
                        tr(
                            lang,
                            "Atenção: há alterações não salvas no projeto atual. Salve antes de concluir a instalação.",
                        ),
                    );
                }
                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    if info.can_auto_install()
                        && ui
                            .button(egui::RichText::new(tr(lang, "Atualizar agora")).strong())
                            .clicked()
                    {
                        start_download = Some((**info).clone());
                    }
                    if ui.button(tr(lang, "Abrir página de download")).clicked() {
                        open_browser_url = Some(info.html_url.clone());
                    }
                    if ui.button(tr(lang, "Lembrar depois")).clicked() {
                        close_now = true;
                    }
                    if ui.button(tr(lang, "Ignorar esta versão")).clicked() {
                        ignore_version = Some(info.version.clone());
                        close_now = true;
                    }
                });
            }
            UpdateUiPhase::Downloading(info) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.strong(tr_args(
                        lang,
                        "Baixando e verificando Neoveg v{ver} (SHA-256)...",
                        &[("ver", &info.version)],
                    ));
                });
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(tr(
                        lang,
                        "O instalador será aberto automaticamente após a conferência de integridade.",
                    ))
                    .small()
                    .color(theme.text_muted),
                );
            }
            UpdateUiPhase::Launched { version, path } => {
                ui.strong(tr_args(
                    lang,
                    "Instalador do Neoveg v{ver} iniciado.",
                    &[("ver", version)],
                ));
                ui.add_space(4.0);
                ui.label(tr(
                    lang,
                    "O arquivo foi verificado com SHA-256. Feche o Neoveg durante a instalação para substituir os arquivos com segurança.",
                ));
                ui.label(
                    egui::RichText::new(path.to_string_lossy().to_string())
                        .small()
                        .color(theme.text_muted),
                );
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(tr(lang, "Fechar")).clicked() {
                        close_now = true;
                    }
                });
            }
            UpdateUiPhase::Error(err) => {
                ui.strong(tr(lang, "Não foi possível verificar ou baixar a atualização."));
                ui.add_space(4.0);
                ui.colored_label(theme.offline_fg, err);
                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    if ui.button(tr(lang, "Tentar novamente")).clicked() {
                        retry_check = true;
                    }
                    if ui.button(tr(lang, "Abrir página de releases")).clicked() {
                        open_browser_url = Some(RELEASES_PAGE_URL.to_string());
                    }
                    if ui.button(tr(lang, "Fechar")).clicked() {
                        close_now = true;
                    }
                });
            }
        });

    if let Some(info) = start_download {
        start_download_and_install(app, info, ctx.clone());
    }
    if let Some(url) = open_browser_url {
        if let Err(e) = crate::store_panel::open_url(&url) {
            app.set_status(e);
        }
    }
    if let Some(ver) = ignore_version {
        app.prefs.ignored_update_version = ver;
        let _ = app.prefs.save();
    }
    if retry_check {
        start_update_check(app, false, Some(ctx.clone()));
    }
    if !open || close_now {
        app.dlg.updater.open = false;
    }
}
