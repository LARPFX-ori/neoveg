//! Notificação visual no canto da tela (*toast*) e notificação push nativa do
//! sistema operacional ao concluir renderizações de vídeo ou filas do Encoder.

use crate::theme::ThemeColors;
use eframe::egui;
use egui::{pos2, vec2, Align2, Color32, CornerRadius, Order, Stroke};
use neoveg_common::{tr, Language};
use std::path::PathBuf;
use std::time::Instant;

/// Duração padrão do cartão flutuante no canto inferior direito antes de sumir.
const TOAST_DURATION_SECS: f32 = 8.0;
const TOAST_MAX_TEXT_CHARS: usize = 220;

/// Estado do cartão de notificação push exibido no canto da tela do Neoveg.
#[derive(Clone, Debug)]
pub struct RenderToast {
    pub title: String,
    pub body: String,
    pub output_path: Option<PathBuf>,
    pub is_error: bool,
    pub shown_at: Instant,
    pub duration_secs: f32,
}

/// Ação disparada pelos botões do cartão de notificação.
pub enum ToastAction {
    None,
    OpenFile(PathBuf),
    OpenFolder(PathBuf),
}

impl RenderToast {
    pub fn new(
        title: impl Into<String>,
        body: impl Into<String>,
        output_path: Option<PathBuf>,
        is_error: bool,
    ) -> Self {
        Self {
            title: sanitize_notif_text(&title.into(), 96),
            body: sanitize_notif_text(&body.into(), TOAST_MAX_TEXT_CHARS),
            output_path,
            is_error,
            shown_at: Instant::now(),
            duration_secs: TOAST_DURATION_SECS,
        }
    }

    pub fn elapsed_secs(&self) -> f32 {
        self.shown_at.elapsed().as_secs_f32()
    }

    pub fn is_expired(&self) -> bool {
        self.elapsed_secs() >= self.duration_secs
    }
}

/// Remove caracteres de controle e limita comprimento para exibição e envio ao SO (§0.4).
pub fn sanitize_notif_text(raw: &str, max_chars: usize) -> String {
    raw.chars()
        .filter(|&c| !c.is_control() || c == ' ')
        .take(max_chars.max(1))
        .collect::<String>()
        .trim()
        .to_string()
}

/// Dispara uma notificação push nativa no canto da tela do sistema operacional
/// em uma thread isolada de segundo plano (nunca trava nem bloqueia a UI).
pub fn send_desktop_push_notification(title: &str, body: &str) {
    let title = sanitize_notif_text(title, 96);
    let body = sanitize_notif_text(body, TOAST_MAX_TEXT_CHARS);
    if title.is_empty() && body.is_empty() {
        return;
    }
    let _ = crate::util::spawn("render-push-notif", move || {
        send_desktop_push_blocking(&title, &body);
    });
}

#[cfg(target_os = "windows")]
fn send_desktop_push_blocking(title: &str, body: &str) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    // Os textos são passados apenas por variáveis de ambiente e escapados via XML
    // para evitar qualquer injeção por nomes de arquivo com aspas ou símbolos (§0.4).
    let ps_script = r#"
$ErrorActionPreference = 'Stop'
$t = $env:NEOVEG_NOTIF_TITLE
$b = $env:NEOVEG_NOTIF_BODY
try {
    [Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
    [Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null
    $et = [System.Security.SecurityElement]::Escape($t)
    $eb = [System.Security.SecurityElement]::Escape($b)
    $xml = "<toast><visual><binding template='ToastGeneric'><text>$et</text><text>$eb</text></binding></visual><audio silent='true'/></toast>"
    $doc = New-Object Windows.Data.Xml.Dom.XmlDocument
    $doc.LoadXml($xml)
    $toast = New-Object Windows.UI.Notifications.ToastNotification $doc
    $appId = '{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe'
    [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($appId).Show($toast)
} catch {
    Add-Type -AssemblyName System.Windows.Forms
    Add-Type -AssemblyName System.Drawing
    $ni = New-Object System.Windows.Forms.NotifyIcon
    $ni.Icon = [System.Drawing.SystemIcons]::Information
    $ni.Visible = $true
    $ni.ShowBalloonTip(5000, $t, $b, [System.Windows.Forms.ToolTipIcon]::Info)
    Start-Sleep -Milliseconds 5500
    $ni.Dispose()
}
"#;
    let _ = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            ps_script,
        ])
        .env("NEOVEG_NOTIF_TITLE", title)
        .env("NEOVEG_NOTIF_BODY", body)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

#[cfg(target_os = "macos")]
fn send_desktop_push_blocking(title: &str, body: &str) {
    let script = r#"
on run
    set t to system attribute "NEOVEG_NOTIF_TITLE"
    set b to system attribute "NEOVEG_NOTIF_BODY"
    display notification b with title t
end run
"#;
    let _ = std::process::Command::new("osascript")
        .args(["-e", script])
        .env("NEOVEG_NOTIF_TITLE", title)
        .env("NEOVEG_NOTIF_BODY", body)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

#[cfg(all(unix, not(target_os = "macos")))]
fn send_desktop_push_blocking(title: &str, body: &str) {
    let _ = std::process::Command::new("notify-send")
        .args(["--app-name=Neoveg", "--urgency=normal", "--", title, body])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

#[cfg(not(any(target_os = "windows", unix)))]
fn send_desktop_push_blocking(_title: &str, _body: &str) {}

/// Desenha o cartão flutuante de notificação push no canto inferior direito da janela.
pub fn draw_corner_toast(
    ctx: &egui::Context,
    slot: &mut Option<RenderToast>,
    theme: &ThemeColors,
    lang: Language,
) -> ToastAction {
    let Some(toast) = slot.as_ref() else {
        return ToastAction::None;
    };
    if toast.is_expired() {
        *slot = None;
        return ToastAction::None;
    }
    let elapsed = toast.elapsed_secs();

    // Animação suave de entrada lateral (0..0.24s) e saída (últimos 0.35s)
    let slide = (elapsed / 0.24).clamp(0.0, 1.0);
    let ease_out = 1.0 - (1.0 - slide).powi(3);
    let remaining = (toast.duration_secs - elapsed).max(0.0);
    let fade = (remaining / 0.35).clamp(0.0, 1.0);
    let offset_x = -16.0 + (1.0 - ease_out) * 340.0;

    let accent = if toast.is_error {
        Color32::from_rgb(220, 74, 74)
    } else {
        Color32::from_rgb(66, 196, 114)
    };
    let bg = theme.panel_fill.gamma_multiply(0.95).linear_multiply(fade);
    let border = accent.gamma_multiply(0.85 * fade);
    let fg = theme.text_primary.linear_multiply(fade);
    let muted = theme.text_muted.linear_multiply(fade);

    let title = toast.title.clone();
    let body = toast.body.clone();
    let output_path = toast.output_path.clone();
    let is_error = toast.is_error;
    let progress = (remaining / toast.duration_secs.max(0.1)).clamp(0.0, 1.0);

    let mut dismiss = false;
    let mut action = ToastAction::None;

    let area_resp = egui::Area::new(egui::Id::new("neoveg_render_push_toast"))
        .order(Order::Foreground)
        .anchor(Align2::RIGHT_BOTTOM, vec2(offset_x, -34.0))
        .interactable(true)
        .show(ctx, |ui| {
            let frame = egui::Frame::new()
                .fill(bg)
                .stroke(Stroke::new(1.25_f32, border))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(egui::Margin::symmetric(12, 10))
                .shadow(egui::Shadow {
                    offset: [0, 4],
                    blur: 14,
                    spread: 0,
                    color: Color32::from_black_alpha((120.0 * fade) as u8),
                });
            let inner = frame.show(ui, |ui| {
                ui.set_width(320.0);
                ui.horizontal(|ui| {
                    let badge = if is_error { "!" } else { "✓" };
                    ui.label(
                        egui::RichText::new(badge)
                            .strong()
                            .color(accent.linear_multiply(fade)),
                    );
                    ui.label(egui::RichText::new(&title).strong().color(fg));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .small_button("×")
                            .on_hover_text(tr(lang, "Fechar notificação"))
                            .clicked()
                        {
                            dismiss = true;
                        }
                    });
                });
                ui.add_space(3.0);
                ui.label(egui::RichText::new(&body).small().color(muted));
                if let Some(path) = &output_path {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.small_button(tr(lang, "Abrir")).clicked() {
                            action = ToastAction::OpenFile(path.clone());
                            dismiss = true;
                        }
                        if ui.small_button(tr(lang, "Abrir pasta")).clicked() {
                            action = ToastAction::OpenFolder(path.clone());
                            dismiss = true;
                        }
                    });
                }
                ui.add_space(6.0);
                let (bar_r, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 3.0), egui::Sense::hover());
                let p = ui.painter();
                p.rect_filled(bar_r, 1.5, theme.extreme_bg.linear_multiply(fade));
                let fill_r = egui::Rect::from_min_size(
                    bar_r.min,
                    vec2(bar_r.width() * progress, bar_r.height()),
                );
                p.rect_filled(fill_r, 1.5, accent.linear_multiply(fade));
            });

            // Faixa vertical de destaque na borda esquerda do cartão
            let card_r = inner.response.rect;
            let stripe = egui::Rect::from_min_max(
                pos2(card_r.left() + 1.0, card_r.top() + 3.0),
                pos2(card_r.left() + 4.0, card_r.bottom() - 3.0),
            );
            ui.painter()
                .rect_filled(stripe, 2.0, accent.linear_multiply(fade));
        });

    if area_resp.response.hovered() {
        if let Some(t) = slot.as_mut() {
            // Mantém visível enquanto o mouse estiver sobre o cartão
            t.duration_secs = (elapsed + 2.5).max(t.duration_secs);
        }
    }

    if dismiss {
        *slot = None;
    } else {
        ctx.request_repaint_after(std::time::Duration::from_millis(33));
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizacao_e_estado_do_toast_toleram_entradas_hostis() {
        let dirty = "Video\0\n\r\t \"final\" <ok> & 'pronto'";
        let clean = sanitize_notif_text(dirty, 64);
        assert!(!clean.contains('\0'));
        assert!(!clean.contains('\n'));
        assert!(!clean.contains('\r'));
        assert!(clean.contains("Video"));

        let long = "a".repeat(500);
        assert_eq!(sanitize_notif_text(&long, 40).chars().count(), 40);

        let toast = RenderToast::new("Renderização concluída", "video.mp4 (4.2 s)", None, false);
        assert!(!toast.is_expired());
        assert!(!toast.is_error);
        assert_eq!(toast.title, "Renderização concluída");
    }
}
