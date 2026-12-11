//! Catálogo dos 11 temas visuais da interface Neoveg (§2.2), cobrindo as
//! quatro gerações (Clássico, Prata Intermediário, Escuro/Médio/Claro/Branco/Ardósia
//! e Moderno) e dois temas de Alto Contraste WCAG AAA (razão de contraste >= 7:1).

use eframe::egui;
use egui::{Color32, Stroke};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ThemeId {
    #[default]
    VegasEscuro,
    VegasModerno,
    VegasProfundo,
    VegasMedio,
    VegasPrata,
    VegasClaro,
    VegasClassico,
    VegasBranco,
    VegasArdosia,
    AltoContrasteEscuro,
    AltoContrasteClaro,
}

impl ThemeId {
    pub const ALL: [ThemeId; 11] = [
        ThemeId::VegasEscuro,
        ThemeId::VegasModerno,
        ThemeId::VegasProfundo,
        ThemeId::VegasMedio,
        ThemeId::VegasPrata,
        ThemeId::VegasClaro,
        ThemeId::VegasClassico,
        ThemeId::VegasBranco,
        ThemeId::VegasArdosia,
        ThemeId::AltoContrasteEscuro,
        ThemeId::AltoContrasteClaro,
    ];

    pub fn id(self) -> &'static str {
        match self {
            ThemeId::VegasEscuro => "vegas-escuro",
            ThemeId::VegasModerno => "vegas-moderno",
            ThemeId::VegasProfundo => "vegas-profundo",
            ThemeId::VegasMedio => "vegas-medio",
            ThemeId::VegasPrata => "vegas-prata",
            ThemeId::VegasClaro => "vegas-claro",
            ThemeId::VegasClassico => "vegas-classico",
            ThemeId::VegasBranco => "vegas-branco",
            ThemeId::VegasArdosia => "vegas-ardosia",
            ThemeId::AltoContrasteEscuro => "alto-contraste-escuro",
            ThemeId::AltoContrasteClaro => "alto-contraste-claro",
        }
    }

    pub fn label_in(self, lang: neoveg_common::Language) -> &'static str {
        let pt = match self {
            ThemeId::VegasEscuro => "VEGAS Escuro (padrão)",
            ThemeId::VegasModerno => "VEGAS Moderno (23+)",
            ThemeId::VegasProfundo => "VEGAS Profundo (Preto)",
            ThemeId::VegasMedio => "VEGAS Médio",
            ThemeId::VegasPrata => "VEGAS Prata (Intermediário)",
            ThemeId::VegasClaro => "VEGAS Claro (Clássico)",
            ThemeId::VegasClassico => "VEGAS Clássico (Cinza Quente)",
            ThemeId::VegasBranco => "VEGAS Branco",
            ThemeId::VegasArdosia => "VEGAS Ardósia Azul",
            ThemeId::AltoContrasteEscuro => "Alto Contraste AAA (Escuro)",
            ThemeId::AltoContrasteClaro => "Alto Contraste AAA (Claro)",
        };
        neoveg_common::tr(lang, pt)
    }

    pub fn label(self) -> &'static str {
        self.label_in(neoveg_common::Language::PtBr)
    }

    pub fn from_pref(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "vegas-moderno" | "moderno" | "modern" => ThemeId::VegasModerno,
            "vegas-profundo" | "deep" | "black" => ThemeId::VegasProfundo,
            "vegas-medio" | "medium" | "medio" => ThemeId::VegasMedio,
            "vegas-prata" | "silver" | "prata" => ThemeId::VegasPrata,
            "vegas-claro" | "light" | "claro" => ThemeId::VegasClaro,
            "vegas-classico" | "classic" | "classico" => ThemeId::VegasClassico,
            "vegas-branco" | "white" | "branco" => ThemeId::VegasBranco,
            "vegas-ardosia" | "slate" | "blue" => ThemeId::VegasArdosia,
            "alto-contraste-escuro" | "high-contrast-dark" | "aaa-dark" => {
                ThemeId::AltoContrasteEscuro
            }
            "alto-contraste-claro" | "high-contrast-light" | "aaa-light" => {
                ThemeId::AltoContrasteClaro
            }
            _ => ThemeId::VegasEscuro,
        }
    }

    pub fn is_high_contrast(self) -> bool {
        matches!(
            self,
            ThemeId::AltoContrasteEscuro | ThemeId::AltoContrasteClaro
        )
    }
}

/// Paleta semântica completa para interface e timeline.
#[derive(Clone, Debug)]
pub struct ThemeColors {
    pub dark_mode: bool,
    pub high_contrast: bool,
    pub panel_fill: Color32,
    pub window_fill: Color32,
    pub extreme_bg: Color32,
    pub widget_bg: Color32,
    pub widget_hover_bg: Color32,
    pub selection_bg: Color32,
    pub text_primary: Color32,
    pub text_muted: Color32,
    pub border: Color32,
    pub accent: Color32,
    pub timecode_fg: Color32,
    pub offline_fg: Color32,
    pub tl_bg: Color32,
    pub tl_header_bg: Color32,
    pub tl_header_sel: Color32,
    pub tl_header_idle: Color32,
    pub tl_loop_bar: Color32,
    pub tl_marker_bar: Color32,
    pub tl_ruler_bg: Color32,
    pub tl_grid_line: Color32,
    pub tl_lane_even: Color32,
    pub tl_lane_odd: Color32,
    pub tl_playhead_edit: Color32,
    pub tl_playhead_live: Color32,
    pub tl_loop_active: Color32,
    pub tl_loop_inactive: Color32,
    pub tl_marker: Color32,
    pub tl_region: Color32,
    pub tl_sel_band: Color32,
    pub tl_fade: Color32,
    pub tl_crossfade: Color32,
    pub tl_gain_line: Color32,
    pub tl_env_primary: Color32,
    pub tl_env_secondary: Color32,
    pub tl_event_border: Color32,
    pub tl_event_sel_border: Color32,
    pub tl_preview_bg: Color32,
    /// Fator da cor da trilha no corpo do evento (multiplica 0,62 quando o
    /// evento não está selecionado e 1,0 quando está). O VEGAS 15–22 usa o
    /// corpo apagado; o 23/2026, a cor da trilha cheia.
    pub tl_event_body_k: f32,
    /// Fator da cor da trilha na barra de nome do evento.
    pub tl_event_header_k: f32,
    /// Chanfros 3D sutis nos cabeçalhos e painéis, como nos temas antigos
    /// (Clássico v1–v7, Claro XP v8 e Prata v10–v14).
    pub classic_bevel: bool,
    /// Superfície da barra de menu e da barra de status.
    pub menu_bg: Color32,
    /// Superfície da barra de ferramentas principal, transporte e cabeçalhos de painel.
    pub toolbar_bg: Color32,
    /// Fundo da faixa de abas de painéis acoplados (dock).
    pub tab_bar_bg: Color32,
    /// Fundo da aba ativa no dock.
    pub tab_active_bg: Color32,
    /// Borda sutil para divisores internos de estúdio.
    pub border_subtle: Color32,
    /// Poço recuado dos medidores de pico/VU.
    pub meter_well: Color32,
    /// Faixa verde dos medidores LED.
    pub meter_green: Color32,
    /// Faixa amarela dos medidores LED.
    pub meter_yellow: Color32,
    /// Faixa laranja dos medidores LED.
    pub meter_orange: Color32,
    /// Faixa vermelha (clip) dos medidores LED.
    pub meter_red: Color32,
    /// Cor de destaque do botão de gravação.
    pub record_accent: Color32,
    /// Fundo do botão Mute ativo (M).
    pub mute_active: Color32,
    /// Fundo do botão Solo ativo (S).
    pub solo_active: Color32,
}

pub fn palette(id: ThemeId) -> ThemeColors {
    match id {
        ThemeId::VegasEscuro => ThemeColors {
            // Geração 15–22: hierarquia escura neutra de estúdio (#141414 → #242424)
            dark_mode: true,
            high_contrast: false,
            panel_fill: Color32::from_rgb(33, 33, 33),
            window_fill: Color32::from_rgb(35, 35, 35),
            extreme_bg: Color32::from_rgb(18, 18, 18),
            widget_bg: Color32::from_rgb(44, 44, 44),
            widget_hover_bg: Color32::from_rgb(56, 56, 56),
            selection_bg: Color32::from_rgb(28, 118, 210),
            text_primary: Color32::from_rgb(232, 234, 238),
            text_muted: Color32::from_rgb(164, 168, 176),
            border: Color32::from_rgb(48, 48, 48),
            accent: Color32::from_rgb(64, 166, 255),
            timecode_fg: Color32::from_rgb(236, 238, 242),
            offline_fg: Color32::from_rgb(228, 134, 114),
            tl_bg: Color32::from_rgb(25, 25, 25),
            tl_header_bg: Color32::from_rgb(33, 33, 33),
            tl_header_sel: Color32::from_rgb(44, 62, 84),
            tl_header_idle: Color32::from_rgb(33, 33, 33),
            tl_loop_bar: Color32::from_rgb(22, 22, 22),
            tl_marker_bar: Color32::from_rgb(23, 23, 23),
            tl_ruler_bg: Color32::from_rgb(31, 31, 31),
            tl_grid_line: Color32::from_rgb(44, 44, 44),
            tl_lane_even: Color32::from_rgb(29, 29, 29),
            tl_lane_odd: Color32::from_rgb(25, 25, 25),
            tl_playhead_edit: Color32::from_rgb(246, 246, 248),
            tl_playhead_live: Color32::from_rgb(240, 102, 74),
            tl_loop_active: Color32::from_rgb(56, 136, 216),
            tl_loop_inactive: Color32::from_rgb(72, 74, 84),
            tl_marker: Color32::from_rgb(232, 154, 58),
            tl_region: Color32::from_rgb(44, 174, 78),
            tl_sel_band: Color32::from_rgba_unmultiplied(56, 136, 216, 42),
            tl_fade: Color32::from_rgb(90, 152, 236),
            tl_crossfade: Color32::from_rgb(90, 175, 255),
            tl_gain_line: Color32::from_rgb(130, 235, 155),
            tl_env_primary: Color32::from_rgb(90, 118, 232),
            tl_env_secondary: Color32::from_rgb(240, 102, 74),
            tl_event_border: Color32::from_rgb(13, 13, 13),
            tl_event_sel_border: Color32::from_rgb(244, 198, 66),
            tl_preview_bg: Color32::from_rgb(10, 10, 10),
            tl_event_body_k: 0.55,
            tl_event_header_k: 0.9,
            classic_bevel: false,
            menu_bg: Color32::from_rgb(30, 30, 30),
            toolbar_bg: Color32::from_rgb(35, 35, 35),
            tab_bar_bg: Color32::from_rgb(24, 24, 24),
            tab_active_bg: Color32::from_rgb(36, 36, 36),
            border_subtle: Color32::from_rgb(38, 38, 38),
            meter_well: Color32::from_rgb(12, 12, 12),
            meter_green: Color32::from_rgb(28, 224, 62),
            meter_yellow: Color32::from_rgb(236, 214, 34),
            meter_orange: Color32::from_rgb(242, 138, 28),
            meter_red: Color32::from_rgb(238, 46, 36),
            record_accent: Color32::from_rgb(240, 102, 74),
            mute_active: Color32::from_rgb(214, 64, 56),
            solo_active: Color32::from_rgb(232, 178, 36),
        },
        ThemeId::VegasModerno => ThemeColors {
            // Geração 23/2026: carvão neutro limpo (#242424), régua escura,
            // prévia em #141414, seleção azul nítida e eventos com cor cheia
            dark_mode: true,
            high_contrast: false,
            panel_fill: Color32::from_rgb(36, 36, 36),
            window_fill: Color32::from_rgb(40, 40, 40),
            extreme_bg: Color32::from_rgb(18, 18, 18),
            widget_bg: Color32::from_rgb(48, 48, 48),
            widget_hover_bg: Color32::from_rgb(62, 62, 62),
            selection_bg: Color32::from_rgb(28, 118, 210),
            text_primary: Color32::from_rgb(238, 240, 244),
            text_muted: Color32::from_rgb(168, 172, 180),
            border: Color32::from_rgb(54, 54, 54),
            accent: Color32::from_rgb(84, 184, 255),
            timecode_fg: Color32::from_rgb(236, 238, 242),
            offline_fg: Color32::from_rgb(245, 118, 86),
            tl_bg: Color32::from_rgb(32, 32, 32),
            tl_header_bg: Color32::from_rgb(36, 36, 36),
            tl_header_sel: Color32::from_rgb(46, 68, 94),
            tl_header_idle: Color32::from_rgb(38, 38, 38),
            tl_loop_bar: Color32::from_rgb(28, 28, 28),
            tl_marker_bar: Color32::from_rgb(30, 30, 30),
            tl_ruler_bg: Color32::from_rgb(33, 33, 33),
            tl_grid_line: Color32::from_rgb(46, 46, 46),
            tl_lane_even: Color32::from_rgb(37, 37, 37),
            tl_lane_odd: Color32::from_rgb(33, 33, 33),
            tl_playhead_edit: Color32::from_rgb(244, 244, 248),
            tl_playhead_live: Color32::from_rgb(255, 112, 58),
            tl_loop_active: Color32::from_rgb(56, 146, 238),
            tl_loop_inactive: Color32::from_rgb(72, 74, 82),
            tl_marker: Color32::from_rgb(242, 144, 36),
            tl_region: Color32::from_rgb(56, 194, 102),
            tl_sel_band: Color32::from_rgba_unmultiplied(56, 146, 238, 42),
            tl_fade: Color32::from_rgb(252, 244, 142),
            tl_crossfade: Color32::from_rgb(74, 174, 255),
            tl_gain_line: Color32::from_rgb(112, 236, 152),
            tl_env_primary: Color32::from_rgb(74, 166, 255),
            tl_env_secondary: Color32::from_rgb(255, 106, 106),
            tl_event_border: Color32::from_gray(12),
            tl_event_sel_border: Color32::from_rgb(244, 202, 72),
            tl_preview_bg: Color32::from_rgb(14, 14, 14),
            tl_event_body_k: 1.35,
            tl_event_header_k: 1.45,
            classic_bevel: false,
            menu_bg: Color32::from_rgb(28, 28, 28),
            toolbar_bg: Color32::from_rgb(36, 36, 36),
            tab_bar_bg: Color32::from_rgb(24, 24, 24),
            tab_active_bg: Color32::from_rgb(40, 40, 40),
            border_subtle: Color32::from_rgb(44, 44, 44),
            meter_well: Color32::from_rgb(12, 12, 14),
            meter_green: Color32::from_rgb(28, 224, 62),
            meter_yellow: Color32::from_rgb(236, 214, 34),
            meter_orange: Color32::from_rgb(242, 138, 28),
            meter_red: Color32::from_rgb(238, 46, 36),
            record_accent: Color32::from_rgb(242, 98, 72),
            mute_active: Color32::from_rgb(216, 62, 54),
            solo_active: Color32::from_rgb(234, 180, 38),
        },
        ThemeId::VegasPrata => ThemeColors {
            // Cinza prata metálico neutro da geração Sony Intermediária (v10–v14):
            // painéis titânio, régua clara, trilhas densas e cabeçalho selecionado azul-aço
            dark_mode: false,
            high_contrast: false,
            panel_fill: Color32::from_rgb(160, 160, 162),
            window_fill: Color32::from_rgb(172, 172, 174),
            extreme_bg: Color32::from_rgb(232, 232, 234),
            widget_bg: Color32::from_rgb(150, 150, 154),
            widget_hover_bg: Color32::from_rgb(140, 154, 176),
            selection_bg: Color32::from_rgb(46, 94, 162),
            text_primary: Color32::from_rgb(14, 14, 16),
            text_muted: Color32::from_rgb(36, 38, 44),
            border: Color32::from_rgb(98, 100, 106),
            accent: Color32::from_rgb(24, 72, 148),
            timecode_fg: Color32::from_rgb(14, 16, 20),
            offline_fg: Color32::from_rgb(156, 28, 12),
            tl_bg: Color32::from_rgb(138, 138, 140),
            tl_header_bg: Color32::from_rgb(164, 164, 166),
            tl_header_sel: Color32::from_rgb(132, 160, 194),
            tl_header_idle: Color32::from_rgb(170, 170, 172),
            tl_loop_bar: Color32::from_rgb(144, 144, 148),
            tl_marker_bar: Color32::from_rgb(158, 158, 162),
            tl_ruler_bg: Color32::from_rgb(210, 210, 212),
            tl_grid_line: Color32::from_rgb(116, 118, 122),
            tl_lane_even: Color32::from_rgb(150, 150, 152),
            tl_lane_odd: Color32::from_rgb(140, 140, 142),
            tl_playhead_edit: Color32::from_rgb(122, 14, 8),
            tl_playhead_live: Color32::from_rgb(158, 22, 10),
            tl_loop_active: Color32::from_rgb(44, 92, 168),
            tl_loop_inactive: Color32::from_rgb(96, 100, 110),
            tl_marker: Color32::from_rgb(184, 86, 12),
            tl_region: Color32::from_rgb(20, 112, 46),
            tl_sel_band: Color32::from_rgba_unmultiplied(44, 92, 168, 48),
            tl_fade: Color32::from_rgb(122, 82, 0),
            tl_crossfade: Color32::from_rgb(18, 62, 178),
            tl_gain_line: Color32::from_rgb(16, 104, 48),
            tl_env_primary: Color32::from_rgb(20, 74, 168),
            tl_env_secondary: Color32::from_rgb(168, 28, 28),
            tl_event_border: Color32::from_rgb(56, 60, 68),
            tl_event_sel_border: Color32::from_rgb(16, 46, 112),
            tl_preview_bg: Color32::from_rgb(20, 22, 26),
            tl_event_body_k: 0.55,
            tl_event_header_k: 0.9,
            classic_bevel: true,
            menu_bg: Color32::from_rgb(178, 178, 180),
            toolbar_bg: Color32::from_rgb(166, 166, 168),
            tab_bar_bg: Color32::from_rgb(140, 140, 144),
            tab_active_bg: Color32::from_rgb(170, 170, 172),
            border_subtle: Color32::from_rgb(124, 126, 132),
            meter_well: Color32::from_rgb(18, 20, 24),
            meter_green: Color32::from_rgb(28, 212, 60),
            meter_yellow: Color32::from_rgb(232, 206, 30),
            meter_orange: Color32::from_rgb(238, 132, 24),
            meter_red: Color32::from_rgb(232, 42, 34),
            record_accent: Color32::from_rgb(196, 44, 28),
            mute_active: Color32::from_rgb(186, 42, 36),
            solo_active: Color32::from_rgb(212, 154, 18),
        },
        ThemeId::VegasClassico => ThemeColors {
            // Cinza clássico da geração 1.0–7.0 com chanfros 3D, seleção marinho
            // e visor de tempo escuro de alto contraste
            dark_mode: false,
            high_contrast: false,
            panel_fill: Color32::from_rgb(204, 202, 196),
            window_fill: Color32::from_rgb(214, 212, 206),
            extreme_bg: Color32::WHITE,
            widget_bg: Color32::from_rgb(212, 208, 200),
            widget_hover_bg: Color32::from_rgb(194, 198, 208),
            selection_bg: Color32::from_rgb(10, 36, 106),
            text_primary: Color32::from_rgb(14, 14, 16),
            text_muted: Color32::from_rgb(54, 54, 58),
            border: Color32::from_rgb(128, 128, 128),
            accent: Color32::from_rgb(16, 60, 146),
            timecode_fg: Color32::from_rgb(14, 14, 16),
            offline_fg: Color32::from_rgb(172, 34, 16),
            tl_bg: Color32::from_rgb(192, 192, 192),
            tl_header_bg: Color32::from_rgb(208, 204, 196),
            tl_header_sel: Color32::from_rgb(158, 178, 210),
            tl_header_idle: Color32::from_rgb(214, 210, 202),
            tl_loop_bar: Color32::from_rgb(184, 182, 176),
            tl_marker_bar: Color32::from_rgb(198, 196, 190),
            tl_ruler_bg: Color32::from_rgb(222, 220, 214),
            tl_grid_line: Color32::from_rgb(156, 156, 156),
            tl_lane_even: Color32::from_rgb(202, 200, 196),
            tl_lane_odd: Color32::from_rgb(192, 190, 186),
            tl_playhead_edit: Color32::from_rgb(192, 42, 20),
            tl_playhead_live: Color32::from_rgb(208, 30, 18),
            tl_loop_active: Color32::from_rgb(24, 76, 162),
            tl_loop_inactive: Color32::from_rgb(112, 110, 106),
            tl_marker: Color32::from_rgb(192, 38, 28),
            tl_region: Color32::from_rgb(22, 118, 48),
            tl_sel_band: Color32::from_rgba_unmultiplied(10, 36, 106, 40),
            tl_fade: Color32::from_rgb(142, 92, 0),
            tl_crossfade: Color32::from_rgb(18, 66, 202),
            tl_gain_line: Color32::from_rgb(18, 114, 52),
            tl_env_primary: Color32::from_rgb(20, 82, 184),
            tl_env_secondary: Color32::from_rgb(184, 34, 34),
            tl_event_border: Color32::from_rgb(68, 66, 62),
            tl_event_sel_border: Color32::from_rgb(10, 36, 106),
            tl_preview_bg: Color32::from_rgb(18, 18, 20),
            tl_event_body_k: 0.55,
            tl_event_header_k: 0.9,
            classic_bevel: true,
            menu_bg: Color32::from_rgb(216, 214, 208),
            toolbar_bg: Color32::from_rgb(208, 206, 200),
            tab_bar_bg: Color32::from_rgb(184, 182, 176),
            tab_active_bg: Color32::from_rgb(212, 210, 204),
            border_subtle: Color32::from_rgb(164, 162, 156),
            meter_well: Color32::from_rgb(18, 18, 20),
            meter_green: Color32::from_rgb(28, 212, 60),
            meter_yellow: Color32::from_rgb(232, 206, 30),
            meter_orange: Color32::from_rgb(238, 132, 24),
            meter_red: Color32::from_rgb(232, 42, 34),
            record_accent: Color32::from_rgb(192, 42, 24),
            mute_active: Color32::from_rgb(184, 40, 34),
            solo_active: Color32::from_rgb(208, 150, 16),
        },
        ThemeId::VegasBranco => ThemeColors {
            // Superfície branca limpa (equivalente ao Interface Type: White)
            dark_mode: false,
            high_contrast: false,
            panel_fill: Color32::from_rgb(245, 246, 248),
            window_fill: Color32::from_rgb(252, 253, 255),
            extreme_bg: Color32::WHITE,
            widget_bg: Color32::from_rgb(232, 235, 240),
            widget_hover_bg: Color32::from_rgb(214, 222, 234),
            selection_bg: Color32::from_rgb(32, 102, 196),
            text_primary: Color32::from_rgb(20, 22, 28),
            text_muted: Color32::from_rgb(72, 76, 86),
            border: Color32::from_rgb(196, 202, 212),
            accent: Color32::from_rgb(20, 92, 186),
            timecode_fg: Color32::from_rgb(20, 22, 28),
            offline_fg: Color32::from_rgb(184, 38, 18),
            tl_bg: Color32::from_rgb(234, 236, 242),
            tl_header_bg: Color32::from_rgb(242, 244, 248),
            tl_header_sel: Color32::from_rgb(202, 220, 246),
            tl_header_idle: Color32::from_rgb(248, 249, 252),
            tl_loop_bar: Color32::from_rgb(226, 229, 236),
            tl_marker_bar: Color32::from_rgb(236, 238, 244),
            tl_ruler_bg: Color32::from_rgb(248, 250, 253),
            tl_grid_line: Color32::from_rgb(210, 214, 224),
            tl_lane_even: Color32::from_rgb(238, 240, 244),
            tl_lane_odd: Color32::from_rgb(246, 247, 250),
            tl_playhead_edit: Color32::from_rgb(186, 52, 0),
            tl_playhead_live: Color32::from_rgb(206, 36, 20),
            tl_loop_active: Color32::from_rgb(32, 102, 196),
            tl_loop_inactive: Color32::from_rgb(148, 154, 168),
            tl_marker: Color32::from_rgb(196, 98, 10),
            tl_region: Color32::from_rgb(20, 128, 54),
            tl_sel_band: Color32::from_rgba_unmultiplied(32, 102, 196, 38),
            tl_fade: Color32::from_rgb(154, 104, 0),
            tl_crossfade: Color32::from_rgb(18, 76, 214),
            tl_gain_line: Color32::from_rgb(18, 128, 60),
            tl_env_primary: Color32::from_rgb(22, 92, 196),
            tl_env_secondary: Color32::from_rgb(196, 38, 38),
            tl_event_border: Color32::from_rgb(112, 118, 130),
            tl_event_sel_border: Color32::from_rgb(14, 48, 126),
            tl_preview_bg: Color32::from_rgb(18, 20, 24),
            tl_event_body_k: 0.55,
            tl_event_header_k: 0.9,
            classic_bevel: false,
            menu_bg: Color32::from_rgb(250, 251, 253),
            toolbar_bg: Color32::from_rgb(242, 244, 248),
            tab_bar_bg: Color32::from_rgb(229, 232, 239),
            tab_active_bg: Color32::from_rgb(250, 251, 254),
            border_subtle: Color32::from_rgb(214, 219, 228),
            meter_well: Color32::from_rgb(20, 22, 26),
            meter_green: Color32::from_rgb(26, 206, 58),
            meter_yellow: Color32::from_rgb(230, 202, 28),
            meter_orange: Color32::from_rgb(236, 128, 22),
            meter_red: Color32::from_rgb(228, 40, 32),
            record_accent: Color32::from_rgb(202, 46, 28),
            mute_active: Color32::from_rgb(192, 44, 38),
            solo_active: Color32::from_rgb(216, 158, 20),
        },
        ThemeId::VegasProfundo => ThemeColors {
            dark_mode: true,
            high_contrast: false,
            panel_fill: Color32::from_rgb(22, 23, 26),
            window_fill: Color32::from_rgb(28, 29, 34),
            extreme_bg: Color32::from_rgb(12, 12, 14),
            widget_bg: Color32::from_rgb(38, 40, 46),
            widget_hover_bg: Color32::from_rgb(56, 59, 68),
            selection_bg: Color32::from_rgb(48, 102, 185),
            text_primary: Color32::from_rgb(226, 228, 232),
            text_muted: Color32::from_rgb(155, 160, 170),
            border: Color32::from_rgb(64, 66, 76),
            accent: Color32::from_rgb(110, 195, 255),
            timecode_fg: Color32::from_rgb(226, 230, 236),
            offline_fg: Color32::from_rgb(245, 120, 80),
            tl_bg: Color32::from_rgb(18, 19, 22),
            tl_header_bg: Color32::from_rgb(24, 25, 29),
            tl_header_sel: Color32::from_rgb(42, 56, 76),
            tl_header_idle: Color32::from_rgb(31, 32, 37),
            tl_loop_bar: Color32::from_rgb(16, 16, 19),
            tl_marker_bar: Color32::from_rgb(22, 22, 26),
            tl_ruler_bg: Color32::from_rgb(33, 34, 39),
            tl_grid_line: Color32::from_rgb(30, 31, 36),
            tl_lane_even: Color32::from_rgb(26, 28, 34),
            tl_lane_odd: Color32::from_rgb(20, 21, 25),
            tl_playhead_edit: Color32::from_rgb(255, 215, 85),
            tl_playhead_live: Color32::from_rgb(255, 110, 55),
            tl_loop_active: Color32::from_rgb(80, 138, 225),
            tl_loop_inactive: Color32::from_rgb(68, 70, 82),
            tl_marker: Color32::from_rgb(235, 155, 45),
            tl_region: Color32::from_rgb(70, 185, 100),
            tl_sel_band: Color32::from_rgba_unmultiplied(80, 130, 215, 45),
            tl_fade: Color32::from_rgb(255, 245, 150),
            tl_crossfade: Color32::from_rgb(85, 175, 255),
            tl_gain_line: Color32::from_rgb(120, 235, 150),
            tl_env_primary: Color32::from_rgb(85, 165, 255),
            tl_env_secondary: Color32::from_rgb(255, 105, 105),
            tl_event_border: Color32::from_gray(8),
            tl_event_sel_border: Color32::from_rgb(244, 204, 82),
            tl_preview_bg: Color32::from_rgb(8, 8, 10),
            tl_event_body_k: 0.55,
            tl_event_header_k: 0.9,
            classic_bevel: false,
            menu_bg: Color32::from_rgb(16, 17, 20),
            toolbar_bg: Color32::from_rgb(24, 25, 29),
            tab_bar_bg: Color32::from_rgb(14, 15, 18),
            tab_active_bg: Color32::from_rgb(28, 29, 34),
            border_subtle: Color32::from_rgb(36, 38, 44),
            meter_well: Color32::from_rgb(8, 8, 10),
            meter_green: Color32::from_rgb(28, 224, 62),
            meter_yellow: Color32::from_rgb(236, 214, 34),
            meter_orange: Color32::from_rgb(242, 138, 28),
            meter_red: Color32::from_rgb(238, 46, 36),
            record_accent: Color32::from_rgb(240, 96, 68),
            mute_active: Color32::from_rgb(212, 58, 52),
            solo_active: Color32::from_rgb(232, 178, 36),
        },
        ThemeId::VegasMedio => ThemeColors {
            // Cinza-estúdio neutro (Interface Type: Medium do VEGAS Pro 15–23)
            dark_mode: true,
            high_contrast: false,
            panel_fill: Color32::from_rgb(74, 74, 74),
            window_fill: Color32::from_rgb(80, 80, 80),
            extreme_bg: Color32::from_rgb(46, 46, 46),
            widget_bg: Color32::from_rgb(90, 90, 90),
            widget_hover_bg: Color32::from_rgb(106, 106, 106),
            selection_bg: Color32::from_rgb(31, 116, 206),
            text_primary: Color32::from_rgb(244, 244, 246),
            text_muted: Color32::from_rgb(214, 214, 218),
            border: Color32::from_rgb(112, 112, 114),
            accent: Color32::from_rgb(120, 202, 255),
            timecode_fg: Color32::from_rgb(242, 242, 244),
            offline_fg: Color32::from_rgb(255, 145, 105),
            tl_bg: Color32::from_rgb(60, 60, 60),
            tl_header_bg: Color32::from_rgb(72, 72, 72),
            tl_header_sel: Color32::from_rgb(76, 94, 116),
            tl_header_idle: Color32::from_rgb(76, 76, 76),
            tl_loop_bar: Color32::from_rgb(52, 52, 52),
            tl_marker_bar: Color32::from_rgb(58, 58, 58),
            tl_ruler_bg: Color32::from_rgb(82, 82, 82),
            tl_grid_line: Color32::from_rgb(72, 72, 72),
            tl_lane_even: Color32::from_rgb(68, 68, 68),
            tl_lane_odd: Color32::from_rgb(62, 62, 62),
            tl_playhead_edit: Color32::from_rgb(255, 232, 112),
            tl_playhead_live: Color32::from_rgb(255, 125, 65),
            tl_loop_active: Color32::from_rgb(86, 148, 228),
            tl_loop_inactive: Color32::from_rgb(112, 112, 116),
            tl_marker: Color32::from_rgb(245, 165, 55),
            tl_region: Color32::from_rgb(80, 195, 105),
            tl_sel_band: Color32::from_rgba_unmultiplied(86, 148, 228, 48),
            tl_fade: Color32::from_rgb(255, 250, 165),
            tl_crossfade: Color32::from_rgb(100, 185, 255),
            tl_gain_line: Color32::from_rgb(145, 245, 165),
            tl_env_primary: Color32::from_rgb(100, 175, 255),
            tl_env_secondary: Color32::from_rgb(255, 120, 120),
            tl_event_border: Color32::from_gray(24),
            tl_event_sel_border: Color32::from_rgb(250, 214, 84),
            tl_preview_bg: Color32::from_rgb(18, 18, 18),
            tl_event_body_k: 0.55,
            tl_event_header_k: 0.9,
            classic_bevel: false,
            menu_bg: Color32::from_rgb(62, 62, 62),
            toolbar_bg: Color32::from_rgb(76, 76, 76),
            tab_bar_bg: Color32::from_rgb(56, 56, 56),
            tab_active_bg: Color32::from_rgb(82, 82, 82),
            border_subtle: Color32::from_rgb(88, 88, 90),
            meter_well: Color32::from_rgb(16, 16, 16),
            meter_green: Color32::from_rgb(32, 224, 68),
            meter_yellow: Color32::from_rgb(240, 218, 40),
            meter_orange: Color32::from_rgb(244, 142, 34),
            meter_red: Color32::from_rgb(242, 52, 42),
            record_accent: Color32::from_rgb(244, 108, 78),
            mute_active: Color32::from_rgb(216, 66, 58),
            solo_active: Color32::from_rgb(236, 184, 42),
        },
        ThemeId::VegasClaro => ThemeColors {
            // Bege/creme quente clássico da geração v8 (estilo Windows XP) com
            // listas claras e seleção azul vibrante
            dark_mode: false,
            high_contrast: false,
            panel_fill: Color32::from_rgb(236, 233, 216),
            window_fill: Color32::from_rgb(242, 240, 228),
            extreme_bg: Color32::WHITE,
            widget_bg: Color32::from_rgb(224, 220, 204),
            widget_hover_bg: Color32::from_rgb(206, 216, 234),
            selection_bg: Color32::from_rgb(0, 84, 228),
            text_primary: Color32::from_rgb(18, 20, 24),
            text_muted: Color32::from_rgb(60, 62, 68),
            border: Color32::from_rgb(152, 148, 134),
            accent: Color32::from_rgb(0, 72, 188),
            timecode_fg: Color32::from_rgb(18, 20, 24),
            offline_fg: Color32::from_rgb(180, 40, 18),
            tl_bg: Color32::from_rgb(220, 217, 202),
            tl_header_bg: Color32::from_rgb(232, 229, 214),
            tl_header_sel: Color32::from_rgb(178, 204, 238),
            tl_header_idle: Color32::from_rgb(238, 235, 220),
            tl_loop_bar: Color32::from_rgb(208, 204, 188),
            tl_marker_bar: Color32::from_rgb(220, 216, 200),
            tl_ruler_bg: Color32::from_rgb(244, 242, 232),
            tl_grid_line: Color32::from_rgb(186, 182, 168),
            tl_lane_even: Color32::from_rgb(228, 225, 212),
            tl_lane_odd: Color32::from_rgb(218, 215, 200),
            tl_playhead_edit: Color32::from_rgb(188, 68, 0),
            tl_playhead_live: Color32::from_rgb(205, 38, 20),
            tl_loop_active: Color32::from_rgb(0, 84, 228),
            tl_loop_inactive: Color32::from_rgb(124, 126, 136),
            tl_marker: Color32::from_rgb(180, 92, 10),
            tl_region: Color32::from_rgb(20, 120, 48),
            tl_sel_band: Color32::from_rgba_unmultiplied(0, 84, 228, 38),
            tl_fade: Color32::from_rgb(155, 110, 0),
            tl_crossfade: Color32::from_rgb(18, 72, 210),
            tl_gain_line: Color32::from_rgb(18, 125, 58),
            tl_env_primary: Color32::from_rgb(20, 90, 195),
            tl_env_secondary: Color32::from_rgb(195, 40, 40),
            tl_event_border: Color32::from_rgb(80, 80, 74),
            tl_event_sel_border: Color32::from_rgb(0, 56, 160),
            tl_preview_bg: Color32::from_rgb(20, 22, 26),
            tl_event_body_k: 0.55,
            tl_event_header_k: 0.9,
            classic_bevel: true,
            menu_bg: Color32::from_rgb(242, 240, 228),
            toolbar_bg: Color32::from_rgb(236, 233, 216),
            tab_bar_bg: Color32::from_rgb(214, 210, 194),
            tab_active_bg: Color32::from_rgb(240, 238, 224),
            border_subtle: Color32::from_rgb(186, 182, 168),
            meter_well: Color32::from_rgb(20, 22, 26),
            meter_green: Color32::from_rgb(26, 208, 58),
            meter_yellow: Color32::from_rgb(230, 204, 28),
            meter_orange: Color32::from_rgb(236, 130, 24),
            meter_red: Color32::from_rgb(228, 42, 34),
            record_accent: Color32::from_rgb(196, 44, 24),
            mute_active: Color32::from_rgb(186, 42, 34),
            solo_active: Color32::from_rgb(212, 154, 18),
        },
        ThemeId::VegasArdosia => ThemeColors {
            dark_mode: true,
            high_contrast: false,
            panel_fill: Color32::from_rgb(31, 38, 49),
            window_fill: Color32::from_rgb(37, 45, 58),
            extreme_bg: Color32::from_rgb(19, 24, 32),
            widget_bg: Color32::from_rgb(46, 56, 72),
            widget_hover_bg: Color32::from_rgb(60, 74, 96),
            selection_bg: Color32::from_rgb(55, 126, 205),
            text_primary: Color32::from_rgb(230, 236, 245),
            text_muted: Color32::from_rgb(170, 182, 200),
            border: Color32::from_rgb(72, 86, 108),
            accent: Color32::from_rgb(105, 205, 245),
            timecode_fg: Color32::from_rgb(230, 236, 245),
            offline_fg: Color32::from_rgb(250, 130, 95),
            tl_bg: Color32::from_rgb(24, 30, 40),
            tl_header_bg: Color32::from_rgb(29, 36, 48),
            tl_header_sel: Color32::from_rgb(52, 68, 92),
            tl_header_idle: Color32::from_rgb(38, 47, 61),
            tl_loop_bar: Color32::from_rgb(22, 27, 36),
            tl_marker_bar: Color32::from_rgb(28, 35, 46),
            tl_ruler_bg: Color32::from_rgb(40, 49, 64),
            tl_grid_line: Color32::from_rgb(38, 46, 60),
            tl_lane_even: Color32::from_rgb(34, 42, 54),
            tl_lane_odd: Color32::from_rgb(27, 34, 44),
            tl_playhead_edit: Color32::from_rgb(255, 222, 95),
            tl_playhead_live: Color32::from_rgb(255, 120, 68),
            tl_loop_active: Color32::from_rgb(76, 152, 232),
            tl_loop_inactive: Color32::from_rgb(76, 90, 114),
            tl_marker: Color32::from_rgb(238, 162, 52),
            tl_region: Color32::from_rgb(72, 188, 130),
            tl_sel_band: Color32::from_rgba_unmultiplied(80, 150, 230, 42),
            tl_fade: Color32::from_rgb(250, 248, 165),
            tl_crossfade: Color32::from_rgb(95, 190, 255),
            tl_gain_line: Color32::from_rgb(120, 238, 180),
            tl_env_primary: Color32::from_rgb(95, 185, 255),
            tl_env_secondary: Color32::from_rgb(255, 115, 120),
            tl_event_border: Color32::from_rgb(14, 18, 24),
            tl_event_sel_border: Color32::from_rgb(246, 208, 86),
            tl_preview_bg: Color32::from_rgb(12, 16, 22),
            tl_event_body_k: 0.55,
            tl_event_header_k: 0.9,
            classic_bevel: false,
            menu_bg: Color32::from_rgb(25, 31, 41),
            toolbar_bg: Color32::from_rgb(34, 42, 54),
            tab_bar_bg: Color32::from_rgb(21, 26, 35),
            tab_active_bg: Color32::from_rgb(37, 45, 58),
            border_subtle: Color32::from_rgb(46, 56, 72),
            meter_well: Color32::from_rgb(12, 16, 22),
            meter_green: Color32::from_rgb(32, 224, 96),
            meter_yellow: Color32::from_rgb(238, 216, 40),
            meter_orange: Color32::from_rgb(244, 140, 32),
            meter_red: Color32::from_rgb(240, 52, 46),
            record_accent: Color32::from_rgb(244, 104, 78),
            mute_active: Color32::from_rgb(214, 64, 58),
            solo_active: Color32::from_rgb(236, 184, 44),
        },
        ThemeId::AltoContrasteEscuro => ThemeColors {
            // Contraste WCAG AAA >= 7:1 sobre #000000 / #0A0A0A
            dark_mode: true,
            high_contrast: true,
            panel_fill: Color32::BLACK,
            window_fill: Color32::from_rgb(10, 10, 10),
            extreme_bg: Color32::BLACK,
            widget_bg: Color32::from_rgb(18, 18, 18),
            widget_hover_bg: Color32::from_rgb(38, 38, 38),
            selection_bg: Color32::from_rgb(0, 82, 170),
            text_primary: Color32::WHITE,
            text_muted: Color32::from_rgb(218, 218, 218),
            border: Color32::WHITE,
            accent: Color32::from_rgb(255, 230, 0),
            timecode_fg: Color32::WHITE,
            offline_fg: Color32::from_rgb(255, 130, 110),
            tl_bg: Color32::BLACK,
            tl_header_bg: Color32::BLACK,
            tl_header_sel: Color32::from_rgb(0, 64, 140),
            tl_header_idle: Color32::from_rgb(16, 16, 16),
            tl_loop_bar: Color32::BLACK,
            tl_marker_bar: Color32::from_rgb(10, 10, 10),
            tl_ruler_bg: Color32::from_rgb(18, 18, 18),
            tl_grid_line: Color32::from_rgb(90, 90, 90),
            tl_lane_even: Color32::from_rgb(12, 12, 12),
            tl_lane_odd: Color32::BLACK,
            tl_playhead_edit: Color32::from_rgb(255, 235, 0),
            tl_playhead_live: Color32::from_rgb(0, 240, 255),
            tl_loop_active: Color32::from_rgb(0, 220, 255),
            tl_loop_inactive: Color32::from_rgb(170, 170, 170),
            tl_marker: Color32::from_rgb(255, 215, 0),
            tl_region: Color32::from_rgb(110, 255, 120),
            tl_sel_band: Color32::from_rgba_unmultiplied(0, 220, 255, 55),
            tl_fade: Color32::from_rgb(255, 240, 0),
            tl_crossfade: Color32::from_rgb(0, 235, 255),
            tl_gain_line: Color32::from_rgb(120, 255, 130),
            tl_env_primary: Color32::from_rgb(0, 225, 255),
            tl_env_secondary: Color32::from_rgb(255, 130, 130),
            tl_event_border: Color32::WHITE,
            tl_event_sel_border: Color32::from_rgb(255, 235, 0),
            tl_preview_bg: Color32::BLACK,
            tl_event_body_k: 0.55,
            tl_event_header_k: 0.9,
            classic_bevel: false,
            menu_bg: Color32::BLACK,
            toolbar_bg: Color32::from_rgb(10, 10, 10),
            tab_bar_bg: Color32::BLACK,
            tab_active_bg: Color32::from_rgb(0, 82, 170),
            border_subtle: Color32::WHITE,
            meter_well: Color32::BLACK,
            meter_green: Color32::from_rgb(0, 255, 80),
            meter_yellow: Color32::from_rgb(255, 240, 0),
            meter_orange: Color32::from_rgb(255, 160, 0),
            meter_red: Color32::from_rgb(255, 60, 60),
            record_accent: Color32::from_rgb(255, 90, 90),
            mute_active: Color32::from_rgb(168, 0, 0),
            solo_active: Color32::from_rgb(255, 230, 0),
        },
        ThemeId::AltoContrasteClaro => ThemeColors {
            // Contraste WCAG AAA >= 7:1 sobre #FFFFFF / #F4F4F4
            dark_mode: false,
            high_contrast: true,
            panel_fill: Color32::WHITE,
            window_fill: Color32::from_rgb(246, 246, 246),
            extreme_bg: Color32::WHITE,
            widget_bg: Color32::from_rgb(236, 236, 236),
            widget_hover_bg: Color32::from_rgb(212, 222, 242),
            selection_bg: Color32::from_rgb(0, 52, 148),
            text_primary: Color32::BLACK,
            text_muted: Color32::from_rgb(35, 35, 35),
            border: Color32::BLACK,
            accent: Color32::from_rgb(0, 42, 132),
            timecode_fg: Color32::BLACK,
            offline_fg: Color32::from_rgb(148, 0, 0),
            tl_bg: Color32::WHITE,
            tl_header_bg: Color32::WHITE,
            tl_header_sel: Color32::from_rgb(185, 210, 250),
            tl_header_idle: Color32::from_rgb(242, 242, 242),
            tl_loop_bar: Color32::from_rgb(245, 245, 245),
            tl_marker_bar: Color32::from_rgb(238, 238, 238),
            tl_ruler_bg: Color32::from_rgb(232, 232, 232),
            tl_grid_line: Color32::from_rgb(130, 130, 130),
            tl_lane_even: Color32::from_rgb(246, 246, 246),
            tl_lane_odd: Color32::WHITE,
            tl_playhead_edit: Color32::from_rgb(135, 0, 0),
            tl_playhead_live: Color32::from_rgb(0, 45, 150),
            tl_loop_active: Color32::from_rgb(0, 52, 148),
            tl_loop_inactive: Color32::from_rgb(75, 75, 75),
            tl_marker: Color32::from_rgb(130, 52, 0),
            tl_region: Color32::from_rgb(0, 92, 24),
            tl_sel_band: Color32::from_rgba_unmultiplied(0, 52, 148, 45),
            tl_fade: Color32::from_rgb(120, 62, 0),
            tl_crossfade: Color32::from_rgb(0, 38, 160),
            tl_gain_line: Color32::from_rgb(0, 92, 24),
            tl_env_primary: Color32::from_rgb(0, 48, 145),
            tl_env_secondary: Color32::from_rgb(150, 0, 0),
            tl_event_border: Color32::BLACK,
            tl_event_sel_border: Color32::from_rgb(160, 0, 0),
            tl_preview_bg: Color32::BLACK,
            tl_event_body_k: 0.55,
            tl_event_header_k: 0.9,
            classic_bevel: false,
            menu_bg: Color32::WHITE,
            toolbar_bg: Color32::from_rgb(244, 244, 244),
            tab_bar_bg: Color32::from_rgb(236, 236, 236),
            tab_active_bg: Color32::from_rgb(0, 52, 148),
            border_subtle: Color32::BLACK,
            meter_well: Color32::from_rgb(16, 16, 16),
            meter_green: Color32::from_rgb(0, 210, 60),
            meter_yellow: Color32::from_rgb(240, 200, 0),
            meter_orange: Color32::from_rgb(240, 120, 0),
            meter_red: Color32::from_rgb(230, 30, 30),
            record_accent: Color32::from_rgb(168, 0, 0),
            mute_active: Color32::from_rgb(168, 0, 0),
            solo_active: Color32::from_rgb(255, 224, 0),
        },
    }
}

/// Aplica o tema escolhido ao contexto `egui` e devolve a paleta semântica.
pub fn apply_theme(ctx: &egui::Context, id: ThemeId) -> ThemeColors {
    let c = palette(id);
    let mut v = if c.dark_mode {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    let sel_fg = contrast_on(c.selection_bg);
    // alça retangular nos faders e controles deslizantes, como no VEGAS Pro
    // (antes era redonda): na vertical vira uma tampa larga e baixa
    v.handle_shape = egui::style::HandleShape::Rect { aspect_ratio: 0.55 };
    v.panel_fill = c.panel_fill;
    v.window_fill = c.window_fill;
    v.faint_bg_color = c.tl_header_bg;
    v.extreme_bg_color = c.extreme_bg;
    v.override_text_color = None;
    v.selection.bg_fill = c.selection_bg;
    v.selection.stroke = Stroke::new(if c.high_contrast { 1.5_f32 } else { 1.0_f32 }, sel_fg);

    let border_w = if c.high_contrast { 1.5_f32 } else { 1.0_f32 };
    let cr = if c.high_contrast { 0.into() } else { 2.into() };

    v.widgets.noninteractive.bg_fill = c.panel_fill;
    v.widgets.noninteractive.bg_stroke = Stroke::new(border_w, c.border_subtle);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, c.text_primary);
    v.widgets.noninteractive.corner_radius = cr;

    v.widgets.inactive.bg_fill = c.widget_bg;
    v.widgets.inactive.weak_bg_fill = if c.high_contrast {
        c.widget_bg
    } else {
        Color32::TRANSPARENT
    };
    v.widgets.inactive.bg_stroke = if c.high_contrast {
        Stroke::new(border_w, c.border)
    } else {
        Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(c.border.r(), c.border.g(), c.border.b(), 150),
        )
    };
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, c.text_primary);
    v.widgets.inactive.corner_radius = cr;

    v.widgets.hovered.bg_fill = c.widget_hover_bg;
    v.widgets.hovered.weak_bg_fill = c.widget_hover_bg;
    v.widgets.hovered.bg_stroke = Stroke::new(border_w, c.accent);
    v.widgets.hovered.fg_stroke = Stroke::new(1.5_f32, c.text_primary);
    v.widgets.hovered.corner_radius = cr;

    // No egui, `Visuals::strong_text_color()` lê `widgets.active.fg_stroke.color`.
    // Sempre usar `c.text_primary` aqui garante que rótulos `.strong()` tenham
    // contraste pleno sobre `panel_fill` em todos os 11 temas (inclusive escuros
    // com seleção clara como `VegasModerno` e todos os temas claros).
    let min_active_ratio = if c.high_contrast { 7.0 } else { 4.5 };
    let active_bg = if c.dark_mode {
        if contrast_ratio(c.text_primary, c.selection_bg) >= min_active_ratio {
            c.selection_bg
        } else {
            c.tl_header_sel
        }
    } else if c.high_contrast {
        Color32::from_rgb(196, 212, 240)
    } else {
        c.tl_header_sel
    };
    v.widgets.active.bg_fill = active_bg;
    v.widgets.active.weak_bg_fill = active_bg;
    v.widgets.active.bg_stroke = Stroke::new(border_w, if c.dark_mode { sel_fg } else { c.accent });
    v.widgets.active.fg_stroke = Stroke::new(1.5_f32, c.text_primary);
    v.widgets.active.corner_radius = cr;

    v.widgets.open.bg_fill = c.widget_hover_bg;
    v.widgets.open.bg_stroke = Stroke::new(border_w, c.accent);
    v.widgets.open.fg_stroke = Stroke::new(1.0_f32, c.text_primary);
    v.widgets.open.corner_radius = cr;

    v.window_corner_radius = if c.high_contrast { 0.into() } else { 2.into() };
    v.menu_corner_radius = if c.high_contrast { 0.into() } else { 2.into() };
    v.window_stroke = Stroke::new(border_w, c.border);
    v.window_highlight_topmost = true;
    v.popup_shadow = if c.high_contrast {
        egui::Shadow::NONE
    } else {
        egui::Shadow {
            offset: [0, 3],
            blur: 8,
            spread: 0,
            color: Color32::from_black_alpha(if c.dark_mode { 150 } else { 70 }),
        }
    };

    ctx.set_visuals(v);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(4.0, 3.0);
    style.spacing.button_padding = egui::vec2(5.0, 2.0);
    style.spacing.window_margin = egui::Margin::same(5);
    style.spacing.indent = 14.0;
    style.spacing.interact_size = egui::vec2(16.0, 16.0);
    style.spacing.scroll = egui::style::ScrollStyle {
        bar_width: 10.0,
        ..egui::style::ScrollStyle::solid()
    };
    ctx.set_style(style);
    c
}

/// Escolhe branco ou preto conforme a maior razão de contraste WCAG 2.1 contra `bg`.
pub fn contrast_on(bg: Color32) -> Color32 {
    if contrast_ratio(Color32::WHITE, bg) >= contrast_ratio(Color32::BLACK, bg) {
        Color32::WHITE
    } else {
        Color32::BLACK
    }
}

/// Luminância relativa sRGB segundo WCAG 2.1.
pub fn relative_luminance(col: Color32) -> f64 {
    fn channel(v: u8) -> f64 {
        let s = f64::from(v) / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * channel(col.r()) + 0.7152 * channel(col.g()) + 0.0722 * channel(col.b())
}

/// Razão de contraste WCAG 2.1 entre duas cores (1.0 .. 21.0).
pub fn contrast_ratio(a: Color32, b: Color32) -> f64 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sete_temas_e_contraste_aaa() {
        assert_eq!(ThemeId::ALL.len(), 11);
        for id in ThemeId::ALL {
            let p = palette(id);
            let bar_fg = contrast_on(p.tl_header_bg);
            assert!(
                contrast_ratio(bar_fg, p.tl_header_bg) >= 4.5,
                "barra de título de {:?} precisa de contraste legível",
                id
            );
        }
        for id in [ThemeId::AltoContrasteEscuro, ThemeId::AltoContrasteClaro] {
            let p = palette(id);
            assert!(p.high_contrast);
            assert!(
                contrast_ratio(p.text_primary, p.panel_fill) >= 7.0,
                "texto principal de {:?} precisa >= 7:1",
                id
            );
            assert!(
                contrast_ratio(p.text_muted, p.window_fill) >= 7.0,
                "texto secundário de {:?} precisa >= 7:1",
                id
            );
            assert!(
                contrast_ratio(p.accent, p.panel_fill) >= 7.0,
                "realce de {:?} precisa >= 7:1",
                id
            );
            assert!(
                contrast_ratio(p.timecode_fg, p.panel_fill) >= 7.0,
                "timecode de {:?} precisa >= 7:1",
                id
            );
        }
        for id in ThemeId::ALL {
            let p = palette(id);
            assert!(
                contrast_ratio(p.text_primary, p.panel_fill) >= 4.5,
                "texto principal de {:?} precisa >= 4.5:1",
                id
            );
            assert!(
                contrast_ratio(p.text_muted, p.window_fill) >= 4.5,
                "texto secundário de {:?} precisa >= 4.5:1",
                id
            );
            assert!(
                contrast_ratio(contrast_on(p.selection_bg), p.selection_bg) >= 4.5,
                "texto selecionado de {:?} precisa >= 4.5:1",
                id
            );
            assert!(
                contrast_ratio(p.tl_playhead_edit, p.tl_lane_even) >= 3.0,
                "playhead de {:?} precisa de contraste visível na timeline",
                id
            );
            let ctx = egui::Context::default();
            apply_theme(&ctx, id);
            let vis = &ctx.style().visuals;
            let min_ratio = if p.high_contrast { 7.0 } else { 4.5 };
            assert!(
                contrast_ratio(vis.strong_text_color(), p.panel_fill) >= min_ratio,
                "texto .strong() de {:?} precisa >= {}:1 sobre panel_fill",
                id,
                min_ratio
            );
            assert!(
                contrast_ratio(
                    vis.widgets.active.fg_stroke.color,
                    vis.widgets.active.bg_fill
                ) >= min_ratio,
                "texto ativo de {:?} precisa >= {}:1 sobre fundo ativo",
                id,
                min_ratio
            );
        }
        assert_eq!(ThemeId::from_pref("invalido"), ThemeId::VegasEscuro);
    }

    /// Marcadores são alaranjados e regiões, verdes, em todos os temas. Antes,
    /// seis temas tinham as duas cores trocadas.
    #[test]
    fn marcador_laranja_e_regiao_verde_em_todos_os_temas() {
        for id in ThemeId::ALL {
            let p = palette(id);
            assert!(
                p.tl_marker.r() > p.tl_marker.g() && p.tl_marker.r() > p.tl_marker.b(),
                "marcador de {:?} precisa ser alaranjado: {:?}",
                id,
                p.tl_marker
            );
            assert!(
                p.tl_region.g() > p.tl_region.r() && p.tl_region.g() > p.tl_region.b(),
                "região de {:?} precisa ser verde: {:?}",
                id,
                p.tl_region
            );
        }
    }

    #[test]
    fn superficies_e_controles_de_estudio_legiveis_em_todos_os_11_temas() {
        for id in ThemeId::ALL {
            let p = palette(id);
            let min_ratio = if p.high_contrast { 7.0 } else { 4.5 };
            for (nome, bg) in [
                ("menu_bg", p.menu_bg),
                ("toolbar_bg", p.toolbar_bg),
                ("tab_bar_bg", p.tab_bar_bg),
            ] {
                assert!(
                    contrast_ratio(p.text_primary, bg) >= min_ratio,
                    "texto principal em {} de {:?} precisa >= {}:1",
                    nome,
                    id,
                    min_ratio
                );
            }
            let active_tab_fg = if p.high_contrast {
                contrast_on(p.tab_active_bg)
            } else {
                p.text_primary
            };
            assert!(
                contrast_ratio(active_tab_fg, p.tab_active_bg) >= min_ratio,
                "aba ativa de {:?} precisa >= {}:1",
                id,
                min_ratio
            );
            assert!(
                contrast_ratio(contrast_on(p.mute_active), p.mute_active) >= min_ratio,
                "botão M ativo de {:?} precisa >= {}:1",
                id,
                min_ratio
            );
            assert!(
                contrast_ratio(contrast_on(p.solo_active), p.solo_active) >= min_ratio,
                "botão S ativo de {:?} precisa >= {}:1",
                id,
                min_ratio
            );
        }
    }
}
