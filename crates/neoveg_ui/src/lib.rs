//! Interface gráfica do Neoveg (`eframe` + `wgpu` com fallback para `glow`).
//! Mantém layout, semântica, menus e atalhos inspirados no VEGAS Pro,
//! despachando todas as ações pela Tabela Única de Comandos (`neoveg_engine`).

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

pub mod app;
mod capture_panel;
mod color_grading;
mod convert_dialog;
mod crash_report;
pub mod cursors;
mod dialog_window;
mod dialogs;
mod dlg_advanced_save;
mod dlg_audio_tools;
mod dlg_relink;
mod dlg_slideshow;
mod dlg_work_folders;
mod doc_tabs;
mod dock;
mod dock_drop;
mod edit;
mod edit_details;
mod encoder_panel;
mod float_dock;
pub mod fonts;
mod fx_browser;
mod fx_interact;
mod gen_browser;
mod hand;
mod icons;
pub mod integrations_ui;
mod kf_window;
mod large_import;
pub mod layout;
mod pan_crop_geom;
mod pan_crop_window;
mod panels;
mod pip_interact;
mod plugin_manager;
mod preview_overlays;
mod preview_toolbar;
mod project_media;
mod project_notes;
mod render_templates;
mod script_forms;
mod scrollbars;
mod splash;
mod store_panel;
mod surround_panel;
pub mod theme;
mod timeline;
mod track_motion_window;
mod transcript_panel;
mod trimmer_panel;
mod type_ahead;
mod velocity_graph;
mod welcome;

#[cfg(test)]
mod kittest_tests;
#[cfg(all(test, unix))]
mod readme_screenshots;
#[cfg(test)]
mod tests;

pub(crate) use app::{apply_pref_defaults, rgba_to_color_image};
pub use app::{
    App, DndPayload, DockTab, EditLayoutPrefs, FxTarget, LayoutType, PlaybackScrollMode,
    Preferences, PreviewQuality, RenderJob, TimelineMouseScroll, TimelineState,
};
pub use crash_report::run_crash_dialog;
pub use neoveg_engine::{media, model, playback, recovery, render, session, util};

use eframe::egui;
use std::path::PathBuf;

/// Tamanho da janela principal depois da tela de abertura.
pub(crate) const MAIN_WINDOW_SIZE: [f32; 2] = [1480.0, 900.0];
pub(crate) const MAIN_WINDOW_MIN: [f32; 2] = [900.0, 600.0];

/// Com `splash_window`, a janela começa do tamanho da tela de abertura, sem
/// bordas e centralizada: a tela de abertura aparece sozinha e a janela do
/// programa só surge depois de carregar, como no VEGAS Pro.
fn native_options(renderer: eframe::Renderer, splash_window: bool) -> eframe::NativeOptions {
    let viewport = egui::ViewportBuilder::default()
        .with_title("Neoveg")
        // Linux: classe da janela (Wayland `app_id`, X11 `WM_CLASS`) igual ao
        // atalho `neoveg.desktop` criado pelo instalador, para o painel mostrar
        // o ícone e o nome certos
        .with_app_id("neoveg")
        .with_icon(std::sync::Arc::new(crate::splash::window_icon_data()));
    let viewport = if splash_window {
        viewport
            .with_inner_size(crate::splash::SPLASH_WINDOW_SIZE)
            .with_decorations(false)
            .with_resizable(false)
    } else {
        viewport
            .with_inner_size(MAIN_WINDOW_SIZE)
            .with_min_inner_size(MAIN_WINDOW_MIN)
    };
    eframe::NativeOptions {
        renderer,
        viewport,
        centered: true,
        ..Default::default()
    }
}

/// Inicia a janela principal usando `wgpu`; caso não haja adaptador gráfico
/// compatível (§3.6), cai automaticamente para `glow` (OpenGL/software) e
/// exibe aviso na barra de status sem entrar em pânico.
/// Ícone das janelas do Neoveg (desenhado em código), também usado pelo
/// instalador.
pub fn window_icon() -> egui::IconData {
    crate::splash::window_icon_data()
}

/// O ícone do Neoveg com `side` x `side` pixels (de 16 a 1024), para atalhos
/// e menus de aplicativos, que mostram o ícone maior que o da janela.
pub fn app_icon(side: u32) -> egui::IconData {
    crate::splash::icon_data_sized(side)
}

/// O ícone dos arquivos de projeto `.neoveg` com `side` x `side` pixels (16 a 1024).
pub fn project_icon(side: u32) -> egui::IconData {
    crate::splash::project_icon_data_sized(side)
}

pub fn run_gui(
    open: Option<PathBuf>,
    crash_reports: Vec<neoveg_engine::session_marker::CrashReport>,
) -> eframe::Result<()> {
    run_gui_in(open, crash_reports, None, false)
}

struct GuiActiveReset;

impl Drop for GuiActiveReset {
    fn drop(&mut self) {
        util::set_gui_active(false);
    }
}

#[cfg(any(target_os = "linux", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LinuxDisplayBackend {
    Wayland,
    X11,
    None,
}

/// Replica a precedência do `winit` no Linux: Wayland se `WAYLAND_DISPLAY` ou
/// `WAYLAND_SOCKET` estiver preenchida; caso contrário X11 se `DISPLAY` estiver
/// preenchida.
#[cfg(any(target_os = "linux", test))]
fn detect_linux_display_backend(
    wayland_display: Option<&str>,
    wayland_socket: Option<&str>,
    x11_display: Option<&str>,
) -> LinuxDisplayBackend {
    let non_empty = |v: Option<&str>| v.is_some_and(|s| !s.is_empty());
    if non_empty(wayland_display) || non_empty(wayland_socket) {
        LinuxDisplayBackend::Wayland
    } else if non_empty(x11_display) {
        LinuxDisplayBackend::X11
    } else {
        LinuxDisplayBackend::None
    }
}

/// Monta a mensagem recuperável quando falta servidor gráfico ou `libxkbcommon`
/// / `libxkbcommon-x11` no Linux, evitando o pânico interno do `winit` (§0, #230).
#[cfg(any(target_os = "linux", test))]
fn format_linux_display_error(
    backend: LinuxDisplayBackend,
    has_xkb: bool,
    has_xkb_x11: bool,
    lang: neoveg_common::Language,
) -> Option<String> {
    use neoveg_common::tr;
    match backend {
        LinuxDisplayBackend::None => Some(
            tr(
                lang,
                "Nenhum servidor gráfico ativo encontrado (defina DISPLAY para X11 ou WAYLAND_DISPLAY para Wayland).",
            )
            .to_string(),
        ),
        LinuxDisplayBackend::Wayland if !has_xkb => Some(
            tr(
                lang,
                "Biblioteca de teclado libxkbcommon.so.0 não encontrada. Instale-a antes de abrir o Neoveg (Debian/Ubuntu: sudo apt install libxkbcommon0; Fedora: sudo dnf install libxkbcommon; Arch: sudo pacman -S libxkbcommon).",
            )
            .to_string(),
        ),
        LinuxDisplayBackend::X11 if !has_xkb => Some(
            tr(
                lang,
                "Bibliotecas de teclado libxkbcommon.so.0 / libxkbcommon-x11.so.0 não encontradas para X11. Instale-as antes de abrir o Neoveg (Debian/Ubuntu: sudo apt install libxkbcommon0 libxkbcommon-x11-0; Fedora: sudo dnf install libxkbcommon libxkbcommon-x11; Arch: sudo pacman -S libxkbcommon libxkbcommon-x11).",
            )
            .to_string(),
        ),
        LinuxDisplayBackend::X11 if !has_xkb_x11 => Some(
            tr(
                lang,
                "Biblioteca libxkbcommon-x11.so.0 não encontrada (necessária no X11). Instale o pacote libxkbcommon-x11-0 antes de abrir o Neoveg (Debian/Ubuntu: sudo apt install libxkbcommon-x11-0; Fedora: sudo dnf install libxkbcommon-x11; Arch: sudo pacman -S libxkbcommon-x11).",
            )
            .to_string(),
        ),
        LinuxDisplayBackend::Wayland | LinuxDisplayBackend::X11 => None,
    }
}

/// Verifica antes de chamar `eframe::run_native` se as bibliotecas gráficas de
/// teclado exigidas pelo `winit` no Linux estão disponíveis, convertendo a
/// ausência em erro recuperável em vez de pânico (§0, issue #230).
pub fn preflight_gui_environment(lang: neoveg_common::Language) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let wd = std::env::var("WAYLAND_DISPLAY").ok();
        let ws = std::env::var("WAYLAND_SOCKET").ok();
        let xd = std::env::var("DISPLAY").ok();
        let backend = detect_linux_display_backend(wd.as_deref(), ws.as_deref(), xd.as_deref());
        let has_xkb = xkbcommon_dl::xkbcommon_option().is_some();
        let has_xkb_x11 = if backend == LinuxDisplayBackend::X11 {
            xkbcommon_dl::x11::xkbcommon_x11_option().is_some()
        } else {
            true
        };
        if let Some(msg) = format_linux_display_error(backend, has_xkb, has_xkb_x11, lang) {
            return Err(msg);
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = lang;
    Ok(())
}

/// Tenta mostrar uma caixa de diálogo nativa do sistema em falhas antes de a
/// janela principal abrir (melhor esforço, nunca entra em pânico).
pub fn show_startup_error_dialog(title: &str, msg: &str) {
    #[cfg(target_os = "linux")]
    {
        if std::env::var_os("NEOVEG_NO_NATIVE_DIALOG").is_some() {
            return;
        }
        let wd = std::env::var("WAYLAND_DISPLAY").ok();
        let ws = std::env::var("WAYLAND_SOCKET").ok();
        let xd = std::env::var("DISPLAY").ok();
        if detect_linux_display_backend(wd.as_deref(), ws.as_deref(), xd.as_deref())
            == LinuxDisplayBackend::None
        {
            return;
        }
        if std::process::Command::new("zenity")
            .args(["--error", "--title", title, "--text", msg])
            .status()
            .is_ok()
        {
            return;
        }
        let _ = std::process::Command::new("kdialog")
            .args(["--title", title, "--error", msg])
            .status();
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (title, msg);
}

fn startup_error(msg: String) -> eframe::Error {
    eframe::Error::AppCreation(Box::new(std::io::Error::other(msg)))
}

/// Versão de [`run_gui`] com idioma inicial explícito (por exemplo `--lang` na
/// CLI) e `no_logo` (`--nologo`): abre sem a tela de abertura, sem mudar a
/// preferência.
pub fn run_gui_in(
    open: Option<PathBuf>,
    crash_reports: Vec<neoveg_engine::session_marker::CrashReport>,
    initial_lang: Option<neoveg_common::Language>,
    no_logo: bool,
) -> eframe::Result<()> {
    let prefs = Preferences::load_or_default();
    let lang = initial_lang.unwrap_or_else(|| prefs.lang());
    if let Err(msg) = preflight_gui_environment(lang) {
        util::log_error(&msg);
        return Err(startup_error(msg));
    }
    let _gui_reset = GuiActiveReset;
    let open_wgpu = open.clone();
    let crash_wgpu = crash_reports.clone();
    let splash_window = prefs.show_splash && !no_logo;
    match eframe::run_native(
        "Neoveg",
        native_options(eframe::Renderer::Wgpu, splash_window),
        Box::new(move |cc| {
            util::set_gui_active(true);
            let mut app = App::with_context_in(&cc.egui_ctx, open_wgpu.clone(), initial_lang);
            app.set_crash_reports(crash_wgpu.clone());
            app.start_plugin_autoscan(&cc.egui_ctx);
            app.start_extensions_load(&cc.egui_ctx);
            crate::remember_host_window(cc);
            app.set_startup_splash_window(splash_window);
            if no_logo {
                app.dismiss_splash();
            }
            Ok(Box::new(app))
        }),
    ) {
        Ok(()) => Ok(()),
        Err(wgpu_err) => {
            let warn =
                format!("Adaptador WGPU indisponível ({wgpu_err}); iniciando em OpenGL/software");
            util::log_warn(&warn);
            eframe::run_native(
                "Neoveg",
                native_options(eframe::Renderer::Glow, splash_window),
                Box::new(move |cc| {
                    util::set_gui_active(true);
                    let mut app = App::with_context_in(&cc.egui_ctx, open.clone(), initial_lang);
                    app.set_crash_reports(crash_reports.clone());
                    app.start_plugin_autoscan(&cc.egui_ctx);
                    app.start_extensions_load(&cc.egui_ctx);
                    crate::remember_host_window(cc);
                    app.set_startup_splash_window(splash_window);
                    if no_logo {
                        app.dismiss_splash();
                    }
                    let lang = app.lang();
                    app.set_status(neoveg_common::tr(
                        lang,
                        "Modo gráfico alternativo (OpenGL/software): WGPU indisponível",
                    ));
                    Ok(Box::new(app))
                }),
            )
        }
    }
}

/// Informa ao host de extensões a janela principal (HWND no Windows), para as
/// janelas de extensão ficarem presas a ela.
fn remember_host_window(cc: &eframe::CreationContext<'_>) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    if let Ok(h) = cc.window_handle() {
        if let RawWindowHandle::Win32(w) = h.as_raw() {
            neoveg_scripting::set_host_window(w.hwnd.get() as u64);
        }
    }
}

#[cfg(test)]
mod linux_preflight_tests {
    use super::*;
    use neoveg_common::Language;

    #[test]
    fn precedencia_de_servidor_grafico_linux_segue_winit() {
        assert_eq!(
            detect_linux_display_backend(Some("wayland-0"), None, Some(":0")),
            LinuxDisplayBackend::Wayland
        );
        assert_eq!(
            detect_linux_display_backend(None, Some("3"), Some(":0")),
            LinuxDisplayBackend::Wayland
        );
        assert_eq!(
            detect_linux_display_backend(Some(""), Some(""), Some(":99")),
            LinuxDisplayBackend::X11
        );
        assert_eq!(
            detect_linux_display_backend(None, None, Some("")),
            LinuxDisplayBackend::None
        );
        assert_eq!(
            detect_linux_display_backend(None, None, None),
            LinuxDisplayBackend::None
        );
    }

    #[test]
    fn erro_recuperavel_para_xkbcommon_x11_ausente_no_x11_e_ok_no_wayland() {
        let err_x11 =
            format_linux_display_error(LinuxDisplayBackend::X11, true, false, Language::PtBr)
                .expect("X11 sem libxkbcommon-x11 deve falhar com erro recuperável");
        assert!(err_x11.contains("libxkbcommon-x11-0"));
        assert!(err_x11.contains("libxkbcommon-x11.so.0"));

        assert!(
            format_linux_display_error(LinuxDisplayBackend::Wayland, true, false, Language::PtBr)
                .is_none(),
            "Wayland não precisa de libxkbcommon-x11"
        );
        assert!(
            format_linux_display_error(LinuxDisplayBackend::Wayland, false, false, Language::PtBr)
                .is_some(),
            "Wayland sem libxkbcommon deve retornar erro"
        );
        assert!(
            format_linux_display_error(LinuxDisplayBackend::None, true, true, Language::PtBr)
                .is_some(),
            "Sem DISPLAY/WAYLAND_DISPLAY deve retornar erro"
        );
        assert!(
            format_linux_display_error(LinuxDisplayBackend::X11, true, true, Language::PtBr)
                .is_none()
        );
    }
}
