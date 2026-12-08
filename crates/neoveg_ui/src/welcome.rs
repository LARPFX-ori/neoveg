//! Tela de boas-vindas (Welcome Screen) nativa do Neoveg em Rust puro:
//! barra lateral com Novo Projeto / Abrir Projeto / Primeiros Passos,
//! banners originais por proporção (Clean Room), seletor de proporção em 5 formatos,
//! resolução/taxa de quadros (incluindo Drop Frame), lista limpa de projetos recentes
//! com data via `chrono` e guia visual em cartões na aba Primeiros Passos,
//! com adaptação integral aos 7 temas e hardware limitado (AGENTS.md §0, §1, §2.2 e §3.6).

use super::{App, DockTab};
use crate::dialogs::PrefsCategory;
use crate::icons::{self, Icon};
use crate::model::{FrameRate, Project};
use crate::splash::draw_neoveg_mark;
use crate::theme::{contrast_on, ThemeColors};
use chrono::{DateTime, Local};
use eframe::egui;
use egui::{
    pos2, vec2, Align2, Color32, ColorImage, CornerRadius, FontId, Margin, Rect, RichText, Sense,
    Shape, Stroke, StrokeKind, TextureHandle, TextureOptions, Vec2,
};
use neoveg_common::{tr, tr_args, Language, WorkflowMode};
use std::path::{Path, PathBuf};

/// Dimensão máxima aceita ao decodificar artes embutidas da Tela de boas-vindas (§0.4).
const MAX_BANNER_DIM: u32 = 2048;

const BANNER_16_9_BYTES: &[u8] = include_bytes!("../../../assets/welcome/banner_16_9.jpg");
const BANNER_4_3_BYTES: &[u8] = include_bytes!("../../../assets/welcome/banner_4_3.jpg");
const BANNER_9_16_BYTES: &[u8] = include_bytes!("../../../assets/welcome/banner_9_16.jpg");
const BANNER_1_1_BYTES: &[u8] = include_bytes!("../../../assets/welcome/banner_1_1.jpg");
const BANNER_240_1_BYTES: &[u8] = include_bytes!("../../../assets/welcome/banner_240_1.jpg");
const GETTING_STARTED_BG_BYTES: &[u8] =
    include_bytes!("../../../assets/welcome/getting_started_bg.jpg");

const NEOVEG_REPO_URL: &str = "https://github.com/LARPFX-ori/neoveg";
const NEOVEG_ISSUES_URL: &str = "https://github.com/LARPFX-ori/neoveg/issues";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum WelcomeBannerKey {
    Widescreen16_9 = 0,
    Fullscreen4_3 = 1,
    Portrait9_16 = 2,
    Square1_1 = 3,
    Scope240_1 = 4,
    GettingStarted = 5,
}

impl WelcomeBannerKey {
    const COUNT: usize = 6;

    fn from_aspect(aspect: WelcomeAspect) -> Self {
        match aspect {
            WelcomeAspect::Widescreen16_9 => Self::Widescreen16_9,
            WelcomeAspect::Fullscreen4_3 => Self::Fullscreen4_3,
            WelcomeAspect::Portrait9_16 => Self::Portrait9_16,
            WelcomeAspect::Square1_1 => Self::Square1_1,
            WelcomeAspect::Scope240_1 => Self::Scope240_1,
        }
    }

    fn bytes(self) -> &'static [u8] {
        match self {
            Self::Widescreen16_9 => BANNER_16_9_BYTES,
            Self::Fullscreen4_3 => BANNER_4_3_BYTES,
            Self::Portrait9_16 => BANNER_9_16_BYTES,
            Self::Square1_1 => BANNER_1_1_BYTES,
            Self::Scope240_1 => BANNER_240_1_BYTES,
            Self::GettingStarted => GETTING_STARTED_BG_BYTES,
        }
    }

    fn tex_name(self) -> &'static str {
        match self {
            Self::Widescreen16_9 => "welcome_banner_16_9",
            Self::Fullscreen4_3 => "welcome_banner_4_3",
            Self::Portrait9_16 => "welcome_banner_9_16",
            Self::Square1_1 => "welcome_banner_1_1",
            Self::Scope240_1 => "welcome_banner_240_1",
            Self::GettingStarted => "welcome_getting_started_bg",
        }
    }
}

/// Cache sob demanda das texturas da Tela de boas-vindas (§3.6: zero alocação até abrir
/// a tela e liberação ao fechar).
#[derive(Default)]
pub(crate) struct WelcomeBannerCache {
    /// `None` = ainda não tentou decodificar; `Some(None)` = falha (usa fallback vetorial);
    /// `Some(Some(tex))` = textura carregada na GPU/software.
    slots: [Option<Option<TextureHandle>>; WelcomeBannerKey::COUNT],
}

impl WelcomeBannerCache {
    pub(crate) fn clear(&mut self) {
        for slot in &mut self.slots {
            *slot = None;
        }
    }

    fn get_or_load(&mut self, ctx: &egui::Context, key: WelcomeBannerKey) -> Option<TextureHandle> {
        let idx = key as usize;
        let slot = self.slots.get_mut(idx)?;
        if let Some(cached) = slot {
            return cached.clone();
        }
        let decoded = decode_welcome_banner(key.bytes())
            .ok()
            .map(|img| ctx.load_texture(key.tex_name(), img, TextureOptions::LINEAR));
        *slot = Some(decoded.clone());
        decoded
    }
}

/// Decodifica bytes de imagem em `ColorImage` respeitando limites de dimensão (§0.4).
fn decode_welcome_banner(bytes: &[u8]) -> Result<ColorImage, String> {
    if bytes.is_empty() {
        return Err("arte vazia".into());
    }
    let dyn_img =
        image::load_from_memory(bytes).map_err(|e| format!("decodificação falhou: {e}"))?;
    let w = dyn_img.width();
    let h = dyn_img.height();
    if w == 0 || h == 0 || w > MAX_BANNER_DIM || h > MAX_BANNER_DIM {
        return Err(format!("dimensões inválidas: {w}x{h}"));
    }
    let rgba = dyn_img.to_rgba8();
    Ok(ColorImage::from_rgba_unmultiplied(
        [w as usize, h as usize],
        rgba.as_raw(),
    ))
}

/// Calcula o recorte UV em modo *cover* (preenche `target` sem distorcer a proporção
/// da textura), deslocando o recorte horizontal conforme `bias_x` (`0.0` = esquerda,
/// `0.5` = centro, `1.0` = direita).
fn welcome_cover_uv(target: Vec2, tex: Vec2, bias_x: f32) -> Rect {
    let full = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    if !target.x.is_finite()
        || !target.y.is_finite()
        || !tex.x.is_finite()
        || !tex.y.is_finite()
        || target.x <= 0.0
        || target.y <= 0.0
        || tex.x <= 0.0
        || tex.y <= 0.0
    {
        return full;
    }
    let target_ar = target.x / target.y;
    let tex_ar = tex.x / tex.y;
    let bx = bias_x.clamp(0.0, 1.0);
    if target_ar > tex_ar {
        // Alvo mais largo que a textura: corta verticalmente de forma simétrica.
        let vis_v = (tex_ar / target_ar).clamp(0.05, 1.0);
        let pad_v = (1.0 - vis_v) * 0.5;
        Rect::from_min_max(pos2(0.0, pad_v), pos2(1.0, 1.0 - pad_v))
    } else {
        // Alvo mais estreito que a textura: corta horizontalmente preservando `bias_x`.
        let vis_u = (target_ar / tex_ar).clamp(0.05, 1.0);
        let extra = 1.0 - vis_u;
        let u0 = extra * bx;
        Rect::from_min_max(pos2(u0, 0.0), pos2((u0 + vis_u).min(1.0), 1.0))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum WelcomeSection {
    #[default]
    NewProject,
    OpenProject,
    GettingStarted,
}

impl WelcomeSection {
    pub const ALL: [WelcomeSection; 3] = [
        WelcomeSection::NewProject,
        WelcomeSection::OpenProject,
        WelcomeSection::GettingStarted,
    ];

    pub fn label_in(self, lang: Language) -> &'static str {
        let key = match self {
            WelcomeSection::NewProject => "Novo Projeto",
            WelcomeSection::OpenProject => "Abrir Projeto",
            WelcomeSection::GettingStarted => "Primeiros Passos",
        };
        tr(lang, key)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum WelcomeRecentSort {
    #[default]
    LastOpened,
    Name,
}

impl WelcomeRecentSort {
    pub fn toggle(self) -> Self {
        match self {
            Self::LastOpened => Self::Name,
            Self::Name => Self::LastOpened,
        }
    }

    pub fn label_in(self, lang: Language) -> &'static str {
        match self {
            Self::LastOpened => tr(lang, "Último aberto"),
            Self::Name => tr(lang, "Nome"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum GettingStartedTab {
    #[default]
    VideoTutorials,
    OnlineHelp,
    Community,
    Resources,
}

impl GettingStartedTab {
    pub const ALL: [GettingStartedTab; 4] = [
        GettingStartedTab::VideoTutorials,
        GettingStartedTab::OnlineHelp,
        GettingStartedTab::Community,
        GettingStartedTab::Resources,
    ];

    pub fn label_in(self, lang: Language) -> &'static str {
        match self {
            Self::VideoTutorials => tr(lang, "Tutoriais em Vídeo"),
            Self::OnlineHelp => tr(lang, "Ajuda Online"),
            Self::Community => tr(lang, "Comunidade"),
            Self::Resources => tr(lang, "Recursos"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum WelcomeAspect {
    #[default]
    Widescreen16_9,
    Fullscreen4_3,
    Portrait9_16,
    Square1_1,
    Scope240_1,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct WelcomeResolution {
    pub label: &'static str,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct WelcomeFps {
    pub label: &'static str,
    pub fps: FrameRate,
    pub default_drop_frame: bool,
}

const RES_16_9: &[WelcomeResolution] = &[
    WelcomeResolution {
        label: "FullHD (1920 x 1080)",
        width: 1920,
        height: 1080,
    },
    WelcomeResolution {
        label: "4K UHD (3840 x 2160)",
        width: 3840,
        height: 2160,
    },
    WelcomeResolution {
        label: "HD (1280 x 720)",
        width: 1280,
        height: 720,
    },
    WelcomeResolution {
        label: "8K UHD (7680 x 4320)",
        width: 7680,
        height: 4320,
    },
];

const RES_4_3: &[WelcomeResolution] = &[
    WelcomeResolution {
        label: "FullHD (1920 x 1440)",
        width: 1920,
        height: 1440,
    },
    WelcomeResolution {
        label: "HDV / 4:3 (1440 x 1080)",
        width: 1440,
        height: 1080,
    },
    WelcomeResolution {
        label: "XGA (1024 x 768)",
        width: 1024,
        height: 768,
    },
    WelcomeResolution {
        label: "SVGA (800 x 600)",
        width: 800,
        height: 600,
    },
    WelcomeResolution {
        label: "VGA / SD (640 x 480)",
        width: 640,
        height: 480,
    },
];

const RES_9_16: &[WelcomeResolution] = &[
    WelcomeResolution {
        label: "FullHD Vertical (1080 x 1920)",
        width: 1080,
        height: 1920,
    },
    WelcomeResolution {
        label: "4K Vertical (2160 x 3840)",
        width: 2160,
        height: 3840,
    },
    WelcomeResolution {
        label: "HD Vertical (720 x 1280)",
        width: 720,
        height: 1280,
    },
];

const RES_1_1: &[WelcomeResolution] = &[
    WelcomeResolution {
        label: "Full Quadrado (1080 x 1080)",
        width: 1080,
        height: 1080,
    },
    WelcomeResolution {
        label: "4K Quadrado (2160 x 2160)",
        width: 2160,
        height: 2160,
    },
    WelcomeResolution {
        label: "HD Quadrado (720 x 720)",
        width: 720,
        height: 720,
    },
];

const RES_SCOPE: &[WelcomeResolution] = &[
    WelcomeResolution {
        label: "2K Scope (2048 x 858)",
        width: 2048,
        height: 858,
    },
    WelcomeResolution {
        label: "4K DCI Scope (4096 x 1716)",
        width: 4096,
        height: 1716,
    },
    WelcomeResolution {
        label: "FullHD Scope (1920 x 800)",
        width: 1920,
        height: 800,
    },
];

const WELCOME_FPS: &[WelcomeFps] = &[
    WelcomeFps {
        label: "24p (23,976)",
        fps: FrameRate::FPS_23_976,
        default_drop_frame: false,
    },
    WelcomeFps {
        label: "24p Cinema (24,000)",
        fps: FrameRate::FPS_24,
        default_drop_frame: false,
    },
    WelcomeFps {
        label: "25p PAL (25,000)",
        fps: FrameRate::FPS_25,
        default_drop_frame: false,
    },
    WelcomeFps {
        label: "30p (29,970)",
        fps: FrameRate::FPS_29_97,
        default_drop_frame: true,
    },
    WelcomeFps {
        label: "30p (30,000)",
        fps: FrameRate::FPS_30,
        default_drop_frame: false,
    },
    WelcomeFps {
        label: "50p (50,000)",
        fps: FrameRate::FPS_50,
        default_drop_frame: false,
    },
    WelcomeFps {
        label: "60p (59,940)",
        fps: FrameRate::FPS_59_94,
        default_drop_frame: true,
    },
    WelcomeFps {
        label: "60p (60,000)",
        fps: FrameRate::FPS_60,
        default_drop_frame: false,
    },
];

impl WelcomeAspect {
    pub const ALL: [WelcomeAspect; 5] = [
        WelcomeAspect::Widescreen16_9,
        WelcomeAspect::Fullscreen4_3,
        WelcomeAspect::Portrait9_16,
        WelcomeAspect::Square1_1,
        WelcomeAspect::Scope240_1,
    ];

    pub fn label_in(self, lang: Language) -> &'static str {
        let key = match self {
            WelcomeAspect::Widescreen16_9 => "Widescreen (16:9)",
            WelcomeAspect::Fullscreen4_3 => "Fullscreen (4:3)",
            WelcomeAspect::Portrait9_16 => "Portrait (9:16)",
            WelcomeAspect::Square1_1 => "Square (1:1)",
            WelcomeAspect::Scope240_1 => "Scope (2.4:1)",
        };
        tr(lang, key)
    }

    pub fn short_label(self) -> &'static str {
        match self {
            WelcomeAspect::Widescreen16_9 => "16:9",
            WelcomeAspect::Fullscreen4_3 => "4:3",
            WelcomeAspect::Portrait9_16 => "9:16",
            WelcomeAspect::Square1_1 => "1:1",
            WelcomeAspect::Scope240_1 => "2.4:1",
        }
    }

    pub fn resolutions(self) -> &'static [WelcomeResolution] {
        match self {
            WelcomeAspect::Widescreen16_9 => RES_16_9,
            WelcomeAspect::Fullscreen4_3 => RES_4_3,
            WelcomeAspect::Portrait9_16 => RES_9_16,
            WelcomeAspect::Square1_1 => RES_1_1,
            WelcomeAspect::Scope240_1 => RES_SCOPE,
        }
    }
}

#[derive(Clone, Debug)]
pub struct WelcomeState {
    pub section: WelcomeSection,
    pub aspect: WelcomeAspect,
    pub res_idx: usize,
    pub fps_idx: usize,
    pub drop_frame: bool,
    pub recent_sort: WelcomeRecentSort,
    pub getting_started_tab: GettingStartedTab,
}

impl Default for WelcomeState {
    fn default() -> Self {
        Self {
            section: WelcomeSection::NewProject,
            aspect: WelcomeAspect::Widescreen16_9,
            res_idx: 0,
            fps_idx: 3, // 30p (29,970)
            drop_frame: true,
            recent_sort: WelcomeRecentSort::LastOpened,
            getting_started_tab: GettingStartedTab::VideoTutorials,
        }
    }
}

impl WelcomeState {
    pub fn select_aspect(&mut self, aspect: WelcomeAspect) {
        if self.aspect != aspect {
            self.aspect = aspect;
            self.res_idx = 0;
        }
    }

    pub fn current_resolution(&self) -> WelcomeResolution {
        let list = self.aspect.resolutions();
        list.get(self.res_idx)
            .copied()
            .or_else(|| list.first().copied())
            .unwrap_or(WelcomeResolution {
                label: "FullHD (1920 x 1080)",
                width: 1920,
                height: 1080,
            })
    }

    pub fn current_fps(&self) -> WelcomeFps {
        WELCOME_FPS
            .get(self.fps_idx)
            .copied()
            .or_else(|| WELCOME_FPS.first().copied())
            .unwrap_or(WelcomeFps {
                label: "30p (29,970)",
                fps: FrameRate::FPS_29_97,
                default_drop_frame: true,
            })
    }

    pub fn select_fps(&mut self, idx: usize) {
        if let Some(item) = WELCOME_FPS.get(idx) {
            self.fps_idx = idx;
            self.drop_frame = item.default_drop_frame;
        }
    }
}

#[derive(Clone)]
enum WelcomeAction {
    None,
    CreateProject {
        width: u32,
        height: u32,
        fps: FrameRate,
        drop_frame: bool,
        open_advanced: bool,
    },
    OpenDialog,
    ImportMedia,
    OpenRecent(PathBuf),
    RemoveRecent(String),
    ClearRecents,
    RecoverSession,
    SetWorkflow(WorkflowMode),
    OpenLayoutProps,
    OpenPrefs(Option<PrefsCategory>),
    OpenShortcuts,
    OpenRender,
    FocusDock(DockTab),
    OpenUrl(&'static str),
    Close,
}

fn draw_nav_icon(painter: &egui::Painter, rect: Rect, sec: WelcomeSection, col: Color32) {
    let side = rect.width().min(rect.height());
    let r = Rect::from_center_size(rect.center(), vec2(side, side));
    let pt = |nx: f32, ny: f32| pos2(r.left() + nx * r.width(), r.top() + ny * r.height());
    let stroke = Stroke::new((side * 0.065).max(1.2), col);

    match sec {
        WelcomeSection::NewProject => {
            let fold = 0.24;
            let body = vec![
                pt(0.24, 0.14),
                pt(1.0 - fold - 0.18, 0.14),
                pt(0.76, 0.14 + fold),
                pt(0.76, 0.86),
                pt(0.24, 0.86),
            ];
            painter.add(Shape::convex_polygon(body, col, Stroke::NONE));
            let crease = Color32::from_rgba_unmultiplied(
                col.r().saturating_sub(45),
                col.g().saturating_sub(45),
                col.b().saturating_sub(35),
                210,
            );
            painter.add(Shape::convex_polygon(
                vec![
                    pt(1.0 - fold - 0.18, 0.14),
                    pt(0.76, 0.14 + fold),
                    pt(1.0 - fold - 0.18, 0.14 + fold),
                ],
                crease,
                Stroke::NONE,
            ));
        }
        WelcomeSection::OpenProject => {
            painter.rect_filled(
                Rect::from_min_max(pt(0.14, 0.22), pt(0.48, 0.36)),
                CornerRadius::same(2),
                col,
            );
            painter.rect_filled(
                Rect::from_min_max(pt(0.14, 0.32), pt(0.86, 0.80)),
                CornerRadius::same(2),
                col,
            );
        }
        WelcomeSection::GettingStarted => {
            let brim = vec![
                pt(0.50, 0.20),
                pt(0.88, 0.38),
                pt(0.50, 0.56),
                pt(0.12, 0.38),
            ];
            painter.add(Shape::convex_polygon(brim, col, Stroke::NONE));
            let crown = vec![
                pt(0.28, 0.50),
                pt(0.50, 0.60),
                pt(0.72, 0.50),
                pt(0.72, 0.72),
                pt(0.50, 0.80),
                pt(0.28, 0.72),
            ];
            painter.add(Shape::convex_polygon(crown, col, Stroke::NONE));
            painter.line_segment([pt(0.84, 0.40), pt(0.84, 0.68)], stroke);
            painter.circle_filled(pt(0.84, 0.72), (side * 0.055).max(1.8), col);
        }
    }
}

fn draw_nav_tile(
    ui: &mut egui::Ui,
    size: Vec2,
    sec: WelcomeSection,
    active: bool,
    theme: &ThemeColors,
    lang: Language,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let label = sec.label_in(lang);
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
    });
    let bg = if active {
        theme.selection_bg
    } else if resp.hovered() {
        theme.widget_hover_bg
    } else {
        Color32::TRANSPARENT
    };
    let fg = if active {
        contrast_on(bg)
    } else {
        theme.text_primary
    };
    let p = ui.painter_at(rect);
    if bg != Color32::TRANSPARENT {
        p.rect_filled(rect, 0.0_f32, bg);
    }
    if active && theme.high_contrast {
        p.rect_stroke(
            rect.shrink(1.0),
            0.0_f32,
            Stroke::new(2.0_f32, theme.accent),
            StrokeKind::Inside,
        );
    }
    let icon_h = (rect.height() * 0.42).clamp(18.0, 30.0);
    let icon_rect = Rect::from_center_size(
        pos2(rect.center().x, rect.top() + rect.height() * 0.36),
        vec2(icon_h, icon_h),
    );
    draw_nav_icon(&p, icon_rect, sec, fg);
    p.text(
        pos2(rect.center().x, rect.bottom() - rect.height() * 0.22),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(if size.x < 92.0 { 10.5 } else { 11.5 }),
        fg,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

fn draw_aspect_glyph(painter: &egui::Painter, rect: Rect, aspect: WelcomeAspect, col: Color32) {
    let frame_rect = match aspect {
        WelcomeAspect::Widescreen16_9 => Rect::from_center_size(
            pos2(rect.center().x, rect.center().y - 2.0),
            vec2(rect.width() * 0.86, rect.height() * 0.56),
        ),
        WelcomeAspect::Fullscreen4_3 => Rect::from_center_size(
            rect.center(),
            vec2(rect.width() * 0.74, rect.height() * 0.64),
        ),
        WelcomeAspect::Portrait9_16 => Rect::from_center_size(
            rect.center(),
            vec2(rect.width() * 0.42, rect.height() * 0.80),
        ),
        WelcomeAspect::Square1_1 => {
            let s = rect.height().min(rect.width()) * 0.66;
            Rect::from_center_size(pos2(rect.center().x, rect.center().y - 1.0), vec2(s, s))
        }
        WelcomeAspect::Scope240_1 => Rect::from_center_size(
            pos2(rect.center().x, rect.center().y - 2.0),
            vec2(rect.width() * 0.88, rect.height() * 0.54),
        ),
    };
    let stroke = Stroke::new(1.5_f32, col);
    let radius = match aspect {
        WelcomeAspect::Portrait9_16 | WelcomeAspect::Square1_1 => 2.5_f32,
        _ => 1.5_f32,
    };
    painter.rect_stroke(frame_rect, radius, stroke, StrokeKind::Inside);
    match aspect {
        WelcomeAspect::Widescreen16_9 => {
            let mid_x = frame_rect.center().x;
            let y1 = frame_rect.bottom();
            painter.line_segment([pos2(mid_x, y1), pos2(mid_x, y1 + 3.5)], stroke);
            painter.line_segment(
                [pos2(mid_x - 6.0, y1 + 3.5), pos2(mid_x + 6.0, y1 + 3.5)],
                stroke,
            );
        }
        WelcomeAspect::Fullscreen4_3 => {
            painter.rect_stroke(
                frame_rect.shrink(3.0),
                1.0_f32,
                Stroke::new(0.9_f32, col.linear_multiply(0.75)),
                StrokeKind::Inside,
            );
        }
        WelcomeAspect::Portrait9_16 => {
            let cx = frame_rect.center().x;
            painter.line_segment(
                [
                    pos2(cx - 2.5, frame_rect.top() + 3.0),
                    pos2(cx + 2.5, frame_rect.top() + 3.0),
                ],
                Stroke::new(1.1_f32, col),
            );
            painter.circle_filled(pos2(cx, frame_rect.bottom() - 3.0), 1.3, col);
        }
        WelcomeAspect::Square1_1 => {
            let tail = vec![
                pos2(frame_rect.left() + 5.0, frame_rect.bottom() - 1.0),
                pos2(frame_rect.left() + 5.0, frame_rect.bottom() + 4.5),
                pos2(frame_rect.left() + 11.0, frame_rect.bottom() - 1.0),
            ];
            painter.add(Shape::convex_polygon(tail, col, Stroke::NONE));
        }
        WelcomeAspect::Scope240_1 => {
            // Três cabeças de plateia discretas na base da tela de cinema.
            let by = frame_rect.bottom() - 1.5;
            for dx in [-6.0_f32, 0.0, 6.0] {
                let cx = frame_rect.center().x + dx;
                painter.circle_filled(pos2(cx, by - 4.0), 1.8, col);
                painter.rect_filled(
                    Rect::from_min_max(pos2(cx - 2.4, by - 2.2), pos2(cx + 2.4, by)),
                    1.0_f32,
                    col,
                );
            }
        }
    }
}

fn draw_aspect_tile(
    ui: &mut egui::Ui,
    size: Vec2,
    aspect: WelcomeAspect,
    active: bool,
    compact: bool,
    theme: &ThemeColors,
    lang: Language,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let strip_bg = if theme.high_contrast {
        theme.extreme_bg
    } else if theme.dark_mode {
        Color32::from_rgb(33, 34, 38)
    } else {
        theme.panel_fill
    };
    let bg = if active {
        theme.selection_bg
    } else if resp.hovered() {
        theme.widget_hover_bg
    } else {
        strip_bg
    };
    let fg = if active {
        contrast_on(bg)
    } else {
        theme.text_primary
    };
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 0.0_f32, bg);
    if active && theme.high_contrast {
        p.rect_stroke(
            rect.shrink(1.0),
            0.0_f32,
            Stroke::new(2.0_f32, theme.accent),
            StrokeKind::Inside,
        );
    } else if theme.high_contrast {
        p.rect_stroke(
            rect,
            0.0_f32,
            Stroke::new(1.0_f32, theme.border),
            StrokeKind::Inside,
        );
    }
    let glyph_h = (rect.height() * 0.46).clamp(16.0, 28.0);
    let glyph_rect = Rect::from_center_size(
        pos2(rect.center().x, rect.top() + rect.height() * 0.36),
        vec2((rect.width() * 0.42).clamp(20.0, 36.0), glyph_h),
    );
    draw_aspect_glyph(&p, glyph_rect, aspect, fg);
    let text = if compact {
        aspect.short_label()
    } else {
        aspect.label_in(lang)
    };
    p.text(
        pos2(rect.center().x, rect.bottom() - rect.height() * 0.22),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(if rect.width() < 110.0 { 9.5 } else { 10.8 }),
        fg,
    );
    let full_label = aspect.label_in(lang);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, full_label));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

/// Fallback vetorial em Rust puro para Alto Contraste WCAG AAA ou caso a decodificação
/// de uma arte embutida falhe (§0 e §3.6).
fn draw_aspect_banner_fallback(
    painter: &egui::Painter,
    rect: Rect,
    aspect: WelcomeAspect,
    theme: &ThemeColors,
) {
    let (bg_top, bg_bot, accent_glow) = if theme.high_contrast {
        (theme.extreme_bg, theme.extreme_bg, theme.accent)
    } else {
        match aspect {
            WelcomeAspect::Widescreen16_9 => (
                Color32::from_rgb(24, 96, 212),
                Color32::from_rgb(16, 62, 162),
                Color32::from_rgb(90, 175, 255),
            ),
            WelcomeAspect::Fullscreen4_3 => (
                Color32::from_rgb(112, 34, 214),
                Color32::from_rgb(64, 16, 138),
                Color32::from_rgb(185, 110, 255),
            ),
            WelcomeAspect::Portrait9_16 => (
                Color32::from_rgb(218, 72, 152),
                Color32::from_rgb(154, 34, 108),
                Color32::from_rgb(255, 148, 208),
            ),
            WelcomeAspect::Square1_1 => (
                Color32::from_rgb(228, 136, 42),
                Color32::from_rgb(176, 90, 20),
                Color32::from_rgb(255, 198, 112),
            ),
            WelcomeAspect::Scope240_1 => (
                Color32::from_rgb(12, 168, 154),
                Color32::from_rgb(8, 112, 106),
                Color32::from_rgb(96, 232, 216),
            ),
        }
    };

    if theme.high_contrast {
        painter.rect_filled(rect, 0.0_f32, bg_top);
    } else {
        let steps = 8;
        let step_h = rect.height() / steps as f32;
        for i in 0..steps {
            let t = i as f32 / (steps - 1) as f32;
            let mix = |a: u8, b: u8| (f32::from(a) * (1.0 - t) + f32::from(b) * t) as u8;
            let col = Color32::from_rgb(
                mix(bg_top.r(), bg_bot.r()),
                mix(bg_top.g(), bg_bot.g()),
                mix(bg_top.b(), bg_bot.b()),
            );
            let band = Rect::from_min_max(
                pos2(rect.left(), rect.top() + i as f32 * step_h),
                pos2(rect.right(), rect.top() + (i + 1) as f32 * step_h + 0.5),
            );
            painter.rect_filled(band, 0.0_f32, col);
        }
    }

    // Silhueta geométrica limpa centrada à esquerda para leitura em Alto Contraste.
    let fg = if theme.high_contrast {
        theme.text_primary
    } else {
        Color32::from_rgb(24, 28, 38)
    };
    let stroke = Stroke::new(2.0_f32, accent_glow);
    let glyph_r = Rect::from_center_size(
        pos2(rect.left() + rect.width() * 0.28, rect.center().y),
        vec2(rect.height() * 0.82, rect.height() * 0.58),
    );
    painter.rect_filled(glyph_r, CornerRadius::same(8), fg);
    painter.rect_stroke(glyph_r, CornerRadius::same(8), stroke, StrokeKind::Inside);
    let lens_c = pos2(glyph_r.right() - glyph_r.width() * 0.28, glyph_r.center().y);
    let lens_r = (glyph_r.height() * 0.34).max(10.0);
    painter.circle_stroke(lens_c, lens_r, stroke);
    painter.circle_stroke(lens_c, lens_r * 0.55, Stroke::new(1.4_f32, accent_glow));
    painter.text(
        pos2(rect.left() + rect.width() * 0.64, rect.center().y),
        Align2::CENTER_CENTER,
        aspect.short_label(),
        FontId::proportional((rect.height() * 0.26).clamp(18.0, 42.0)),
        if theme.high_contrast {
            theme.accent
        } else {
            Color32::from_white_alpha(210)
        },
    );
}

/// Desenha o banner de estúdio correspondente à proporção selecionada (`16:9`, `4:3`,
/// `9:16`, `1:1` ou `2.4:1`), usando as artes originais embutidas com recorte *cover*
/// e fallback automático para Alto Contraste AAA.
fn draw_aspect_hero_banner(
    ui: &mut egui::Ui,
    size: Vec2,
    aspect: WelcomeAspect,
    banners: &mut WelcomeBannerCache,
    theme: &ThemeColors,
) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter_at(rect);

    if !theme.high_contrast {
        if let Some(tex) = banners.get_or_load(ui.ctx(), WelcomeBannerKey::from_aspect(aspect)) {
            let uv = welcome_cover_uv(rect.size(), tex.size_vec2(), 0.24);
            p.image(tex.id(), rect, uv, Color32::WHITE);
            return;
        }
    }

    draw_aspect_banner_fallback(&p, rect, aspect, theme);
}

fn draw_getting_started_tab_icon(
    painter: &egui::Painter,
    rect: Rect,
    tab: GettingStartedTab,
    col: Color32,
) {
    let side = rect.width().min(rect.height());
    let r = Rect::from_center_size(rect.center(), vec2(side, side));
    let pt = |nx: f32, ny: f32| pos2(r.left() + nx * r.width(), r.top() + ny * r.height());
    let stroke = Stroke::new((side * 0.068).max(1.3), col);

    match tab {
        GettingStartedTab::VideoTutorials => {
            let box_r = Rect::from_min_max(pt(0.10, 0.20), pt(0.90, 0.80));
            painter.rect_filled(box_r, CornerRadius::same(2), col);
            let cut_col = Color32::from_rgb(24, 36, 56);
            let tri = vec![pt(0.42, 0.34), pt(0.42, 0.66), pt(0.66, 0.50)];
            painter.add(Shape::convex_polygon(tri, cut_col, Stroke::NONE));
        }
        GettingStartedTab::OnlineHelp => {
            let c = r.center();
            let rad = side * 0.38;
            painter.circle_stroke(c, rad, stroke);
            // Equador e paralelos
            painter.line_segment([pos2(c.x - rad, c.y), pos2(c.x + rad, c.y)], stroke);
            let dy = rad * 0.48;
            let dx = (rad * rad - dy * dy).max(0.0).sqrt();
            painter.line_segment([pos2(c.x - dx, c.y - dy), pos2(c.x + dx, c.y - dy)], stroke);
            painter.line_segment([pos2(c.x - dx, c.y + dy), pos2(c.x + dx, c.y + dy)], stroke);
            // Meridiano central e arcos laterais
            painter.line_segment([pos2(c.x, c.y - rad), pos2(c.x, c.y + rad)], stroke);
            let rx = rad * 0.48;
            let mut left_arc = Vec::with_capacity(9);
            let mut right_arc = Vec::with_capacity(9);
            for i in 0..=8 {
                let ang = -std::f32::consts::FRAC_PI_2 + (i as f32 / 8.0) * std::f32::consts::PI;
                let y = c.y + ang.sin() * rad;
                let x_off = ang.cos() * rx;
                left_arc.push(pos2(c.x - x_off, y));
                right_arc.push(pos2(c.x + x_off, y));
            }
            painter.add(Shape::line(left_arc, stroke));
            painter.add(Shape::line(right_arc, stroke));
        }
        GettingStartedTab::Community => {
            // Pessoa principal à esquerda + pessoa secundária à direita
            painter.circle_filled(pt(0.38, 0.34), side * 0.14, col);
            painter.rect_filled(
                Rect::from_min_max(pt(0.14, 0.54), pt(0.62, 0.80)),
                CornerRadius {
                    nw: (side * 0.20) as u8,
                    ne: (side * 0.20) as u8,
                    sw: 2,
                    se: 2,
                },
                col,
            );
            painter.circle_filled(pt(0.68, 0.38), side * 0.11, col);
            painter.rect_filled(
                Rect::from_min_max(pt(0.56, 0.56), pt(0.88, 0.80)),
                CornerRadius {
                    nw: (side * 0.15) as u8,
                    ne: (side * 0.15) as u8,
                    sw: 2,
                    se: 2,
                },
                col,
            );
        }
        GettingStartedTab::Resources => {
            // Balão preenchido com destaque interno (estilo guia / recursos)
            let bubble = Rect::from_min_max(pt(0.14, 0.16), pt(0.86, 0.72));
            painter.rect_filled(bubble, CornerRadius::same(3), col);
            let tail = vec![pt(0.40, 0.70), pt(0.50, 0.86), pt(0.60, 0.70)];
            painter.add(Shape::convex_polygon(tail, col, Stroke::NONE));
            // Losango central vazado
            let cut_col = Color32::from_rgb(24, 36, 56);
            let star = vec![
                pt(0.50, 0.28),
                pt(0.62, 0.44),
                pt(0.50, 0.60),
                pt(0.38, 0.44),
            ];
            painter.add(Shape::convex_polygon(star, cut_col, Stroke::NONE));
        }
    }
}

fn draw_getting_started_tab_tile(
    ui: &mut egui::Ui,
    size: Vec2,
    tab: GettingStartedTab,
    active: bool,
    theme: &ThemeColors,
    lang: Language,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let strip_bg = if theme.high_contrast {
        theme.extreme_bg
    } else if theme.dark_mode {
        Color32::from_rgb(33, 34, 38)
    } else {
        theme.panel_fill
    };
    let bg = if active {
        theme.selection_bg
    } else if resp.hovered() {
        theme.widget_hover_bg
    } else {
        strip_bg
    };
    let fg = if active {
        contrast_on(bg)
    } else {
        theme.text_primary
    };
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 0.0_f32, bg);
    if active && theme.high_contrast {
        p.rect_stroke(
            rect.shrink(1.0),
            0.0_f32,
            Stroke::new(2.0_f32, theme.accent),
            StrokeKind::Inside,
        );
    }
    let icon_s = (rect.height() * 0.44).clamp(18.0, 30.0);
    let icon_rect = Rect::from_center_size(
        pos2(rect.center().x, rect.top() + rect.height() * 0.36),
        vec2(icon_s, icon_s),
    );
    draw_getting_started_tab_icon(&p, icon_rect, tab, fg);
    let label = tab.label_in(lang);
    p.text(
        pos2(rect.center().x, rect.bottom() - rect.height() * 0.22),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(if rect.width() < 110.0 { 9.5 } else { 11.2 }),
        fg,
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

#[derive(Clone, Copy)]
enum GuideCardThumb {
    TimelineWorkflow,
    ColorAndScopes,
    NeovegBasics,
    KeyboardKeys,
    LayoutWorkspace,
    EditorPrefs,
    GitHubRepo,
    IssueTracker,
    ScriptsStore,
    RenderExport,
    ThemesContrast,
    PluginsRack,
}

struct GuideCardSpec {
    thumb: GuideCardThumb,
    title_key: &'static str,
    subtitle_key: &'static str,
    tip_key: &'static str,
    action: WelcomeAction,
}

fn getting_started_cards(tab: GettingStartedTab) -> [GuideCardSpec; 3] {
    match tab {
        GettingStartedTab::VideoTutorials => [
            GuideCardSpec {
                thumb: GuideCardThumb::TimelineWorkflow,
                title_key: "Fluxo na Timeline",
                subtitle_key: "por Neoveg",
                tip_key: "Escolha o arranjo clássico ou intermediário e organize os painéis do editor.",
                action: WelcomeAction::OpenLayoutProps,
            },
            GuideCardSpec {
                thumb: GuideCardThumb::ColorAndScopes,
                title_key: "Cor, Escopos e Efeitos",
                subtitle_key: "por Neoveg",
                tip_key: "Abre o painel de Color Grading para ajustar rodas tonais e escopos de vídeo.",
                action: WelcomeAction::FocusDock(DockTab::ColorGrading),
            },
            GuideCardSpec {
                thumb: GuideCardThumb::NeovegBasics,
                title_key: "O Básico do Neoveg",
                subtitle_key: "por Neoveg",
                tip_key: "Consulte os atalhos essenciais (S, M, R, J/K/L, Ctrl+L) para editar rápido.",
                action: WelcomeAction::OpenShortcuts,
            },
        ],
        GettingStartedTab::OnlineHelp => [
            GuideCardSpec {
                thumb: GuideCardThumb::KeyboardKeys,
                title_key: "Atalhos de teclado...",
                subtitle_key: "por Neoveg",
                tip_key: "Mostra e permite regravar todos os atalhos de edição da timeline e painéis.",
                action: WelcomeAction::OpenShortcuts,
            },
            GuideCardSpec {
                thumb: GuideCardThumb::LayoutWorkspace,
                title_key: "Layout da interface...",
                subtitle_key: "por Neoveg",
                tip_key: "Personalize a disposição de painéis, abas e temas do editor.",
                action: WelcomeAction::OpenLayoutProps,
            },
            GuideCardSpec {
                thumb: GuideCardThumb::EditorPrefs,
                title_key: "Preferências...",
                subtitle_key: "por Neoveg",
                tip_key: "Ajuste desempenho, dispositivos de áudio, prévia, salvamento automático e idioma.",
                action: WelcomeAction::OpenPrefs(None),
            },
        ],
        GettingStartedTab::Community => [
            GuideCardSpec {
                thumb: GuideCardThumb::GitHubRepo,
                title_key: "Código-fonte no GitHub",
                subtitle_key: "por Neoveg",
                tip_key: "Abre a página oficial do projeto Neoveg no navegador.",
                action: WelcomeAction::OpenUrl(NEOVEG_REPO_URL),
            },
            GuideCardSpec {
                thumb: GuideCardThumb::IssueTracker,
                title_key: "Relatar bug ou sugestão",
                subtitle_key: "por Neoveg",
                tip_key: "Abre as issues do projeto para acompanhar correções e propor melhorias.",
                action: WelcomeAction::OpenUrl(NEOVEG_ISSUES_URL),
            },
            GuideCardSpec {
                thumb: GuideCardThumb::ScriptsStore,
                title_key: "Loja de Scripts e Extensões",
                subtitle_key: "por Neoveg",
                tip_key: "Abre a aba da Loja de Scripts para explorar e instalar extensões.",
                action: WelcomeAction::FocusDock(DockTab::Store),
            },
        ],
        GettingStartedTab::Resources => [
            GuideCardSpec {
                thumb: GuideCardThumb::RenderExport,
                title_key: "Renderização e Exportação",
                subtitle_key: "por Neoveg",
                tip_key: "Abre a janela Renderizar como para escolher modelos de saída e favoritos.",
                action: WelcomeAction::OpenRender,
            },
            GuideCardSpec {
                thumb: GuideCardThumb::ThemesContrast,
                title_key: "Temas e Alto Contraste",
                subtitle_key: "por Neoveg",
                tip_key: "Abre Preferências > Aparência e Layout para alternar entre os 7 temas.",
                action: WelcomeAction::OpenPrefs(Some(PrefsCategory::Appearance)),
            },
            GuideCardSpec {
                thumb: GuideCardThumb::PluginsRack,
                title_key: "Plug-ins OFX e VST3",
                subtitle_key: "por Neoveg",
                tip_key: "Abre o Gerenciador de Plug-ins para explorar efeitos de vídeo e áudio.",
                action: WelcomeAction::FocusDock(DockTab::PluginManager),
            },
        ],
    }
}

/// Desenha uma miniatura vetorial limpa e original para cada cartão de Primeiros Passos
/// (Clean Room — sem arte ou marcas de terceiros).
fn draw_guide_card_thumb(
    painter: &egui::Painter,
    rect: Rect,
    kind: GuideCardThumb,
    theme: &ThemeColors,
    lang: Language,
) {
    let pt = |nx: f32, ny: f32| {
        pos2(
            rect.left() + nx * rect.width(),
            rect.top() + ny * rect.height(),
        )
    };
    let (top_c, bot_c) = if theme.high_contrast {
        (theme.extreme_bg, theme.extreme_bg)
    } else {
        match kind {
            GuideCardThumb::TimelineWorkflow => {
                (Color32::from_rgb(38, 48, 72), Color32::from_rgb(20, 26, 38))
            }
            GuideCardThumb::ColorAndScopes => (
                Color32::from_rgb(56, 72, 168),
                Color32::from_rgb(30, 38, 92),
            ),
            GuideCardThumb::NeovegBasics => (
                Color32::from_rgb(20, 74, 210),
                Color32::from_rgb(10, 42, 138),
            ),
            GuideCardThumb::KeyboardKeys => {
                (Color32::from_rgb(34, 42, 58), Color32::from_rgb(18, 22, 32))
            }
            GuideCardThumb::LayoutWorkspace => (
                Color32::from_rgb(28, 78, 128),
                Color32::from_rgb(18, 42, 74),
            ),
            GuideCardThumb::EditorPrefs => (
                Color32::from_rgb(66, 42, 118),
                Color32::from_rgb(34, 22, 68),
            ),
            GuideCardThumb::GitHubRepo => {
                (Color32::from_rgb(22, 34, 52), Color32::from_rgb(14, 20, 32))
            }
            GuideCardThumb::IssueTracker => {
                (Color32::from_rgb(18, 96, 86), Color32::from_rgb(12, 54, 52))
            }
            GuideCardThumb::ScriptsStore => (
                Color32::from_rgb(98, 46, 136),
                Color32::from_rgb(48, 22, 74),
            ),
            GuideCardThumb::RenderExport => (
                Color32::from_rgb(148, 64, 28),
                Color32::from_rgb(76, 30, 18),
            ),
            GuideCardThumb::ThemesContrast => {
                (Color32::from_rgb(44, 54, 72), Color32::from_rgb(22, 26, 36))
            }
            GuideCardThumb::PluginsRack => (
                Color32::from_rgb(22, 86, 112),
                Color32::from_rgb(14, 46, 66),
            ),
        }
    };

    // Fundo em degradê suave (ou sólido em Alto Contraste)
    let steps = 6;
    let sh = rect.height() / steps as f32;
    for i in 0..steps {
        let t = i as f32 / (steps - 1) as f32;
        let mix = |a: u8, b: u8| (f32::from(a) * (1.0 - t) + f32::from(b) * t) as u8;
        let col = Color32::from_rgb(
            mix(top_c.r(), bot_c.r()),
            mix(top_c.g(), bot_c.g()),
            mix(top_c.b(), bot_c.b()),
        );
        painter.rect_filled(
            Rect::from_min_max(
                pos2(rect.left(), rect.top() + i as f32 * sh),
                pos2(rect.right(), rect.top() + (i + 1) as f32 * sh + 0.5),
            ),
            0.0_f32,
            col,
        );
    }

    let accent = if theme.high_contrast {
        theme.accent
    } else {
        Color32::from_rgb(56, 168, 255)
    };
    let bright = Color32::WHITE;
    let soft = Color32::from_white_alpha(175);

    match kind {
        GuideCardThumb::TimelineWorkflow => {
            // Régua superior + 3 trilhas com eventos coloridos + playhead
            painter.rect_filled(
                Rect::from_min_max(pt(0.06, 0.14), pt(0.94, 0.24)),
                1.0_f32,
                Color32::from_black_alpha(110),
            );
            for i in 0..8 {
                let x = 0.10 + i as f32 * 0.11;
                painter.line_segment([pt(x, 0.16), pt(x, 0.24)], Stroke::new(1.0_f32, soft));
            }
            let clips = [
                (0.08, 0.30, 0.46, 0.48, Color32::from_rgb(52, 132, 232)),
                (0.49, 0.30, 0.88, 0.48, Color32::from_rgb(76, 162, 245)),
                (0.14, 0.54, 0.62, 0.70, Color32::from_rgb(48, 176, 134)),
                (0.65, 0.54, 0.92, 0.70, Color32::from_rgb(232, 148, 52)),
                (0.08, 0.75, 0.82, 0.88, Color32::from_rgb(138, 92, 212)),
            ];
            for (x0, y0, x1, y1, col) in clips {
                painter.rect_filled(Rect::from_min_max(pt(x0, y0), pt(x1, y1)), 2.0_f32, col);
            }
            painter.line_segment(
                [pt(0.47, 0.12), pt(0.47, 0.92)],
                Stroke::new(1.6_f32, Color32::from_rgb(255, 96, 84)),
            );
        }
        GuideCardThumb::ColorAndScopes => {
            // Três rodas tonais + barra de escopo
            let r = (rect.height() * 0.22).clamp(10.0, 22.0);
            let wheels = [
                (0.24, Color32::from_rgb(92, 168, 255)),
                (0.50, Color32::from_rgb(245, 168, 68)),
                (0.76, Color32::from_rgb(218, 96, 198)),
            ];
            for (nx, col) in wheels {
                let c = pt(nx, 0.44);
                painter.circle_filled(c, r, Color32::from_black_alpha(110));
                painter.circle_stroke(c, r, Stroke::new(2.2_f32, col));
                painter.circle_filled(c + vec2(r * 0.22, -r * 0.16), 2.8, bright);
            }
            // Curva de onda colorida embaixo
            let mut pts = Vec::with_capacity(14);
            for i in 0..14 {
                let t = i as f32 / 13.0;
                let y = 0.80 - (t * std::f32::consts::TAU).sin() * 0.08;
                pts.push(pt(0.10 + t * 0.80, y));
            }
            painter.add(Shape::line(
                pts,
                Stroke::new(1.8_f32, Color32::from_rgb(92, 232, 192)),
            ));
        }
        GuideCardThumb::NeovegBasics => {
            // Faixa diagonal vibrante + logo Neoveg + título "O Básico"
            painter.add(Shape::convex_polygon(
                vec![pt(0.55, 0.0), pt(1.0, 0.0), pt(1.0, 1.0), pt(0.32, 1.0)],
                Color32::from_white_alpha(20),
                Stroke::NONE,
            ));
            let mark_r = Rect::from_min_size(pt(0.08, 0.12), vec2(16.0, 16.0));
            draw_neoveg_mark(painter, mark_r, theme);
            painter.text(
                pt(0.20, 0.21),
                Align2::LEFT_CENTER,
                "NEOVEG",
                FontId::proportional(9.5),
                soft,
            );
            painter.text(
                pt(0.50, 0.58),
                Align2::CENTER_CENTER,
                tr(lang, "O Básico"),
                FontId::proportional((rect.height() * 0.26).clamp(13.0, 22.0)),
                bright,
            );
        }
        GuideCardThumb::KeyboardKeys => {
            let keys = [
                ("S", 0.18),
                ("M", 0.34),
                ("J", 0.50),
                ("K", 0.66),
                ("L", 0.82),
            ];
            let ks = (rect.width() * 0.13).clamp(16.0, 26.0);
            for (k, nx) in keys {
                let kr = Rect::from_center_size(pt(nx, 0.50), vec2(ks, ks));
                painter.rect_filled(kr, 3.0_f32, Color32::from_rgb(56, 66, 86));
                painter.rect_stroke(
                    kr,
                    3.0_f32,
                    Stroke::new(1.2_f32, accent),
                    StrokeKind::Inside,
                );
                painter.text(
                    kr.center(),
                    Align2::CENTER_CENTER,
                    k,
                    FontId::proportional((ks * 0.52).clamp(9.0, 13.0)),
                    bright,
                );
            }
        }
        GuideCardThumb::LayoutWorkspace => {
            // Diagrama 3 colunas + timeline
            let panels = [
                (0.08, 0.14, 0.38, 0.54, Color32::from_white_alpha(38)),
                (
                    0.41,
                    0.14,
                    0.78,
                    0.54,
                    Color32::from_rgba_unmultiplied(60, 164, 255, 110),
                ),
                (0.81, 0.14, 0.92, 0.54, Color32::from_white_alpha(38)),
                (0.08, 0.59, 0.92, 0.88, Color32::from_white_alpha(52)),
            ];
            for (x0, y0, x1, y1, fill) in panels {
                let r = Rect::from_min_max(pt(x0, y0), pt(x1, y1));
                painter.rect_filled(r, 2.0_f32, fill);
                painter.rect_stroke(r, 2.0_f32, Stroke::new(1.0_f32, soft), StrokeKind::Inside);
            }
        }
        GuideCardThumb::EditorPrefs => {
            // 3 sliders horizontais com botões destacados
            for (i, pos) in [(0, 0.36), (1, 0.68), (2, 0.48)] {
                let y = 0.28 + i as f32 * 0.22;
                painter.line_segment([pt(0.16, y), pt(0.84, y)], Stroke::new(2.0_f32, soft));
                painter.line_segment([pt(0.16, y), pt(pos, y)], Stroke::new(2.4_f32, accent));
                painter.circle_filled(pt(pos, y), 5.0, bright);
            }
        }
        GuideCardThumb::GitHubRepo => {
            // Grafo de branches/commits limpo
            let st = Stroke::new(2.0_f32, accent);
            painter.line_segment([pt(0.18, 0.36), pt(0.82, 0.36)], st);
            painter.line_segment([pt(0.36, 0.36), pt(0.50, 0.68)], st);
            painter.line_segment([pt(0.50, 0.68), pt(0.70, 0.68)], st);
            painter.line_segment([pt(0.70, 0.68), pt(0.82, 0.36)], st);
            for (nx, ny) in [
                (0.18, 0.36),
                (0.36, 0.36),
                (0.60, 0.36),
                (0.82, 0.36),
                (0.50, 0.68),
                (0.70, 0.68),
            ] {
                painter.circle_filled(pt(nx, ny), 4.5, bright);
            }
        }
        GuideCardThumb::IssueTracker => {
            // Cartão de checklist
            let card = Rect::from_min_max(pt(0.20, 0.16), pt(0.80, 0.84));
            painter.rect_filled(card, 4.0_f32, Color32::from_black_alpha(95));
            painter.rect_stroke(
                card,
                4.0_f32,
                Stroke::new(1.2_f32, soft),
                StrokeKind::Inside,
            );
            for i in 0..3 {
                let y = 0.32 + i as f32 * 0.18;
                painter.circle_filled(pt(0.30, y), 3.2, Color32::from_rgb(92, 236, 180));
                painter.line_segment([pt(0.38, y), pt(0.70, y)], Stroke::new(2.0_f32, soft));
            }
        }
        GuideCardThumb::ScriptsStore => {
            // Grade de 3 módulos/blocos de extensão
            for i in 0..3 {
                let x0 = 0.12 + i as f32 * 0.27;
                let br = Rect::from_min_max(pt(x0, 0.28), pt(x0 + 0.22, 0.74));
                painter.rect_filled(br, 3.0_f32, Color32::from_white_alpha(38));
                painter.rect_stroke(
                    br,
                    3.0_f32,
                    Stroke::new(1.2_f32, bright),
                    StrokeKind::Inside,
                );
                painter.circle_filled(
                    pos2(br.center().x, br.top() + br.height() * 0.38),
                    4.0,
                    Color32::from_rgb(245, 192, 92),
                );
            }
        }
        GuideCardThumb::RenderExport => {
            // Barra de progresso de render + rótulo de formato
            let bar = Rect::from_min_max(pt(0.14, 0.56), pt(0.86, 0.72));
            painter.rect_filled(bar, 3.0_f32, Color32::from_black_alpha(120));
            let fill =
                Rect::from_min_max(bar.min, pos2(bar.left() + bar.width() * 0.72, bar.max.y));
            painter.rect_filled(fill, 3.0_f32, Color32::from_rgb(255, 176, 68));
            painter.text(
                pt(0.50, 0.34),
                Align2::CENTER_CENTER,
                "MP4 • MKV • WAV",
                FontId::proportional((rect.height() * 0.15).clamp(9.0, 12.5)),
                bright,
            );
        }
        GuideCardThumb::ThemesContrast => {
            // Amostras de paleta (escuro, claro, alto contraste)
            let swatches = [
                (0.16, Color32::from_rgb(28, 30, 36)),
                (0.38, Color32::from_rgb(42, 128, 224)),
                (0.60, Color32::from_rgb(236, 238, 242)),
                (0.82, Color32::from_rgb(255, 224, 48)),
            ];
            let r = (rect.height() * 0.19).clamp(9.0, 18.0);
            for (nx, col) in swatches {
                let c = pt(nx, 0.50);
                painter.circle_filled(c, r, col);
                painter.circle_stroke(c, r, Stroke::new(1.3_f32, bright));
            }
        }
        GuideCardThumb::PluginsRack => {
            // Rack de efeitos com 3 knobs
            let rack = Rect::from_min_max(pt(0.12, 0.22), pt(0.88, 0.78));
            painter.rect_filled(rack, 3.0_f32, Color32::from_black_alpha(110));
            painter.rect_stroke(
                rack,
                3.0_f32,
                Stroke::new(1.2_f32, soft),
                StrokeKind::Inside,
            );
            for (i, ang) in [(-0.7_f32), 0.2, 0.9].into_iter().enumerate() {
                let c = pt(0.28 + i as f32 * 0.22, 0.50);
                let kr = (rect.height() * 0.15).clamp(7.0, 14.0);
                painter.circle_stroke(c, kr, Stroke::new(1.8_f32, accent));
                painter.line_segment(
                    [c, c + vec2(ang.sin() * kr * 0.75, -ang.cos() * kr * 0.75)],
                    Stroke::new(1.8_f32, bright),
                );
            }
        }
    }
}

fn draw_guide_card(
    ui: &mut egui::Ui,
    size: Vec2,
    spec: &GuideCardSpec,
    theme: &ThemeColors,
    lang: Language,
) -> Option<WelcomeAction> {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let title = tr(lang, spec.title_key);
    let subtitle = tr(lang, spec.subtitle_key);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, title));

    let p = ui.painter_at(rect.expand(6.0));
    let hovered = resp.hovered();
    if !theme.high_contrast {
        p.rect_filled(
            rect.translate(vec2(0.0, 4.0)),
            CornerRadius::same(3),
            Color32::from_black_alpha(105),
        );
    }
    let card_bg = if theme.high_contrast {
        theme.extreme_bg
    } else {
        Color32::from_rgb(26, 27, 31)
    };
    p.rect_filled(rect, CornerRadius::same(3), card_bg);

    let thumb_h = (rect.height() * 0.58).clamp(42.0, 128.0);
    let thumb_rect = Rect::from_min_size(rect.min, vec2(rect.width(), thumb_h));
    draw_guide_card_thumb(
        &ui.painter_at(thumb_rect),
        thumb_rect,
        spec.thumb,
        theme,
        lang,
    );

    let cap_rect = Rect::from_min_max(pos2(rect.left(), thumb_rect.bottom()), rect.max);
    let cap_p = ui.painter_at(cap_rect);
    let max_text_w = (cap_rect.width() - 18.0).max(40.0);
    let mut title_job = egui::text::LayoutJob::single_section(
        title.to_string(),
        egui::TextFormat::simple(
            FontId::proportional(if rect.width() < 165.0 { 10.5 } else { 11.8 }),
            if theme.high_contrast {
                theme.text_primary
            } else {
                Color32::WHITE
            },
        ),
    );
    title_job.wrap = egui::text::TextWrapping::truncate_at_width(max_text_w);
    let title_galley = ui.fonts(|f| f.layout_job(title_job));
    let title_y = cap_rect.top() + 9.0;
    cap_p.galley(
        pos2(cap_rect.left() + 10.0, title_y),
        title_galley,
        Color32::WHITE,
    );

    let sub_col = if theme.high_contrast {
        theme.text_muted
    } else {
        Color32::from_rgb(180, 184, 194)
    };
    let mut sub_job = egui::text::LayoutJob::single_section(
        subtitle.to_string(),
        egui::TextFormat::simple(FontId::proportional(10.0), sub_col),
    );
    sub_job.wrap = egui::text::TextWrapping::truncate_at_width(max_text_w);
    let sub_galley = ui.fonts(|f| f.layout_job(sub_job));
    cap_p.galley(
        pos2(
            cap_rect.left() + 10.0,
            (title_y + 18.0).min(cap_rect.bottom() - 15.0),
        ),
        sub_galley,
        sub_col,
    );

    let border_col = if hovered {
        if theme.high_contrast {
            theme.accent
        } else {
            theme.selection_bg
        }
    } else if theme.high_contrast {
        theme.border
    } else {
        Color32::from_white_alpha(28)
    };
    p.rect_stroke(
        rect,
        CornerRadius::same(3),
        Stroke::new(if hovered { 1.8_f32 } else { 1.0_f32 }, border_col),
        StrokeKind::Inside,
    );

    let resp = resp
        .on_hover_text(tr(lang, spec.tip_key))
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.clicked() {
        Some(spec.action.clone())
    } else {
        None
    }
}

/// Formata a data/hora de modificação de um projeto recente usando `chrono`
/// (Regras Rust do Neoveg, regra 5).
fn format_recent_mtime(path: &Path, lang: Language) -> String {
    let Ok(meta) = std::fs::metadata(path) else {
        return String::new();
    };
    let Ok(modified) = meta.modified() else {
        return String::new();
    };
    let dt: DateTime<Local> = DateTime::<Local>::from(modified);
    match lang {
        Language::En => dt.format("%Y-%m-%d %I:%M %p").to_string(),
        Language::Ja | Language::ZhCn => dt.format("%Y/%m/%d %H:%M").to_string(),
        Language::De => dt.format("%d.%m.%Y %H:%M").to_string(),
        Language::PtBr
        | Language::Es
        | Language::Fr
        | Language::It
        | Language::Ar
        | Language::He => dt.format("%d/%m/%Y %H:%M").to_string(),
    }
}

fn sorted_recent_indices(recents: &[String], sort: WelcomeRecentSort) -> Vec<usize> {
    let mut order: Vec<usize> = (0..recents.len()).collect();
    if sort == WelcomeRecentSort::Name {
        order.sort_by(|&a, &b| {
            let name_a = recents
                .get(a)
                .and_then(|s| Path::new(s).file_name())
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let name_b = recents
                .get(b)
                .and_then(|s| Path::new(s).file_name())
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            name_a.cmp(&name_b)
        });
    }
    order
}

impl App {
    pub fn is_welcome_open(&self) -> bool {
        self.welcome_open
    }

    pub fn open_welcome(&mut self) {
        self.welcome_open = true;
    }

    pub fn dismiss_welcome(&mut self) {
        self.welcome_open = false;
        self.welcome_banners.clear();
    }

    pub fn new_project_with_preset(&mut self, width: u32, height: u32, fps: FrameRate) {
        self.new_project_configured(width, height, fps, fps.is_ntsc_drop_eligible(), false);
    }

    pub fn new_project_configured(
        &mut self,
        width: u32,
        height: u32,
        fps: FrameRate,
        drop_frame: bool,
        manually_configured: bool,
    ) {
        self.stop(false);
        let mut p = Project::new_default();
        p.settings.width = width.clamp(16, 8192);
        p.settings.height = height.clamp(16, 8192);
        p.settings.fps = fps;
        p.settings.drop_frame = fps.is_ntsc_drop_eligible() && drop_frame;
        p.settings.manually_configured = manually_configured;
        let lang = self.lang();
        if !self.close_nested_tabs_for_reset() {
            return;
        }
        self.session.reset_project(p, None);
        self.thumbs.clear();
        self.project_media.clear_thumbs();
        let w_s = self.project.settings.width.to_string();
        let h_s = self.project.settings.height.to_string();
        let fps_s = self.project.settings.fps.label_in(lang);
        self.set_status(tr_args(
            lang,
            "Novo projeto: {w}×{h} @ {fps} qps",
            &[("w", &w_s), ("h", &h_s), ("fps", &fps_s)],
        ));
    }

    pub(crate) fn show_welcome_overlay(&mut self, ctx: &egui::Context) {
        if !self.welcome_open || self.splash.active || self.recovery_offer {
            return;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.dismiss_welcome();
            return;
        }

        let lang = self.lang();
        let sr = ctx.screen_rect();
        let backdrop_col = if self.theme.high_contrast {
            Color32::from_black_alpha(230)
        } else if self.theme.dark_mode {
            Color32::from_rgba_unmultiplied(10, 12, 16, 175)
        } else {
            Color32::from_rgba_unmultiplied(24, 30, 42, 130)
        };

        let mut action = WelcomeAction::None;
        let mut lang_change: Option<Language> = None;
        egui::Area::new(egui::Id::new("neoveg_welcome_backdrop"))
            .fixed_pos(sr.min)
            .order(egui::Order::Middle)
            .interactable(true)
            .show(ctx, |ui| {
                let resp = ui.allocate_response(sr.size(), egui::Sense::click());
                ui.painter().rect_filled(sr, 0.0_f32, backdrop_col);
                if resp.clicked() {
                    action = WelcomeAction::Close;
                }
            });

        if matches!(action, WelcomeAction::Close) {
            self.dismiss_welcome();
            return;
        }

        let safe_w = if sr.width().is_finite() {
            sr.width() - 28.0
        } else {
            780.0
        };
        let safe_h = if sr.height().is_finite() {
            sr.height() - 32.0
        } else {
            540.0
        };
        let card_w = safe_w.clamp(340.0, 860.0);
        let card_h = safe_h.clamp(320.0, 580.0);
        let compact_w = card_w < 580.0;
        let compact_h = card_h < 420.0;

        let border_w = if self.theme.high_contrast {
            2.0_f32
        } else {
            1.0_f32
        };
        let frame = egui::Frame::window(&ctx.style())
            .fill(self.theme.window_fill)
            .stroke(Stroke::new(
                border_w,
                if self.theme.high_contrast {
                    self.theme.accent
                } else {
                    self.theme.border
                },
            ))
            .inner_margin(Margin::symmetric(0, 0));

        let workers = self.prefs.effective_worker_threads();
        let recents = self.prefs.recent_projects.clone();
        let workflow = self.prefs.workflow_mode;
        let has_recovery = crate::recovery::has_pending_recovery();
        let mut show_on_startup = self.prefs.show_welcome;
        let show_before = show_on_startup;
        let theme = self.theme.clone();
        let mut state = self.welcome.clone();
        let banners = &mut self.welcome_banners;

        egui::Window::new("neoveg_welcome_card")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .order(egui::Order::Middle)
            .fixed_size(vec2(card_w, card_h))
            .frame(frame)
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                // Barra superior centralizada com logo e nome Neoveg + seletor de idioma + botão Fechar
                let header_h = 42.0;
                let (h_rect, _) = ui.allocate_exact_size(vec2(card_w, header_h), Sense::hover());
                let hp = ui.painter_at(h_rect);
                let header_fill = if theme.high_contrast {
                    theme.extreme_bg
                } else if theme.dark_mode {
                    Color32::from_rgb(20, 21, 24)
                } else {
                    theme.panel_fill
                };
                hp.rect_filled(h_rect, 0.0_f32, header_fill);
                let lang_w = if compact_w { 88.0 } else { 128.0 };
                let lang_rect = Rect::from_center_size(
                    pos2(h_rect.left() + lang_w * 0.5 + 10.0, h_rect.center().y),
                    vec2(lang_w, 24.0),
                );
                let mut lang_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(lang_rect)
                        .id_salt("welcome_lang_child"),
                );
                egui::ComboBox::from_id_salt("welcome_language_combo")
                    .width(lang_w)
                    .selected_text(lang.native_name())
                    .show_ui(&mut lang_ui, |ui| {
                        for l in Language::ALL {
                            if ui.selectable_label(lang == l, l.native_name()).clicked()
                                && l != lang
                            {
                                lang_change = Some(l);
                            }
                        }
                    });
                let mark_rect = Rect::from_center_size(
                    pos2(h_rect.center().x - 42.0, h_rect.center().y),
                    vec2(25.0, 25.0),
                );
                draw_neoveg_mark(&hp, mark_rect, &theme);
                hp.text(
                    pos2(h_rect.center().x - 24.0, h_rect.center().y),
                    Align2::LEFT_CENTER,
                    "Neoveg",
                    FontId::proportional(18.0),
                    theme.text_primary,
                );
                let close_rect = Rect::from_center_size(
                    pos2(h_rect.right() - 20.0, h_rect.center().y),
                    vec2(26.0, 26.0),
                );
                let mut close_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(close_rect)
                        .id_salt("welcome_close_child"),
                );
                let close_resp =
                    icons::small_icon_button(&mut close_ui, Icon::CloseX, None, false, &theme);
                close_resp.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        true,
                        tr(lang, "Fechar tela de boas-vindas"),
                    )
                });
                if close_resp.on_hover_text(tr(lang, "Fechar (Esc)")).clicked() {
                    action = WelcomeAction::Close;
                }

                // Corpo principal + Rodapé
                let footer_h = 34.0;
                let body_h = (card_h - header_h - footer_h).max(200.0);
                let nav_w = if compact_w { 86.0 } else { 118.0 };
                let right_w = (card_w - nav_w).max(220.0);

                ui.allocate_ui_with_layout(
                    vec2(card_w, body_h),
                    egui::Layout::left_to_right(egui::Align::Min),
                    |ui| {
                        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                        // Coluna esquerda escura com os 3 botões grandes
                        let (nav_rect, _) =
                            ui.allocate_exact_size(vec2(nav_w, body_h), Sense::hover());
                        let nav_bg = if theme.high_contrast {
                            theme.extreme_bg
                        } else if theme.dark_mode {
                            Color32::from_rgb(20, 21, 24)
                        } else {
                            theme.panel_fill
                        };
                        ui.painter_at(nav_rect)
                            .rect_filled(nav_rect, 0.0_f32, nav_bg);

                        let mut nav_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(nav_rect)
                                .layout(egui::Layout::top_down(egui::Align::LEFT))
                                .id_salt("welcome_nav_rail"),
                        );
                        nav_ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                        let tile_h = if compact_h { 58.0 } else { 84.0 };
                        for sec in WelcomeSection::ALL {
                            if draw_nav_tile(
                                &mut nav_ui,
                                vec2(nav_w, tile_h),
                                sec,
                                state.section == sec,
                                &theme,
                                lang,
                            ) {
                                state.section = sec;
                            }
                        }
                        if has_recovery {
                            nav_ui.add_space(6.0);
                            nav_ui.with_layout(
                                egui::Layout::bottom_up(egui::Align::Center),
                                |ui| {
                                    ui.add_space(6.0);
                                    if ui
                                        .add_sized(
                                            [nav_w - 10.0, 26.0],
                                            egui::Button::new(
                                                RichText::new(tr(lang, "Recuperar"))
                                                    .small()
                                                    .color(theme.accent),
                                            ),
                                        )
                                        .on_hover_text(tr(
                                            lang,
                                            "Recuperar projeto salvo automaticamente",
                                        ))
                                        .clicked()
                                    {
                                        action = WelcomeAction::RecoverSession;
                                    }
                                },
                            );
                        }

                        // Painel principal à direita
                        let (right_rect, _) =
                            ui.allocate_exact_size(vec2(right_w, body_h), Sense::hover());
                        let mut right_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(right_rect)
                                .layout(egui::Layout::top_down(egui::Align::LEFT))
                                .id_salt("welcome_right_pane"),
                        );
                        right_ui.set_clip_rect(right_rect);
                        right_ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                        let pane_action = match state.section {
                            WelcomeSection::NewProject => draw_new_project_pane(
                                &mut right_ui,
                                &mut state,
                                banners,
                                workflow,
                                recents.is_empty(),
                                &theme,
                                lang,
                                compact_w,
                                compact_h,
                            ),
                            WelcomeSection::OpenProject => draw_open_project_pane(
                                &mut right_ui,
                                &mut state,
                                &recents,
                                workflow,
                                has_recovery,
                                &theme,
                                lang,
                            ),
                            WelcomeSection::GettingStarted => draw_getting_started_pane(
                                &mut right_ui,
                                &mut state,
                                banners,
                                &theme,
                                lang,
                                compact_w,
                                compact_h,
                            ),
                        };
                        // o painel só manda quando algo nele foi clicado: sem
                        // isso, o "nada" do painel apagava o clique no X
                        if !matches!(pane_action, WelcomeAction::None) {
                            action = pane_action;
                        }
                    },
                );

                // Rodapé: checkbox Mostrar tela de boas-vindas ao iniciar
                let (foot_rect, _) = ui.allocate_exact_size(vec2(card_w, footer_h), Sense::hover());
                let fp = ui.painter_at(foot_rect);
                let foot_bg = if theme.high_contrast {
                    theme.extreme_bg
                } else if theme.dark_mode {
                    Color32::from_rgb(20, 21, 24)
                } else {
                    theme.window_fill
                };
                fp.rect_filled(foot_rect, 0.0_f32, foot_bg);
                fp.line_segment(
                    [foot_rect.left_top(), foot_rect.right_top()],
                    Stroke::new(1.0_f32, theme.border),
                );
                let mut foot_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(foot_rect.shrink2(vec2(12.0, 4.0)))
                        .id_salt("welcome_footer_child"),
                );
                foot_ui.horizontal(|ui| {
                    ui.checkbox(
                        &mut show_on_startup,
                        tr(lang, "Mostrar tela de boas-vindas ao iniciar"),
                    );
                    if !compact_w {
                        let ver_s = env!("CARGO_PKG_VERSION");
                        let w_s = workers.to_string();
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(tr_args(
                                    lang,
                                    "v{ver} • {n} worker(s)",
                                    &[("ver", &ver_s), ("n", &w_s)],
                                ))
                                .small()
                                .color(theme.text_muted),
                            );
                        });
                    }
                });
            });

        self.welcome = state;

        if let Some(new_lang) = lang_change {
            self.apply_language(Some(ctx), new_lang, true);
        }

        if show_on_startup != show_before {
            self.prefs.show_welcome = show_on_startup;
            if let Err(e) = self.prefs.save() {
                let err_s = e.to_string();
                self.set_status(tr_args(
                    self.lang(),
                    "Aviso ao salvar preferência: {err}",
                    &[("err", &err_s)],
                ));
            }
        }

        match action {
            WelcomeAction::None => {}
            WelcomeAction::Close => {
                self.dismiss_welcome();
            }
            WelcomeAction::CreateProject {
                width,
                height,
                fps,
                drop_frame,
                open_advanced,
            } => {
                self.new_project_configured(width, height, fps, drop_frame, true);
                self.dismiss_welcome();
                if open_advanced {
                    self.dlg.project_props = true;
                }
            }
            WelcomeAction::OpenDialog => {
                self.dismiss_welcome();
                self.open_project_dialog();
            }
            WelcomeAction::ImportMedia => {
                self.dismiss_welcome();
                self.import_dialog();
            }
            WelcomeAction::OpenRecent(path) => {
                self.dismiss_welcome();
                self.open_project_path(path);
            }
            WelcomeAction::RemoveRecent(raw) => {
                self.prefs.remove_recent_project(&raw);
                if let Err(e) = self.prefs.save() {
                    let err_s = e.to_string();
                    self.set_status(tr_args(
                        lang,
                        "Aviso ao atualizar recentes: {err}",
                        &[("err", &err_s)],
                    ));
                }
            }
            WelcomeAction::ClearRecents => {
                self.prefs.clear_recent_projects();
                if let Err(e) = self.prefs.save() {
                    let err_s = e.to_string();
                    self.set_status(tr_args(
                        lang,
                        "Aviso ao limpar recentes: {err}",
                        &[("err", &err_s)],
                    ));
                }
            }
            WelcomeAction::SetWorkflow(m) => {
                self.prefs.workflow_mode = m;
                if let Err(e) = self.prefs.save() {
                    let err_s = e.to_string();
                    self.set_status(tr_args(
                        lang,
                        "Aviso ao salvar preferências: {err}",
                        &[("err", &err_s)],
                    ));
                }
            }
            WelcomeAction::RecoverSession => {
                if crate::recovery::has_pending_recovery() {
                    self.dismiss_welcome();
                    self.resolve_recovery(true);
                }
            }
            WelcomeAction::OpenLayoutProps => {
                self.dismiss_welcome();
                self.dlg
                    .open_edit_layout(&self.prefs, self.dock_height, self.preview_ratio);
            }
            WelcomeAction::OpenPrefs(cat) => {
                self.dismiss_welcome();
                self.dlg.open_prefs(&self.prefs);
                if let Some(c) = cat {
                    self.dlg.prefs_tab = c;
                }
            }
            WelcomeAction::OpenShortcuts => {
                self.dismiss_welcome();
                self.dlg.shortcuts = true;
            }
            WelcomeAction::OpenRender => {
                self.dismiss_welcome();
                self.exec_cmd(Some(ctx), "file.render");
            }
            WelcomeAction::FocusDock(tab) => {
                self.dismiss_welcome();
                self.dock_visible = true;
                self.closed_tabs.remove(&tab);
                self.detached_tabs.remove(&tab);
                self.dock_tab = tab;
                self.pending_dock_focus = Some(tab);
            }
            WelcomeAction::OpenUrl(url) => {
                if let Err(e) = crate::store_panel::open_url(url) {
                    self.set_status(tr_args(
                        lang,
                        "Não foi possível abrir o endereço: {err}",
                        &[("err", &e)],
                    ));
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_new_project_pane(
    ui: &mut egui::Ui,
    state: &mut WelcomeState,
    banners: &mut WelcomeBannerCache,
    workflow: WorkflowMode,
    show_layout_picker: bool,
    theme: &ThemeColors,
    lang: Language,
    compact_w: bool,
    compact_h: bool,
) -> WelcomeAction {
    let mut act = WelcomeAction::None;
    let total_w = ui.available_width();
    let total_h = ui.available_height();
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);

    // Em janelas baixas/compactas (760x520 ou 420x420) preservamos o formulário inteiro
    // reduzindo suavemente o banner e usando rolagem caso necessário.
    let hero_h = if compact_h {
        76.0
    } else {
        (total_h * 0.45).clamp(112.0, 224.0)
    };
    draw_aspect_hero_banner(ui, vec2(total_w, hero_h), state.aspect, banners, theme);

    // Tira contínua de 5 botões de proporção (16:9, 4:3, 9:16, 1:1, 2.4:1)
    let tile_h = if compact_h { 50.0 } else { 68.0 };
    let n_tiles = WelcomeAspect::ALL.len() as f32;
    let tile_w = (total_w / n_tiles).max(46.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        for aspect in WelcomeAspect::ALL {
            if draw_aspect_tile(
                ui,
                vec2(tile_w, tile_h),
                aspect,
                state.aspect == aspect,
                compact_w,
                theme,
                lang,
            ) {
                state.select_aspect(aspect);
            }
        }
    });

    ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
    ui.add_space(if compact_h { 4.0 } else { 10.0 });
    egui::Frame::NONE
        .inner_margin(Margin::symmetric(if compact_w { 10 } else { 18 }, 4))
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("welcome_new_form_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(tr(lang, "Criar um novo projeto"))
                            .strong()
                            .color(theme.text_primary),
                    );
                    ui.add_space(6.0);

                    let res_list = state.aspect.resolutions();
                    let cur_res = state.current_resolution();
                    let cur_fps = state.current_fps();
                    let drop_eligible = cur_fps.fps.is_ntsc_drop_eligible();
                    let label_w = if compact_w { 92.0 } else { 112.0 };
                    let field_w = (ui.available_width() - label_w - 8.0).max(120.0);

                    ui.horizontal(|ui| {
                        ui.add_sized([label_w, 22.0], egui::Label::new(tr(lang, "Resolução:")));
                        egui::ComboBox::from_id_salt("welcome_res_combo")
                            .width(field_w)
                            .selected_text(tr(lang, cur_res.label))
                            .show_ui(ui, |ui| {
                                for (idx, item) in res_list.iter().enumerate() {
                                    ui.selectable_value(
                                        &mut state.res_idx,
                                        idx,
                                        tr(lang, item.label),
                                    );
                                }
                            });
                    });

                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.add_sized(
                            [label_w, 22.0],
                            egui::Label::new(tr(lang, "Taxa de quadros:")),
                        );
                        let fps_w = if compact_w {
                            field_w.max(120.0)
                        } else {
                            (field_w * 0.62 - 4.0).max(130.0)
                        };
                        let drop_w = (field_w - fps_w - 6.0).max(115.0);
                        let prev_fps_idx = state.fps_idx;
                        egui::ComboBox::from_id_salt("welcome_fps_combo")
                            .width(fps_w)
                            .selected_text(tr(lang, cur_fps.label))
                            .show_ui(ui, |ui| {
                                for (idx, item) in WELCOME_FPS.iter().enumerate() {
                                    ui.selectable_value(
                                        &mut state.fps_idx,
                                        idx,
                                        tr(lang, item.label),
                                    );
                                }
                            });
                        if state.fps_idx != prev_fps_idx {
                            state.select_fps(state.fps_idx);
                        }

                        let drop_label = if drop_eligible {
                            if state.drop_frame {
                                tr(lang, "Drop Frame (1/1.001)")
                            } else {
                                tr(lang, "Non-Drop Frame (NTSC)")
                            }
                        } else if cur_fps.fps == FrameRate::FPS_23_976 {
                            tr(lang, "NTSC Film (1/1.001)")
                        } else {
                            tr(lang, "Taxa inteira (1/1)")
                        };
                        egui::ComboBox::from_id_salt("welcome_drop_combo")
                            .width(drop_w)
                            .selected_text(drop_label)
                            .show_ui(ui, |ui| {
                                if drop_eligible {
                                    ui.selectable_value(
                                        &mut state.drop_frame,
                                        true,
                                        tr(lang, "Drop Frame (1/1.001)"),
                                    );
                                    ui.selectable_value(
                                        &mut state.drop_frame,
                                        false,
                                        tr(lang, "Non-Drop Frame (NTSC)"),
                                    );
                                } else {
                                    ui.label(
                                        RichText::new(tr(
                                            lang,
                                            "Drop Frame aplica-se a 29,970 e 59,940 qps.",
                                        ))
                                        .small()
                                        .color(theme.text_muted),
                                    );
                                }
                            });
                    });

                    if show_layout_picker {
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.add_sized(
                                [label_w, 22.0],
                                egui::Label::new(format!("{}:", tr(lang, "Layout"))),
                            );
                            for m in WorkflowMode::ALL {
                                if ui
                                    .radio(workflow == m, m.label_in(lang))
                                    .on_hover_text(m.description_in(lang))
                                    .clicked()
                                    && workflow != m
                                {
                                    act = WelcomeAction::SetWorkflow(m);
                                }
                            }
                        });
                    }

                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if !compact_w {
                            ui.add_space(label_w + 6.0);
                        }
                        if ui
                            .add_sized([122.0, 24.0], egui::Button::new(tr(lang, "Criar Projeto")))
                            .clicked()
                        {
                            act = WelcomeAction::CreateProject {
                                width: cur_res.width,
                                height: cur_res.height,
                                fps: cur_fps.fps,
                                drop_frame: state.drop_frame,
                                open_advanced: false,
                            };
                        }
                        if ui
                            .add_sized(
                                [154.0, 24.0],
                                egui::Button::new(tr(lang, "Configurações Avançadas...")),
                            )
                            .clicked()
                        {
                            act = WelcomeAction::CreateProject {
                                width: cur_res.width,
                                height: cur_res.height,
                                fps: cur_fps.fps,
                                drop_frame: state.drop_frame,
                                open_advanced: true,
                            };
                        }
                    });
                });
        });
    act
}

fn draw_open_project_pane(
    ui: &mut egui::Ui,
    state: &mut WelcomeState,
    recents: &[String],
    workflow: WorkflowMode,
    has_recovery: bool,
    theme: &ThemeColors,
    lang: Language,
) -> WelcomeAction {
    let mut act = WelcomeAction::None;
    egui::Frame::NONE
        .inner_margin(Margin::symmetric(20, 16))
        .show(ui, |ui| {
            ui.label(
                RichText::new(tr(lang, "Abrir projeto existente"))
                    .strong()
                    .color(theme.text_primary),
            );
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_sized([132.0, 26.0], egui::Button::new(tr(lang, "Procurar...")))
                    .on_hover_text(tr(lang, "Procurar arquivo (.neoveg / .nvp)..."))
                    .clicked()
                {
                    act = WelcomeAction::OpenDialog;
                }
                if icons::icon_button(
                    ui,
                    Icon::ImportMedia,
                    Some(tr(lang, "Importar mídia...")),
                    false,
                    true,
                    theme,
                )
                .clicked()
                {
                    act = WelcomeAction::ImportMedia;
                }
                if has_recovery
                    && ui
                        .button(tr(lang, "Recuperar sessão anterior..."))
                        .clicked()
                {
                    act = WelcomeAction::RecoverSession;
                }
                if !recents.is_empty() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button(tr(lang, "Limpar lista")).clicked() {
                            act = WelcomeAction::ClearRecents;
                        }
                    });
                }
            });

            ui.add_space(16.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr(lang, "Abrir um projeto recente:"))
                        .strong()
                        .color(theme.text_primary),
                );
                if !recents.is_empty() {
                    ui.add_space(12.0);
                    let sort_rt = RichText::new(state.recent_sort.label_in(lang))
                        .underline()
                        .strong()
                        .color(theme.text_primary);
                    if ui
                        .add(egui::Button::new(sort_rt).frame(false))
                        .on_hover_text(tr(lang, "Alternar ordenação dos projetos recentes"))
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        state.recent_sort = state.recent_sort.toggle();
                    }
                }
            });
            ui.add_space(8.0);

            if recents.is_empty() {
                // como no VEGAS Pro: sem projetos recentes, a tela oferece a
                // escolha entre os dois layouts de janela
                ui.label(
                    RichText::new(tr(
                        lang,
                        "Nenhum projeto recente ainda. Escolha o layout da janela:",
                    ))
                    .color(theme.text_muted),
                );
                ui.add_space(6.0);
                for m in WorkflowMode::ALL {
                    let resp = ui.group(|ui| {
                        ui.set_width(ui.available_width());
                        let radio = ui
                            .radio(workflow == m, RichText::new(m.label_in(lang)).strong())
                            .clicked();
                        ui.label(
                            RichText::new(m.description_in(lang))
                                .small()
                                .color(theme.text_muted),
                        );
                        radio
                    });
                    let card = resp
                        .response
                        .interact(Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked();
                    if (resp.inner || card) && workflow != m {
                        act = WelcomeAction::SetWorkflow(m);
                    }
                }
            } else {
                let order = sorted_recent_indices(recents, state.recent_sort);
                egui::ScrollArea::vertical()
                    .id_salt("welcome_recents_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let font_id = egui::TextStyle::Body.resolve(ui.style());
                        for idx in order {
                            let Some(raw) = recents.get(idx) else {
                                continue;
                            };
                            let p = Path::new(raw);
                            let exists = p.exists();
                            let name = p
                                .file_name()
                                .map(|s| s.to_string_lossy().to_string())
                                .unwrap_or_else(|| raw.clone());
                            let display_name = if exists {
                                name
                            } else {
                                tr_args(lang, "{name} (ausente)", &[("name", &name)])
                            };
                            let date_str = if exists {
                                format_recent_mtime(p, lang)
                            } else {
                                String::new()
                            };

                            let row_w = ui.available_width().max(160.0);
                            let row_h = 26.0_f32;
                            let (row_rect, _) =
                                ui.allocate_exact_size(vec2(row_w, row_h), Sense::hover());
                            let remove_w = 22.0_f32;
                            let main_rect = Rect::from_min_max(
                                row_rect.min,
                                pos2(
                                    (row_rect.right() - remove_w - 4.0).max(row_rect.left() + 40.0),
                                    row_rect.bottom(),
                                ),
                            );
                            let rm_rect = Rect::from_center_size(
                                pos2(row_rect.right() - remove_w * 0.5, row_rect.center().y),
                                vec2(remove_w, 20.0),
                            );

                            let main_resp = ui
                                .interact(
                                    main_rect,
                                    ui.id().with(("recent_row", idx)),
                                    Sense::click(),
                                )
                                .on_hover_text(raw)
                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                            let rm_resp = ui
                                .interact(rm_rect, ui.id().with(("recent_rm", idx)), Sense::click())
                                .on_hover_text(tr(lang, "Remover dos recentes"))
                                .on_hover_cursor(egui::CursorIcon::PointingHand);

                            let rp = ui.painter_at(row_rect);
                            if main_resp.hovered() || rm_resp.hovered() {
                                rp.rect_filled(row_rect, 2.0_f32, theme.widget_hover_bg);
                            }

                            let text_col = if exists {
                                theme.text_primary
                            } else {
                                theme.text_muted
                            };
                            let date_galley = if date_str.is_empty() {
                                None
                            } else {
                                Some(ui.fonts(|f| {
                                    f.layout_no_wrap(date_str, font_id.clone(), theme.text_muted)
                                }))
                            };
                            let date_w = date_galley.as_ref().map_or(0.0, |g| g.size().x + 12.0);
                            let name_max_w = (main_rect.width() - date_w - 10.0).max(40.0);
                            let mut name_job = egui::text::LayoutJob::single_section(
                                display_name.clone(),
                                egui::TextFormat::simple(font_id.clone(), text_col),
                            );
                            name_job.wrap = egui::text::TextWrapping::truncate_at_width(name_max_w);
                            let name_galley = ui.fonts(|f| f.layout_job(name_job));
                            let ny = row_rect.center().y - name_galley.size().y * 0.5;
                            rp.galley(pos2(main_rect.left() + 4.0, ny), name_galley, text_col);

                            if let Some(dg) = date_galley {
                                let dy = row_rect.center().y - dg.size().y * 0.5;
                                let dx = (main_rect.right() - dg.size().x - 4.0)
                                    .max(main_rect.left() + name_max_w + 6.0);
                                rp.galley(pos2(dx, dy), dg, theme.text_muted);
                            }

                            let rm_col = if rm_resp.hovered() {
                                theme.text_primary
                            } else {
                                theme.text_muted
                            };
                            rp.text(
                                rm_rect.center(),
                                Align2::CENTER_CENTER,
                                "×",
                                FontId::proportional(13.0),
                                rm_col,
                            );

                            main_resp.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::WidgetType::Button,
                                    exists,
                                    display_name.clone(),
                                )
                            });
                            if main_resp.clicked() && exists {
                                act = WelcomeAction::OpenRecent(p.to_path_buf());
                            }
                            if rm_resp.clicked() {
                                act = WelcomeAction::RemoveRecent(raw.clone());
                            }
                        }
                    });
            }
        });
    act
}

fn draw_getting_started_pane(
    ui: &mut egui::Ui,
    state: &mut WelcomeState,
    banners: &mut WelcomeBannerCache,
    theme: &ThemeColors,
    lang: Language,
    compact_w: bool,
    compact_h: bool,
) -> WelcomeAction {
    let mut act = WelcomeAction::None;
    let total_w = ui.available_width();
    let total_h = ui.available_height();
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);

    let bottom_bar_h = if compact_h { 52.0 } else { 76.0 };
    let showcase_h = (total_h - bottom_bar_h).max(120.0);

    // Área superior panorâmica com fundo bokeh original + 3 cartões visuais flutuantes.
    let (bg_rect, _) = ui.allocate_exact_size(vec2(total_w, showcase_h), Sense::hover());
    let bg_p = ui.painter_at(bg_rect);
    if theme.high_contrast {
        bg_p.rect_filled(bg_rect, 0.0_f32, theme.extreme_bg);
    } else if let Some(tex) = banners.get_or_load(ui.ctx(), WelcomeBannerKey::GettingStarted) {
        let uv = welcome_cover_uv(bg_rect.size(), tex.size_vec2(), 0.5);
        bg_p.image(tex.id(), bg_rect, uv, Color32::WHITE);
        bg_p.rect_filled(bg_rect, 0.0_f32, Color32::from_black_alpha(34));
    } else {
        bg_p.rect_filled(bg_rect, 0.0_f32, Color32::from_rgb(24, 28, 46));
    }

    let cards = getting_started_cards(state.getting_started_tab);
    let pad_x = if compact_w { 12.0 } else { 22.0 };
    let pad_y = if compact_h { 10.0 } else { 18.0 };
    let inner_rect = bg_rect.shrink2(vec2(pad_x, pad_y));
    let mut cards_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner_rect)
            .layout(egui::Layout::top_down(egui::Align::Center))
            .id_salt(("welcome_gs_cards", state.getting_started_tab as u8)),
    );
    cards_ui.set_clip_rect(bg_rect);

    if compact_w {
        egui::ScrollArea::vertical()
            .id_salt(("welcome_gs_scroll", state.getting_started_tab as u8))
            .auto_shrink([false, false])
            .show(&mut cards_ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                let card_w = (inner_rect.width() - 12.0).max(150.0);
                let card_h = 112.0_f32;
                for spec in &cards {
                    if let Some(a) = draw_guide_card(ui, vec2(card_w, card_h), spec, theme, lang) {
                        act = a;
                    }
                }
            });
    } else {
        let gap = 12.0_f32;
        let card_w = ((inner_rect.width() - gap * 2.0) / 3.0).max(120.0);
        let card_h = (inner_rect.height() * 0.58).clamp(132.0, 194.0);
        let top_pad = ((inner_rect.height() - card_h) * 0.48).max(4.0);
        cards_ui.add_space(top_pad);
        cards_ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for spec in &cards {
                if let Some(a) = draw_guide_card(ui, vec2(card_w, card_h), spec, theme, lang) {
                    act = a;
                }
            }
        });
    }

    // Faixa inferior com 4 abas grandes (mesma linguagem visual da barra de proporções).
    let n_tabs = GettingStartedTab::ALL.len() as f32;
    let tab_w = (total_w / n_tabs).max(56.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        for tab in GettingStartedTab::ALL {
            if draw_getting_started_tab_tile(
                ui,
                vec2(tab_w, bottom_bar_h),
                tab,
                state.getting_started_tab == tab,
                theme,
                lang,
            ) {
                state.getting_started_tab = tab;
            }
        }
    });

    act
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeId;
    use egui::{Modifiers, RawInput};

    #[test]
    fn artes_embutidas_da_boas_vindas_decodificam_e_respeitam_limites() {
        for key in [
            WelcomeBannerKey::Widescreen16_9,
            WelcomeBannerKey::Fullscreen4_3,
            WelcomeBannerKey::Portrait9_16,
            WelcomeBannerKey::Square1_1,
            WelcomeBannerKey::Scope240_1,
            WelcomeBannerKey::GettingStarted,
        ] {
            let img = decode_welcome_banner(key.bytes())
                .unwrap_or_else(|e| panic!("falha ao decodificar {:?}: {e}", key));
            assert!(img.size[0] > 100 && img.size[0] <= MAX_BANNER_DIM as usize);
            assert!(img.size[1] > 100 && img.size[1] <= MAX_BANNER_DIM as usize);
        }
        // Entradas hostis nunca entram em pânico (§0.4)
        assert!(decode_welcome_banner(&[]).is_err());
        assert!(decode_welcome_banner(b"not a valid jpeg").is_err());
    }

    #[test]
    fn recorte_cover_uv_nunca_sai_de_0_1_nem_divide_por_zero() {
        let uv_wide = welcome_cover_uv(vec2(700.0, 220.0), vec2(840.0, 290.0), 0.24);
        assert!(uv_wide.min.x >= 0.0 && uv_wide.max.x <= 1.0);
        assert!(uv_wide.min.y >= 0.0 && uv_wide.max.y <= 1.0);
        let uv_tall = welcome_cover_uv(vec2(300.0, 220.0), vec2(840.0, 290.0), 0.24);
        assert!(uv_tall.min.x >= 0.0 && uv_tall.max.x <= 1.0);
        assert!(uv_tall.width() < 0.99);
        // Entradas degeneradas retornam [0,1] sem pânico
        for (a, b) in [
            (vec2(0.0, 100.0), vec2(840.0, 290.0)),
            (vec2(f32::NAN, 100.0), vec2(840.0, 290.0)),
            (vec2(400.0, 200.0), vec2(f32::INFINITY, 0.0)),
        ] {
            let uv = welcome_cover_uv(a, b, 0.5);
            assert_eq!(uv, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)));
        }
    }

    #[test]
    fn ordenacao_dos_projetos_recentes_alterna_entre_ultimo_aberto_e_nome() {
        let recents = vec![
            "C:/projetos/zeta.neoveg".to_string(),
            "C:/projetos/alfa.neoveg".to_string(),
            "C:/projetos/meio.neoveg".to_string(),
        ];
        assert_eq!(
            sorted_recent_indices(&recents, WelcomeRecentSort::LastOpened),
            vec![0, 1, 2]
        );
        assert_eq!(
            sorted_recent_indices(&recents, WelcomeRecentSort::Name),
            vec![1, 2, 0]
        );
    }

    #[test]
    fn welcome_screen_desenha_em_todos_os_temas_sem_panico() {
        let _lock = crate::kittest_tests::lock_test_prefs();
        let ctx = egui::Context::default();
        let mut app = App::with_context(&ctx, None);
        app.dismiss_splash();
        app.prefs
            .record_recent_project(Path::new("C:/projetos/exemplo_neoveg.neoveg"));
        app.open_welcome();

        for (i, tid) in ThemeId::ALL.into_iter().enumerate() {
            app.set_theme(&ctx, tid, false);
            for (j, sec) in WelcomeSection::ALL.into_iter().enumerate() {
                app.welcome.section = sec;
                let input = RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        pos2(0.0, 0.0),
                        if j == 2 {
                            vec2(420.0, 420.0)
                        } else {
                            vec2(1280.0, 760.0)
                        },
                    )),
                    time: Some((i * 10 + j) as f64 * 0.1),
                    modifiers: Modifiers::NONE,
                    ..Default::default()
                };
                let _ = ctx.run(input, |c| {
                    app.show_welcome_overlay(c);
                });
                assert!(app.is_welcome_open());
            }
        }

        app.welcome.section = WelcomeSection::NewProject;
        app.welcome.select_aspect(WelcomeAspect::Fullscreen4_3);
        assert_eq!(app.welcome.current_resolution().width, 1920);
        assert_eq!(app.welcome.current_resolution().height, 1440);

        app.welcome.select_aspect(WelcomeAspect::Scope240_1);
        assert_eq!(app.welcome.current_resolution().width, 2048);
        assert_eq!(app.welcome.current_resolution().height, 858);

        app.welcome.select_aspect(WelcomeAspect::Portrait9_16);
        let res = app.welcome.current_resolution();
        assert_eq!((res.width, res.height), (1080, 1920));

        app.new_project_configured(res.width, res.height, FrameRate::FPS_29_97, true, true);
        assert_eq!(app.project.settings.width, 1080);
        assert_eq!(app.project.settings.height, 1920);
        assert!(app.project.settings.drop_frame);
        assert!(app.project.settings.manually_configured);

        app.new_project_with_preset(1280, 720, FrameRate::FPS_60);
        assert_eq!(app.project.settings.width, 1280);
        assert_eq!(app.project.settings.height, 720);
        assert!(!app.project.settings.manually_configured);

        app.dismiss_welcome();
        assert!(!app.is_welcome_open());
    }

    #[test]
    fn escolha_de_layout_aparece_na_primeira_tela_de_novo_projeto_sem_recentes() {
        use egui_kittest::kittest::Queryable;
        use egui_kittest::Harness;

        let mut harness = Harness::builder()
            .with_size(egui::vec2(1280.0, 820.0))
            .build_eframe(|cc| {
                let mut app = crate::kittest_tests::build_ready_app(cc);
                app.prefs.recent_projects.clear();
                app.prefs.workflow_mode = WorkflowMode::Classic;
                app.open_welcome();
                app
            });

        harness.run_steps(2);
        assert_eq!(harness.state().welcome.section, WelcomeSection::NewProject);
        assert_eq!(harness.state().prefs.workflow_mode, WorkflowMode::Classic);

        // Sem precisar trocar para "Abrir Projeto", o seletor de layout está visível e clicável
        harness.get_by_label("Intermediário").click();
        harness.run_steps(2);
        assert_eq!(
            harness.state().prefs.workflow_mode,
            WorkflowMode::Intermediate
        );
    }

    #[test]
    fn primeiros_passos_alterna_quatro_abas_e_abre_atalhos() {
        use egui_kittest::kittest::Queryable;
        use egui_kittest::Harness;

        let mut harness = Harness::builder()
            .with_size(egui::vec2(1280.0, 820.0))
            .build_eframe(|cc| {
                let mut app = crate::kittest_tests::build_ready_app(cc);
                app.open_welcome();
                app
            });

        harness.run_steps(2);
        harness.get_by_label("Primeiros Passos").click();
        harness.run_steps(2);
        assert_eq!(
            harness.state().welcome.section,
            WelcomeSection::GettingStarted
        );
        assert_eq!(
            harness.state().welcome.getting_started_tab,
            GettingStartedTab::VideoTutorials
        );

        // Alterna para a aba "Ajuda Online" e clica no cartão "Atalhos de teclado..."
        harness.get_by_label("Ajuda Online").click();
        harness.run_steps(2);
        assert_eq!(
            harness.state().welcome.getting_started_tab,
            GettingStartedTab::OnlineHelp
        );
        harness.get_by_label("Atalhos de teclado...").click();
        harness.run_steps(2);
        assert!(!harness.state().is_welcome_open());
        assert!(harness.state().dlg.shortcuts);
    }

    #[test]
    fn banners_trocam_por_proporcao_e_liberam_cache_ao_fechar() {
        use egui_kittest::kittest::Queryable;
        use egui_kittest::Harness;

        let mut harness = Harness::builder()
            .with_size(egui::vec2(1280.0, 820.0))
            .build_eframe(|cc| {
                let mut app = crate::kittest_tests::build_ready_app(cc);
                app.open_welcome();
                app
            });

        harness.run_steps(2);
        // Carregamento sob demanda: apenas 16:9 foi carregado inicialmente.
        assert!(
            harness.state().welcome_banners.slots[WelcomeBannerKey::Widescreen16_9 as usize]
                .is_some()
        );
        assert!(
            harness.state().welcome_banners.slots[WelcomeBannerKey::Scope240_1 as usize].is_none()
        );

        harness.get_by_label("Scope (2.4:1)").click();
        harness.run_steps(2);
        assert!(
            harness.state().welcome_banners.slots[WelcomeBannerKey::Scope240_1 as usize].is_some()
        );

        // Fechar libera o cache de texturas (§3.6).
        harness.get_by_label("Fechar tela de boas-vindas").click();
        harness.run_steps(2);
        assert!(!harness.state().is_welcome_open());
        assert!(harness
            .state()
            .welcome_banners
            .slots
            .iter()
            .all(Option::is_none));
    }
}
