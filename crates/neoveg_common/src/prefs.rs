//! Preferências do usuário, matriz de prévia e limites de hardware (§3.2 / §3.6).

use crate::curve::Curve;
use crate::i18n::{tr, Language};
use crate::time::TimeFormat;
use crate::util;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

/// Nível de qualidade/resolução de pré-visualização da Prévia de Vídeo (§3.6).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum PreviewQuality {
    #[serde(alias = "DraftQuarter", alias = "DraftHalf", alias = "DraftFull")]
    Draft,
    #[default]
    #[serde(alias = "PreviewQuarter", alias = "PreviewHalf", alias = "PreviewFull")]
    Preview,
    #[serde(alias = "GoodQuarter", alias = "GoodHalf", alias = "GoodFull")]
    Good,
    #[serde(alias = "BestQuarter", alias = "BestHalf", alias = "BestFull")]
    Best,
}

impl PreviewQuality {
    pub const ALL: [PreviewQuality; 4] = [
        PreviewQuality::Draft,
        PreviewQuality::Preview,
        PreviewQuality::Good,
        PreviewQuality::Best,
    ];

    pub fn name_in(self, lang: Language) -> &'static str {
        let pt = match self {
            PreviewQuality::Draft => "Rascunho",
            PreviewQuality::Preview => "Prévia",
            PreviewQuality::Good => "Boa",
            PreviewQuality::Best => "Melhor",
        };
        tr(lang, pt)
    }

    pub fn name(self) -> &'static str {
        self.name_in(Language::PtBr)
    }

    pub fn scale(self) -> f32 {
        match self {
            PreviewQuality::Draft => 0.25,
            PreviewQuality::Preview => 0.5,
            PreviewQuality::Good => 1.0,
            PreviewQuality::Best => 1.0,
        }
    }

    pub fn prefer_proxy(self) -> bool {
        matches!(self, PreviewQuality::Draft | PreviewQuality::Preview)
    }
}

/// Tipos clássicos de layout de interface inspirados nas três eras do VEGAS Pro (§2.2).
///
/// Cada variante reflete a organização estrutural descrita nos manuais oficiais:
/// - **Sonic Foundry** (Vegas Pro 1.0–4.0): timeline no topo, transport acima do dock,
///   abas na base do dock e estética clara clássica.
/// - **Sony** (Sony Vegas Pro 8–13): área de acoplamento no topo (*Display timeline at
///   bottom*), timeline embaixo, transport no rodapé, abas na base e cinza médio Sony.
/// - **MAGIX** (VEGAS Pro 14–21): área acoplável no topo com 3 colunas (Painéis,
///   Prévia de Vídeo e Master Bus) e abas na base, Visor de tempo e Track List abaixo,
///   timeline com Status de renderização, barra de transporte/edição no rodapé e tema escuro.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LayoutType {
    #[serde(
        alias = "sonic_foundry",
        alias = "sonic-foundry",
        alias = "Sonic Foundry",
        alias = "Sonic Fonudry"
    )]
    SonicFoundry,
    #[serde(alias = "sony", alias = "Sony")]
    Sony,
    #[default]
    #[serde(alias = "magix", alias = "MAGIX")]
    Magix,
    /// Geração com o visual renovado (cores, fontes e ícones novos) e áreas de
    /// acoplar nos quatro lados, em que a timeline fica sempre embaixo (a
    /// opção de timeline no topo saiu nesta geração).
    #[serde(alias = "moderno", alias = "modern")]
    Moderno,
}

impl LayoutType {
    pub const ALL: [LayoutType; 4] = [
        LayoutType::SonicFoundry,
        LayoutType::Sony,
        LayoutType::Magix,
        LayoutType::Moderno,
    ];

    /// A timeline pode ficar no topo (as gerações até a "Recente").
    pub fn allows_timeline_on_top(self) -> bool {
        self != LayoutType::Moderno
    }

    pub fn id(self) -> &'static str {
        match self {
            LayoutType::SonicFoundry => "sonic_foundry",
            LayoutType::Sony => "sony",
            LayoutType::Magix => "magix",
            LayoutType::Moderno => "moderno",
        }
    }

    /// Nome mostrado na interface. Sem nomes de produtos ou empresas de
    /// terceiros (AGENTS.md §1): o `id` e os aliases de serde continuam os
    /// mesmos, então preferências e atalhos já salvos não mudam.
    pub fn label_in(self, lang: Language) -> &'static str {
        let pt = match self {
            LayoutType::SonicFoundry => "Clássico",
            LayoutType::Sony => "Intermediário",
            LayoutType::Magix => "Recente",
            LayoutType::Moderno => "Moderno",
        };
        tr(lang, pt)
    }

    pub fn label(self) -> &'static str {
        self.label_in(Language::PtBr)
    }

    /// Resumo curto da disposição, mostrado junto do nome.
    pub fn era_in(self, lang: Language) -> &'static str {
        let pt = match self {
            LayoutType::SonicFoundry => "timeline no topo, tema claro",
            LayoutType::Sony => "área acoplável no topo, cinza médio",
            LayoutType::Magix => "3 painéis no topo, tema escuro (até a versão 22)",
            LayoutType::Moderno => "visual renovado, timeline sempre embaixo (versão 23 em diante)",
        };
        tr(lang, pt)
    }

    pub fn era(self) -> &'static str {
        self.era_in(Language::PtBr)
    }

    pub fn description_in(self, lang: Language) -> &'static str {
        let pt = match self {
            LayoutType::SonicFoundry => {
                "Timeline (Track View) no topo, barra de transporte logo abaixo da timeline, \
                 área acoplável na parte inferior com abas na base e tema claro clássico."
            }
            LayoutType::Sony => {
                "Área acoplável (Prévia e painéis) no topo, timeline na parte inferior da janela, \
                 barra de transporte no rodapé, abas na base e cinza médio."
            }
            LayoutType::Magix => {
                "Área acoplável no topo em 3 painéis (Abas, Prévia e Master Bus) com abas na base, \
                 timeline na metade inferior, barra de transporte/edição no rodapé e tema escuro."
            }
            LayoutType::Moderno => {
                "Visual renovado em cinza escuro, com áreas de acoplar nos quatro lados da \
                 janela; Abas, Prévia e Master Bus no topo, timeline sempre na metade inferior \
                 (sem a opção de timeline no topo) e barra de transporte/edição no rodapé."
            }
        };
        tr(lang, pt)
    }

    pub fn description(self) -> &'static str {
        self.description_in(Language::PtBr)
    }

    pub fn from_pref(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "sonic_foundry" | "sonic-foundry" | "sonic foundry" | "sonic fonudry"
            | "sonicfoundry" | "clássico" | "classico" => LayoutType::SonicFoundry,
            "sony" | "intermediário" | "intermediario" => LayoutType::Sony,
            "moderno" | "modern" => LayoutType::Moderno,
            _ => LayoutType::Magix,
        }
    }

    pub fn default_theme_id(self) -> &'static str {
        match self {
            LayoutType::SonicFoundry => "vegas-classico",
            LayoutType::Sony => "vegas-prata",
            LayoutType::Magix => "vegas-escuro",
            LayoutType::Moderno => "vegas-moderno",
        }
    }

    pub fn default_dock_height(self) -> f32 {
        match self {
            // perto de metade de uma tela de 1080 px, como no VEGAS Pro
            LayoutType::SonicFoundry => 400.0,
            LayoutType::Sony => 420.0,
            LayoutType::Magix | LayoutType::Moderno => 440.0,
        }
    }

    pub fn default_preview_ratio(self) -> f32 {
        match self {
            LayoutType::SonicFoundry => 0.36,
            LayoutType::Sony => 0.42,
            LayoutType::Magix | LayoutType::Moderno => 0.40,
        }
    }
}

/// Onde o Master Bus fica na área de janelas (muda de geração para geração:
/// com a prévia no 1.0; entre as abas e a prévia no 9 e no 13; à direita no
/// 11 e a partir do 21; manuais de cada versão, capítulo da janela principal).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MasterBusPlacement {
    /// À direita da área de janelas.
    #[default]
    Right,
    /// Entre o grupo de abas e a prévia.
    Center,
    /// Como aba no grupo da prévia.
    WithPreview,
}

impl MasterBusPlacement {
    pub const ALL: [MasterBusPlacement; 3] = [
        MasterBusPlacement::Right,
        MasterBusPlacement::Center,
        MasterBusPlacement::WithPreview,
    ];

    pub fn label_in(self, lang: Language) -> &'static str {
        let pt = match self {
            MasterBusPlacement::Right => "À direita",
            MasterBusPlacement::Center => "Entre as abas e a prévia",
            MasterBusPlacement::WithPreview => "Como aba junto da prévia",
        };
        tr(lang, pt)
    }
}

/// Opções de disposição da área de trabalho configuradas em `Editar > Propriedades > Layout`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EditLayoutPrefs {
    pub layout_type: LayoutType,
    /// Exibe a área acoplável no topo e a timeline na metade inferior (clássico Sony).
    pub timeline_at_bottom: bool,
    /// Posiciona as abas das janelas acopladas na borda superior em vez da base.
    pub tabs_at_top: bool,
    /// Fixa a barra de transporte no rodapé da janela principal (abaixo da área inferior).
    pub transport_at_bottom: bool,
    /// Exibe a janela de prévia à esquerda na área acoplável.
    pub preview_on_left: bool,
    /// Exibe o painel Master Bus acoplado na área de janelas.
    pub master_bus_docked: bool,
    /// Onde o Master Bus acoplado fica.
    pub master_bus_placement: MasterBusPlacement,
    /// Aplica automaticamente a paleta visual da era ao escolher um tipo de layout
    /// (preservando temas de Alto Contraste AAA quando ativos).
    pub sync_theme_with_layout: bool,
}

impl EditLayoutPrefs {
    pub fn for_type(layout_type: LayoutType) -> Self {
        match layout_type {
            // 1.0: área de janelas embaixo; Mixer como aba junto da Video Preview
            LayoutType::SonicFoundry => Self {
                layout_type,
                timeline_at_bottom: false,
                tabs_at_top: false,
                transport_at_bottom: false,
                preview_on_left: false,
                master_bus_docked: true,
                master_bus_placement: MasterBusPlacement::WithPreview,
                sync_theme_with_layout: true,
            },
            // 9 e 13: Master Bus entre as abas e a prévia
            LayoutType::Sony => Self {
                layout_type,
                timeline_at_bottom: true,
                tabs_at_top: false,
                transport_at_bottom: true,
                preview_on_left: false,
                master_bus_docked: true,
                master_bus_placement: MasterBusPlacement::Center,
                sync_theme_with_layout: true,
            },
            LayoutType::Magix | LayoutType::Moderno => Self {
                layout_type,
                timeline_at_bottom: true,
                tabs_at_top: false,
                transport_at_bottom: true,
                preview_on_left: false,
                master_bus_docked: true,
                master_bus_placement: MasterBusPlacement::Right,
                sync_theme_with_layout: true,
            },
        }
    }

    /// Corrige combinações que a geração escolhida não tem (na "Moderno" a
    /// timeline fica sempre embaixo).
    pub fn normalize(&mut self) {
        if !self.layout_type.allows_timeline_on_top() {
            self.timeline_at_bottom = true;
        }
    }

    pub fn apply_type(&mut self, layout_type: LayoutType) {
        let sync = self.sync_theme_with_layout;
        *self = Self::for_type(layout_type);
        self.sync_theme_with_layout = sync;
        self.normalize();
    }
}

impl Default for EditLayoutPrefs {
    fn default() -> Self {
        Self::for_type(LayoutType::Magix)
    }
}

/// Modo de fluxo de trabalho escolhido em *Preferências > Aparência e Layout*.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorkflowMode {
    /// Aparência e fluxo de trabalho fiéis ao VEGAS clássico: sem barra separada
    /// de sequências; sequências aninhadas são tratadas como projetos internos
    /// na faixa de projetos abertos.
    Classic,
    /// Fluxo intermediário com recursos adicionais do Neoveg além do fluxo
    /// original, incluindo a barra dedicada de abas de sequências abaixo da
    /// faixa de projetos abertos.
    #[default]
    Intermediate,
}

impl WorkflowMode {
    pub const ALL: [Self; 2] = [Self::Classic, Self::Intermediate];

    pub fn label_in(self, lang: Language) -> &'static str {
        let key = match self {
            Self::Classic => "Clássico",
            Self::Intermediate => "Intermediário",
        };
        crate::i18n::tr(lang, key)
    }

    pub fn description_in(self, lang: Language) -> &'static str {
        let key = match self {
            Self::Classic => "Aparência e fluxo de trabalho fiéis ao VEGAS original. As sequências são tratadas como projetos internos na faixa de projetos abertos.",
            Self::Intermediate => "Inclui recursos adicionais do Neoveg além do programa original, como a barra de abas de sequências abaixo dos projetos abertos.",
        };
        crate::i18n::tr(lang, key)
    }
}

/// Tipos de envelope com cor própria na aba Exibição.
pub const DISPLAY_ENVELOPES: [&str; 4] = ["Volume", "Pan", "Opacidade", "Fade para cor"];
/// Quantas cores tem a paleta de cores de trilha.
pub const TRACK_PALETTE_LEN: usize = 8;

/// Estilo visual dos ícones da interface (paridade entre gerações do VEGAS Pro).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum IconStyle {
    /// Acompanha o tema e a geração do layout: temas escuros/modernos = Brancos,
    /// temas médios/claros = Cinzas, layouts clássicos = Coloridos.
    #[default]
    Auto,
    /// Botões e ícones brancos limpos (estilo VEGAS Pro 14–23 escuro).
    White,
    /// Botões e ícones cinzas neutros (baixo brilho para edição e color grading).
    Gray,
    /// Botões e ícones coloridos com codificação semântica do VEGAS Pro.
    Colored,
    /// Visual moderno (23+): glifos principais neutros com acentos semânticos.
    Modern,
    /// Visual clássico (1–13): cores mais vivas e diferenciadas.
    Classic,
    /// Monocromático limpo (mantém destaque nos estados ativos e respeita Alto Contraste).
    Monochrome,
}

impl IconStyle {
    pub const ALL: [Self; 7] = [
        Self::Auto,
        Self::White,
        Self::Gray,
        Self::Colored,
        Self::Modern,
        Self::Classic,
        Self::Monochrome,
    ];

    /// Os três estilos principais de botões do VEGAS + Automático exibidos com destaque
    /// em *Preferências > Aparência e Layout*.
    pub const VEGAS_PRIMARY: [Self; 4] = [Self::Auto, Self::White, Self::Gray, Self::Colored];

    pub fn label_in(self, lang: Language) -> &'static str {
        let pt = match self {
            Self::Auto => "Automático (por tema e layout)",
            Self::White => "Brancos (VEGAS Escuro)",
            Self::Gray => "Cinzas (VEGAS Neutro)",
            Self::Colored => "Coloridos (VEGAS)",
            Self::Modern => "Moderno (neutro com acentos)",
            Self::Classic => "Clássico (cores vivas)",
            Self::Monochrome => "Monocromático",
        };
        tr(lang, pt)
    }

    pub fn label(self) -> &'static str {
        self.label_in(Language::PtBr)
    }

    /// Resolve `Auto` para o estilo concreto correspondente à geração `layout`.
    pub fn resolve(self, layout: LayoutType) -> Self {
        match self {
            Self::Auto => match layout {
                LayoutType::SonicFoundry | LayoutType::Sony => Self::Classic,
                LayoutType::Magix => Self::Colored,
                LayoutType::Moderno => Self::Modern,
            },
            other => other,
        }
    }

    /// Resolve `Auto` levando em conta o tema ativo e a geração do layout:
    /// - Layouts clássicos (`SonicFoundry` / `Sony`) ou tema `vegas-classico` -> Coloridos/Clássico;
    /// - Temas médios, prata, claro e branco -> Cinzas;
    /// - Temas escuros (`vegas-escuro`, `vegas-profundo`, `vegas-moderno`, `vegas-ardosia`) -> Brancos.
    pub fn resolve_for(self, layout: LayoutType, theme_id: &str) -> Self {
        match self {
            Self::Auto => {
                let tid = theme_id.trim().to_ascii_lowercase();
                if matches!(tid.as_str(), "vegas-classico" | "classic" | "classico")
                    || layout == LayoutType::SonicFoundry
                    || (layout == LayoutType::Sony
                        && matches!(tid.as_str(), "vegas-prata" | "silver" | "prata" | ""))
                {
                    Self::Colored
                } else if matches!(
                    tid.as_str(),
                    "vegas-medio"
                        | "medium"
                        | "medio"
                        | "vegas-prata"
                        | "silver"
                        | "prata"
                        | "vegas-claro"
                        | "light"
                        | "claro"
                        | "vegas-branco"
                        | "white"
                        | "branco"
                ) {
                    Self::Gray
                } else {
                    Self::White
                }
            }
            other => other,
        }
    }
}

/// Sobrescritas opcionais de cores e acabamento de um tema visual do Neoveg.
/// Permite personalizar qualquer um dos 11 temas VEGAS e salvar temas próprios.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeOverrides {
    /// Ajuste geral de brilho da interface (-25% a +25%, 0 = padrão do tema).
    pub brightness_pct: i16,
    /// Arredondamento dos botões e painéis em pixels (0..=6; `None` = padrão do tema).
    pub corner_radius: Option<u8>,
    /// Chanfros 3D clássicos (`None` = padrão do tema).
    pub classic_bevel: Option<bool>,
    pub panel_fill: Option<[u8; 3]>,
    pub window_fill: Option<[u8; 3]>,
    pub widget_bg: Option<[u8; 3]>,
    pub accent: Option<[u8; 3]>,
    pub selection_bg: Option<[u8; 3]>,
    pub text_primary: Option<[u8; 3]>,
    pub border: Option<[u8; 3]>,
    pub tl_bg: Option<[u8; 3]>,
    pub tl_ruler_bg: Option<[u8; 3]>,
    pub tl_playhead: Option<[u8; 3]>,
    pub tl_preview_bg: Option<[u8; 3]>,
}

impl ThemeOverrides {
    pub const MIN_BRIGHTNESS: i16 = -25;
    pub const MAX_BRIGHTNESS: i16 = 25;
    pub const MAX_CORNER_RADIUS: u8 = 6;

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn sanitize(&mut self) {
        self.brightness_pct = self
            .brightness_pct
            .clamp(Self::MIN_BRIGHTNESS, Self::MAX_BRIGHTNESS);
        if let Some(r) = self.corner_radius.as_mut() {
            *r = (*r).min(Self::MAX_CORNER_RADIUS);
        }
    }
}

/// Tema personalizado salvo pelo usuário a partir de um tema base do VEGAS.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomThemePreset {
    pub name: String,
    pub base_theme: String,
    pub overrides: ThemeOverrides,
}

pub const MAX_CUSTOM_THEMES: usize = 32;

/// Opções da aba Exibição (manual do VEGAS Pro 21, pp. 1101–1103; ajuda do
/// VEGAS Pro 2026, *Display Tab*). `None` usa a cor padrão (do tema ou da
/// paleta de trilhas).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DisplayPrefs {
    /// Substitui na exibição cada cor da paleta padrão de trilhas: toda trilha
    /// com aquela cor passa a ser mostrada com a escolhida.
    pub track_colors: [Option<[u8; 3]>; TRACK_PALETTE_LEN],
    /// Cor dos envelopes, na ordem de [`DISPLAY_ENVELOPES`].
    pub envelope_colors: [Option<[u8; 3]>; 4],
    /// Cor do indicador de encaixe na timeline.
    pub snap_color: Option<[u8; 3]>,
    /// Estilo dos ícones (automático por geração, colorido, moderno, clássico ou monocromático).
    pub icon_style: IconStyle,
    /// Intensidade da cor dos ícones, em % (0 = cinza, 100 = normal, 200).
    pub icon_strength_pct: u16,
    /// Fundo dos botões ativos da barra de ferramentas.
    pub button_highlight: Option<[u8; 3]>,
    /// Esconde a área de janelas quando ela não está em uso.
    pub auto_hide_dock: bool,
    /// Troca a cor de frente e de fundo dos eventos (no áudio, a cor da
    /// trilha vai para o fundo e a forma de onda fica escura).
    pub reverse_event_bg: bool,
}

impl Default for DisplayPrefs {
    fn default() -> Self {
        Self {
            track_colors: [None; TRACK_PALETTE_LEN],
            envelope_colors: [None; 4],
            snap_color: None,
            icon_style: IconStyle::Auto,
            icon_strength_pct: 100,
            button_highlight: None,
            auto_hide_dock: false,
            reverse_event_bg: false,
        }
    }
}

/// Local de armazenamento dos backups avançados (*Salvamento Avançado*).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BackupLocation {
    /// Pasta de backups na área temporária / dados do Neoveg.
    #[default]
    TempFolder,
    /// Mesma pasta do projeto `.neoveg` atual (com recuo para temporária se não salvo).
    ProjectFolder,
    /// Pasta personalizada escolhida pelo usuário.
    CustomFolder,
}

impl BackupLocation {
    pub const ALL: [Self; 3] = [Self::TempFolder, Self::ProjectFolder, Self::CustomFolder];

    pub fn label_in(self, lang: Language) -> &'static str {
        let pt = match self {
            Self::TempFolder => "Pasta de arquivos temporários",
            Self::ProjectFolder => "Usar pasta do projeto atual",
            Self::CustomFolder => "Selecionar pasta...",
        };
        tr(lang, pt)
    }
}

/// Configurações de *Salvamento Avançado — Live Save & Backups Automáticos*.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdvancedSavePrefs {
    /// Salva o projeto automaticamente em segundo plano após cada edição (quando já possui arquivo).
    pub live_save: bool,
    /// Habilita cópias de backup avançadas com carimbo de data/hora e diálogo de restauração.
    pub use_advanced_backup: bool,
    pub interval_mins_enabled: bool,
    pub interval_mins: u32,
    pub interval_hours_enabled: bool,
    pub interval_hours: u32,
    pub archive_daily_enabled: bool,
    pub max_daily: usize,
    pub archive_realtime_enabled: bool,
    pub max_realtime: usize,
    pub location: BackupLocation,
    pub custom_folder: String,
}

impl Default for AdvancedSavePrefs {
    fn default() -> Self {
        Self {
            live_save: false,
            use_advanced_backup: true,
            interval_mins_enabled: true,
            interval_mins: 10,
            interval_hours_enabled: false,
            interval_hours: 1,
            archive_daily_enabled: true,
            max_daily: 10,
            archive_realtime_enabled: false,
            max_realtime: 10,
            location: BackupLocation::TempFolder,
            custom_folder: String::new(),
        }
    }
}

impl AdvancedSavePrefs {
    pub fn sanitize(&mut self) {
        self.interval_mins = self.interval_mins.clamp(1, 240);
        self.interval_hours = self.interval_hours.clamp(1, 24);
        self.max_daily = self.max_daily.clamp(1, 50);
        self.max_realtime = self.max_realtime.clamp(1, 50);
        self.custom_folder = clean_text_field(&self.custom_folder, 512);
    }

    /// Intervalo efetivo em segundos para gravar um novo backup agendado, ou `None`.
    pub fn effective_interval_secs(&self) -> Option<u64> {
        if !self.use_advanced_backup {
            return None;
        }
        let mut best: Option<u64> = None;
        if self.interval_mins_enabled {
            let s = u64::from(self.interval_mins.clamp(1, 240)) * 60;
            best = Some(best.map_or(s, |b| b.min(s)));
        }
        if self.interval_hours_enabled {
            let s = u64::from(self.interval_hours.clamp(1, 24)) * 3600;
            best = Some(best.map_or(s, |b| b.min(s)));
        }
        best
    }
}

impl DisplayPrefs {
    pub const ICON_STRENGTH_MAX: u16 = 200;

    pub fn sanitize(&mut self) {
        self.icon_strength_pct = self.icon_strength_pct.min(Self::ICON_STRENGTH_MAX);
    }

    /// Cor de trilha `i` da paleta escolhida (ou `None`, a padrão).
    pub fn track_color(&self, i: usize) -> Option<[u8; 3]> {
        self.track_colors.get(i).copied().flatten()
    }

    pub fn set_track_color(&mut self, i: usize, c: Option<[u8; 3]>) {
        if let Some(slot) = self.track_colors.get_mut(i) {
            *slot = c;
        }
    }
}

/// Alinhamento da conversão de corte seco em crossfade (*Cut-to-overlap conversion*,
/// manual do VEGAS Pro, Preferências > Edição).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CutToOverlapAlign {
    /// Centraliza o crossfade no ponto de corte (metade antes, metade depois).
    #[default]
    Center,
    /// Cria a sobreposição antes do ponto de corte (evento seguinte entra mais cedo).
    BeforeCut,
    /// Cria a sobreposição depois do ponto de corte (evento anterior se estende à direita).
    AfterCut,
}

impl CutToOverlapAlign {
    pub const ALL: [Self; 3] = [Self::Center, Self::BeforeCut, Self::AfterCut];

    pub fn label_in(self, lang: Language) -> &'static str {
        let pt = match self {
            Self::Center => "Centralizado no corte",
            Self::BeforeCut => "Antes do corte",
            Self::AfterCut => "Depois do corte",
        };
        tr(lang, pt)
    }

    pub fn label(self) -> &'static str {
        self.label_in(Language::PtBr)
    }
}

/// Modo de rolagem automática da timeline durante a reprodução.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlaybackScrollMode {
    #[default]
    Page,
    Continuous,
}

impl PlaybackScrollMode {
    pub const ALL: [PlaybackScrollMode; 2] =
        [PlaybackScrollMode::Page, PlaybackScrollMode::Continuous];

    pub fn label_in(self, lang: Language) -> &'static str {
        let pt = match self {
            PlaybackScrollMode::Page => "Por página (Page Scroll)",
            PlaybackScrollMode::Continuous => "Contínua (playhead centralizado)",
        };
        tr(lang, pt)
    }

    pub fn label(self) -> &'static str {
        self.label_in(Language::PtBr)
    }
}

/// Comportamento padrão da roda do mouse sobre a área de faixas da timeline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TimelineMouseScroll {
    #[default]
    ZoomDefault,
    HorizontalScroll,
}

impl TimelineMouseScroll {
    pub const ALL: [TimelineMouseScroll; 2] = [
        TimelineMouseScroll::ZoomDefault,
        TimelineMouseScroll::HorizontalScroll,
    ];

    pub fn label_in(self, lang: Language) -> &'static str {
        let pt = match self {
            TimelineMouseScroll::ZoomDefault => "Zoom (Shift = rolar horizontal • Ctrl = vertical)",
            TimelineMouseScroll::HorizontalScroll => {
                "Rolar horizontal (Ctrl = zoom • Shift = vertical)"
            }
        };
        tr(lang, pt)
    }

    pub fn label(self) -> &'static str {
        self.label_in(Language::PtBr)
    }
}

/// Botões visíveis no cabeçalho de um tipo de faixa: botão Mais >
/// *Editar conjunto de botões visíveis* (manual do VEGAS Pro 21, p. 69).
/// Os ocultos continuam no menu do botão Mais.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HeaderButtons {
    #[serde(default = "default_true")]
    pub mute: bool,
    #[serde(default = "default_true")]
    pub solo: bool,
    #[serde(default = "default_true")]
    pub fx: bool,
    /// Só em faixas de vídeo.
    #[serde(default = "default_true")]
    pub track_motion: bool,
    /// Minimizar / Maximizar a altura da trilha (manual do VEGAS Pro 21,
    /// p. 388): clicar de novo volta à altura anterior.
    #[serde(default = "default_true")]
    pub height: bool,
    /// Tornar filha de composição / promover (só vídeo, p. 740).
    #[serde(default = "default_true")]
    pub compositing_child: bool,
    /// Armar para gravação (só áudio, p. 853).
    #[serde(default = "default_true")]
    pub record_arm: bool,
    /// Inverter a fase da trilha (só áudio, "Invert Track Phase").
    #[serde(default = "default_true")]
    pub phase: bool,
    /// Selo/botão de Automação da trilha (Off / Read / Touch / Latch).
    #[serde(default = "default_true")]
    pub automation: bool,
    /// Botão de Modo de Composição ao lado do Nível (só vídeo).
    #[serde(default = "default_true")]
    pub compositing_mode: bool,
    /// Travar trilha contra edições (*Lock*).
    #[serde(default)]
    pub lock: bool,
    /// Ignorar desfoque de movimento (*Bypass Motion Blur*, só vídeo, p. 390).
    #[serde(default)]
    pub bypass_motion_blur: bool,
    /// Expandir camadas da trilha A/B (*Expand Track Layers*, só vídeo, p. 389).
    #[serde(default)]
    pub expand_layers: bool,
    /// Movimento da trilha pai (*Parent Track Motion*, só vídeo pai).
    #[serde(default)]
    pub parent_motion: bool,
    /// Entrada de gravação / Monitoração de entrada (*Record Input*, só áudio, p. 855).
    #[serde(default)]
    pub record_input: bool,
}

impl HeaderButtons {
    /// Todos visíveis (`true`) ou todos ocultos (`false`).
    pub fn all(on: bool) -> Self {
        Self {
            mute: on,
            solo: on,
            fx: on,
            track_motion: on,
            height: on,
            compositing_child: on,
            record_arm: on,
            phase: on,
            automation: on,
            compositing_mode: on,
            lock: on,
            bypass_motion_blur: on,
            expand_layers: on,
            parent_motion: on,
            record_input: on,
        }
    }
}

impl Default for HeaderButtons {
    fn default() -> Self {
        Self {
            mute: true,
            solo: true,
            fx: true,
            track_motion: true,
            height: true,
            compositing_child: true,
            record_arm: true,
            phase: true,
            automation: true,
            compositing_mode: true,
            lock: false,
            bypass_motion_blur: false,
            expand_layers: false,
            parent_motion: false,
            record_input: false,
        }
    }
}

/// Conjuntos de botões visíveis dos cabeçalhos, um para vídeo e um para
/// áudio, lembrados entre as sessões.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrackHeaderPrefs {
    pub video: HeaderButtons,
    pub audio: HeaderButtons,
}

impl TrackHeaderPrefs {
    pub fn get(&self, video: bool) -> HeaderButtons {
        if video {
            self.video
        } else {
            self.audio
        }
    }

    pub fn set(&mut self, video: bool, b: HeaderButtons) {
        if video {
            self.video = b;
        } else {
            self.audio = b;
        }
    }
}

fn default_rpc_timeout_secs() -> u64 {
    60
}

fn sanitize_exe_path(path: &mut String) {
    let trimmed = path.trim();
    if trimmed.is_empty() || trimmed.len() > 1024 || trimmed.contains('\0') {
        path.clear();
    } else if trimmed.len() != path.len() {
        *path = trimmed.to_string();
    }
}

/// Limite máximo de predefinições de Pan/Crop salvas pelo usuário (§0.4).
pub const MAX_PAN_CROP_PRESETS: usize = 64;

/// Predefinição personalizada de Pan/Crop salva pelo usuário nas Preferências.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedPanCropPreset {
    pub name: String,
    pub cx: f32,
    pub cy: f32,
    pub size: f32,
    pub rot: f32,
    #[serde(default = "default_one_f32")]
    pub ratio: f32,
    #[serde(default)]
    pub flip_h: bool,
    #[serde(default)]
    pub flip_v: bool,
    #[serde(default)]
    pub smoothness: f32,
    #[serde(default = "default_true_bool")]
    pub stretch_to_fill: bool,
}

fn default_one_f32() -> f32 {
    1.0
}

fn default_true_bool() -> bool {
    true
}

impl SavedPanCropPreset {
    pub fn sanitize(&mut self) -> bool {
        let trimmed = self.name.trim();
        if trimmed.is_empty() || trimmed.contains('\0') {
            return false;
        }
        self.name = trimmed.chars().take(64).collect();
        self.cx = if self.cx.is_finite() {
            self.cx.clamp(-10.0, 10.0)
        } else {
            0.5
        };
        self.cy = if self.cy.is_finite() {
            self.cy.clamp(-10.0, 10.0)
        } else {
            0.5
        };
        self.size = if self.size.is_finite() {
            self.size.clamp(0.01, 20.0)
        } else {
            1.0
        };
        self.rot = if self.rot.is_finite() {
            self.rot.clamp(-3600.0, 3600.0)
        } else {
            0.0
        };
        self.ratio = if self.ratio.is_finite() {
            self.ratio.clamp(0.05, 20.0)
        } else {
            1.0
        };
        self.smoothness = if self.smoothness.is_finite() {
            self.smoothness.clamp(0.0, 100.0)
        } else {
            0.0
        };
        true
    }
}

/// Caminhos manuais e opções de integração com a suíte ArtCraft e o Blender (§0.4).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExternalAppsPrefs {
    #[serde(default)]
    pub photocraft_path: String,
    #[serde(default)]
    pub vectorcraft_path: String,
    #[serde(default)]
    pub filmcraft_path: String,
    #[serde(default)]
    pub effectcraft_path: String,
    #[serde(default)]
    pub anicraft_path: String,
    #[serde(default)]
    pub soundcraft_path: String,
    #[serde(default)]
    pub blender_path: String,
    /// Tempo limite de espera em segundos para RPC / CLI headless (`5..=300`).
    #[serde(default = "default_rpc_timeout_secs")]
    pub rpc_timeout_secs: u64,
    /// Recarregar automaticamente cópias editadas externamente quando modificadas no disco.
    #[serde(default = "default_true")]
    pub watch_edited_copies: bool,
}

impl Default for ExternalAppsPrefs {
    fn default() -> Self {
        Self {
            photocraft_path: String::new(),
            vectorcraft_path: String::new(),
            filmcraft_path: String::new(),
            effectcraft_path: String::new(),
            anicraft_path: String::new(),
            soundcraft_path: String::new(),
            blender_path: String::new(),
            rpc_timeout_secs: default_rpc_timeout_secs(),
            watch_edited_copies: true,
        }
    }
}

impl ExternalAppsPrefs {
    pub fn path_for(&self, id: &str) -> &str {
        match id {
            "photocraft" => &self.photocraft_path,
            "vectorcraft" => &self.vectorcraft_path,
            "filmcraft" => &self.filmcraft_path,
            "effectcraft" => &self.effectcraft_path,
            "anicraft" => &self.anicraft_path,
            "soundcraft" => &self.soundcraft_path,
            "blender" => &self.blender_path,
            _ => "",
        }
    }

    pub fn path_mut(&mut self, id: &str) -> Option<&mut String> {
        match id {
            "photocraft" => Some(&mut self.photocraft_path),
            "vectorcraft" => Some(&mut self.vectorcraft_path),
            "filmcraft" => Some(&mut self.filmcraft_path),
            "effectcraft" => Some(&mut self.effectcraft_path),
            "anicraft" => Some(&mut self.anicraft_path),
            "soundcraft" => Some(&mut self.soundcraft_path),
            "blender" => Some(&mut self.blender_path),
            _ => None,
        }
    }

    pub fn sanitize(&mut self) {
        sanitize_exe_path(&mut self.photocraft_path);
        sanitize_exe_path(&mut self.vectorcraft_path);
        sanitize_exe_path(&mut self.filmcraft_path);
        sanitize_exe_path(&mut self.effectcraft_path);
        sanitize_exe_path(&mut self.anicraft_path);
        sanitize_exe_path(&mut self.soundcraft_path);
        sanitize_exe_path(&mut self.blender_path);
        self.rpc_timeout_secs = self.rpc_timeout_secs.clamp(5, 300);
    }
}

/// Preferências persistidas em JSON com proteção contra entradas hostis (§0.4 / §3.6).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Preferences {
    #[serde(default = "default_lang")]
    pub language: String,
    #[serde(default = "default_theme")]
    pub theme: String,
    /// Personalizações de cor, brilho e acabamento sobre o tema visual ativo.
    #[serde(default)]
    pub theme_overrides: ThemeOverrides,
    /// Temas personalizados salvos pelo usuário.
    #[serde(default)]
    pub custom_themes: Vec<CustomThemePreset>,
    #[serde(default = "default_ram_cache_mb")]
    pub ram_preview_mb: u32,
    #[serde(default = "default_frame_cache")]
    pub frame_cache_cap: usize,
    /// Número de threads de trabalho (`0` = automático proporcional ao hardware).
    #[serde(default)]
    pub worker_threads: usize,
    #[serde(default)]
    pub shortcuts: HashMap<String, Option<String>>,
    /// Caminho opcional do último layout `.neoveglayout` carregado.
    #[serde(default)]
    pub window_layout: Option<String>,
    /// Tipo e disposição clássica de layout configurados em `Editar > Propriedades > Layout`.
    #[serde(default)]
    pub edit_layout: EditLayoutPrefs,
    /// Modo de fluxo de trabalho (Clássico ou Intermediário).
    #[serde(default)]
    pub workflow_mode: WorkflowMode,
    /// Botões visíveis nos cabeçalhos de faixa (botão Mais).
    #[serde(default)]
    pub track_header: TrackHeaderPrefs,
    /// Botões ocultos na barra do Trimmer (*Editar conjunto de botões
    /// visíveis*), pelo identificador de cada botão.
    #[serde(default)]
    pub trimmer_hidden_buttons: Vec<String>,
    /// Botões ocultos na faixa de botões dos eventos de vídeo.
    #[serde(default)]
    pub event_hidden_buttons_video: Vec<String>,
    /// Botões ocultos na faixa de botões dos eventos de áudio.
    #[serde(default)]
    pub event_hidden_buttons_audio: Vec<String>,
    /// Botões extras fixados diretamente nos eventos de vídeo (`mute`, `lock`, `loop`, `freeze_frame`, `velocity`).
    #[serde(default)]
    pub event_extra_buttons_video: Vec<String>,
    /// Botões extras fixados diretamente nos eventos de áudio (`mute`, `lock`, `loop`, `normalize`, `invert_phase`).
    #[serde(default)]
    pub event_extra_buttons_audio: Vec<String>,
    /// Botões ocultos na barra de transporte inferior da Prévia de Vídeo.
    #[serde(default)]
    pub preview_transport_hidden_buttons: Vec<String>,
    /// Manter configuração de tela dividida da Prévia entre sessões (manual p. 205).
    #[serde(default)]
    pub preview_retain_split_screen: bool,
    /// Último modo de tela dividida salvo quando `preview_retain_split_screen` está ativo.
    #[serde(default)]
    pub preview_saved_split_mode: String,
    /// Usa os ponteiros vetoriais personalizados de edição (aparo, fade, slip,
    /// stretch, rotação, caneta Bézier etc.). Desligado, usa só os do SO.
    #[serde(default = "default_custom_cursors")]
    pub custom_cursors: bool,
    /// Identificadores de diálogos mantidos acoplados na janela principal entre
    /// sessões (`dialog_window.rs`).
    #[serde(default)]
    pub docked_dialogs: Vec<String>,
    /// Predefinições personalizadas de Pan/Crop salvas pelo usuário.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pan_crop_presets: Vec<SavedPanCropPreset>,
    /// Exibe a tela de abertura (Splash Screen) durante a inicialização gráfica.
    #[serde(default = "default_show_splash")]
    pub show_splash: bool,
    /// Usa as fontes do sistema na interface (Segoe UI no Windows, como o
    /// VEGAS Pro); desligado, usa as fontes embutidas.
    #[serde(default = "default_system_ui_font")]
    pub system_ui_font: bool,
    /// Permitir que janelas flutuantes acoplem (manual do VEGAS Pro 21,
    /// p. 43): ligada, arrastar uma janela destacada para a área de janelas
    /// a acopla, e `Ctrl` impede; desligada, só acopla com `Ctrl`.
    #[serde(default = "default_allow_floating_dock")]
    pub allow_floating_dock: bool,
    /// Opções da aba Exibição: cores de trilha, envelope e encaixe, cor dos
    /// ícones e dos botões ativos, área de janelas e fundo dos eventos.
    #[serde(default)]
    pub display: DisplayPrefs,
    /// Escala da interface em porcentagem (tamanho de textos, botões e
    /// painéis), de `UI_SCALE_MIN` a `UI_SCALE_MAX`.
    #[serde(default = "default_ui_scale_pct")]
    pub ui_scale_pct: u16,
    /// Exibe a tela de boas-vindas com ações rápidas e projetos recentes ao iniciar.
    #[serde(default = "default_show_welcome")]
    pub show_welcome: bool,
    /// Reabre na inicialização o projeto que estava aberto quando o programa
    /// foi fechado (VEGAS Pro: *Automatically open last project on startup*).
    #[serde(default)]
    pub reopen_last_project: bool,
    /// Projeto que estava aberto na última vez que o programa foi fechado.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_session_project: Option<String>,
    /// Duplo clique num arquivo de mídia (Explorer ou Mídia do Projeto) abre
    /// o arquivo no Trimmer em vez de criar eventos nas trilhas (VEGAS Pro:
    /// *Double-click on media file loads into Trimmer instead of tracks*).
    #[serde(default)]
    pub double_click_loads_trimmer: bool,
    /// Caminhos dos projetos recentes (mais recente primeiro, máx. 10).
    #[serde(default)]
    pub recent_projects: Vec<String>,
    /// Identificadores de modelos favoritados na janela `Renderizar como...`.
    #[serde(default)]
    pub render_favorites: Vec<String>,
    /// Efeitos de vídeo marcados com a estrela na janela Efeitos de Vídeo.
    #[serde(default)]
    pub fx_favorites: Vec<String>,
    /// Tipos de gerador marcados com a estrela na janela Geradores de Mídia.
    #[serde(default)]
    pub gen_favorites: Vec<String>,
    /// Quantidade máxima de projetos recentes mantidos no histórico (`1..=20`).
    #[serde(default = "default_max_recent_projects")]
    pub max_recent_projects: usize,
    /// Ativa o salvamento automático periódico para recuperação após falhas.
    #[serde(default = "default_true")]
    pub autosave_enabled: bool,
    /// Intervalo do salvamento automático em segundos (`15..=600`).
    #[serde(default = "default_autosave_secs")]
    pub autosave_secs: u64,
    /// Quantidade de cópias de salvamento automático mantidas na rotação (`1..=10`).
    #[serde(default = "default_autosave_history_copies")]
    pub autosave_history_copies: usize,
    /// Cria arquivo de backup (.bak) ao salvar manualmente o projeto.
    #[serde(default = "default_true")]
    pub project_backup_enabled: bool,
    /// Quantidade de cópias históricas de backup mantidas na rotação (`1..=10`).
    #[serde(default = "default_backup_copies")]
    pub project_backup_copies: usize,
    /// Duração padrão ao inserir imagem estática ou mídia gerada na timeline (`0.5..=60.0 s`).
    #[serde(default = "default_still_image_secs")]
    pub still_image_secs: f32,
    /// Ao importar um vídeo grande, oferecer cópia comprimida e proxy.
    #[serde(default = "default_true")]
    pub large_import_offer: bool,
    /// A partir de quantos MB um vídeo importado é "grande" (`100..=100_000`).
    #[serde(default = "default_large_import_mb")]
    pub large_import_mb: u32,
    /// Pastas usadas no Renderizar como (mais recente primeiro, até 10).
    #[serde(default)]
    pub render_recent_folders: Vec<String>,
    /// Modo de rolagem automática da timeline durante a reprodução.
    #[serde(default)]
    pub playback_scroll: PlaybackScrollMode,
    /// Ação padrão da roda do mouse sobre as faixas da timeline.
    #[serde(default)]
    pub timeline_mouse_scroll: TimelineMouseScroll,
    /// Desenha sempre as linhas pontilhadas dos marcadores mesmo com Encaixe desativado.
    #[serde(default = "default_true")]
    pub always_draw_marker_lines: bool,
    /// Exibe dicas flutuantes (tooltips) nos botões e controles da interface.
    #[serde(default = "default_true")]
    pub show_tooltips: bool,
    /// Ativa o encaixe magnético (Snapping) ao iniciar ou criar novo projeto.
    #[serde(default = "default_true")]
    pub default_snapping: bool,
    /// Ativa crossfades automáticos ao sobrepor eventos na mesma trilha (Ctrl+Shift+X).
    #[serde(default = "default_true")]
    pub default_auto_crossfades: bool,
    /// Duração padrão (em segundos) da conversão corte → sobreposição (*Cut-to-overlap*).
    #[serde(default = "default_cut_to_overlap_secs")]
    pub cut_to_overlap_secs: f32,
    /// Alinhamento da conversão corte → sobreposição em relação ao ponto de corte.
    #[serde(default)]
    pub cut_to_overlap_align: CutToOverlapAlign,
    /// Sobrepõe automaticamente múltiplas mídias ao adicioná-las em sequência.
    #[serde(default)]
    pub auto_overlap_multiple_media: bool,
    /// Curva padrão para novos crossfades de áudio (padrão VEGAS: Rápida / potência constante).
    #[serde(default = "default_audio_crossfade_curve")]
    pub default_audio_crossfade_curve: Curve,
    /// Curva padrão para novos crossfades de vídeo (padrão VEGAS: Linear).
    #[serde(default = "default_video_crossfade_curve")]
    pub default_video_crossfade_curve: Curve,
    /// Quantiza edições nos limites exatos de quadros ao iniciar ou criar novo projeto.
    #[serde(default = "default_true")]
    pub default_quantize: bool,
    /// Exibe formas de onda nos eventos de áudio por padrão.
    #[serde(default = "default_true")]
    pub default_show_waveforms: bool,
    /// Exibe miniaturas de vídeo nos eventos por padrão.
    #[serde(default = "default_true")]
    pub default_show_thumbs: bool,
    /// Exibe curvas de envelope nas trilhas por padrão.
    #[serde(default = "default_true")]
    pub default_show_envelopes: bool,
    /// Ativa reprodução contínua em loop por padrão ao iniciar.
    #[serde(default)]
    pub default_loop_playback: bool,
    /// Qualidade inicial da Prévia de Vídeo (*Rascunho / Prévia / Boa / Melhor*).
    #[serde(default)]
    pub default_preview_quality: PreviewQuality,
    /// Formato inicial padrão da régua e do Visor de Tempo.
    #[serde(default = "default_time_format")]
    pub default_time_format: TimeFormat,
    /// Taxa de amostragem padrão (Hz) ao criar um novo projeto (`44100`, `48000` ou `96000`).
    #[serde(default = "default_sample_rate")]
    pub default_sample_rate: u32,
    /// Percentual da borda de área segura de ação (`70..=98`).
    #[serde(default = "default_action_safe_pct")]
    pub action_safe_pct: u8,
    /// Percentual da borda de área segura de títulos (`50..=95`, <= `action_safe_pct`).
    #[serde(default = "default_title_safe_pct")]
    pub title_safe_pct: u8,
    /// Guias extras da prévia, desenhadas junto das áreas seguras.
    #[serde(default)]
    pub safe_guides: SafeGuidesPrefs,
    /// Integração com aplicativos ArtCraft (PhotoCraft, VectorCraft, FilmCraft, EffectCraft, AniCraft, SoundCraft) e Blender.
    #[serde(default)]
    pub external_apps: ExternalAppsPrefs,
    /// Propriedades padrão de novas trilhas (`Definir propriedades padrão da trilha`, p. 414).
    #[serde(default)]
    pub default_track: DefaultTrackPrefs,
    /// Presets personalizados criados pelo usuário por tipo de efeito (pp. 54–56).
    #[serde(default)]
    pub user_fx_presets: Vec<UserFxPresetPref>,
    /// Cadeias/pacotes de efeitos salvos (Filter Packages / FX Chains, p. 514).
    #[serde(default)]
    pub fx_chains: Vec<SavedFxChainPref>,
    /// Botões visíveis na barra de ferramentas principal (`|` = separador, p. 75).
    #[serde(default = "default_toolbar_buttons")]
    pub toolbar_buttons: Vec<String>,
    /// Preferências do dispositivo de prévia / monitor externo (p. 1061).
    #[serde(default)]
    pub preview_device: PreviewDevicePrefs,
    /// *Simular proporção do dispositivo* na Prévia de vídeo (menu de
    /// contexto da prévia no VEGAS Pro): com pixels não quadrados (PAR ≠ 1),
    /// mostra a imagem como no aparelho. Desligada, mostra pixels quadrados.
    #[serde(default = "default_true")]
    pub preview_simulate_device_aspect: bool,
    /// Preferências do dispositivo de áudio / latência / gravação (p. 1075).
    #[serde(default)]
    pub audio_device: AudioDevicePrefs,
    /// Preferências de MIDI, código de tempo (MTC/SMPTE) e controle externo (p. 1090).
    #[serde(default)]
    pub midi_sync: MidiSyncPrefs,
    /// Preferências de entrada e saída de arquivos, hardware e sequências de imagem (p. 1105).
    #[serde(default)]
    pub file_io: FileIoPrefs,
    /// Pastas extras de plug-ins VST3/OFX mapeadas pelo usuário (ex.: uma pasta
    /// do Google Drive). Cada pasta é varrida nos dois formatos, além das
    /// pastas padrão do sistema.
    #[serde(default)]
    pub plugin_folders: Vec<String>,
    /// Configurações de Salvamento Avançado (*Live Save* e backups automáticos).
    #[serde(default)]
    pub advanced_save: AdvancedSavePrefs,
    /// Quando `true`, a barra de espaço alterna *Reproduzir/Pausar* mantendo a
    /// posição do cursor; quando `false` (clássico), alterna *Reproduzir/Parar*
    /// retornando ao ponto inicial (*Spacebar button* da Prévia de Vídeo).
    #[serde(default = "default_true")]
    pub spacebar_play_pause: bool,
}

/// Guias extras das áreas seguras da Prévia de Vídeo: cruz central, grade dos
/// terços e recortes centrais em outras proporções (para conferir o
/// enquadramento de uma versão 4:3, vertical 9:16 ou quadrada 1:1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SafeGuidesPrefs {
    pub center_cross: bool,
    pub thirds: bool,
    pub cut_4x3: bool,
    pub cut_9x16: bool,
    pub cut_1x1: bool,
    /// Retângulos das áreas de ação e de título.
    pub action_title: bool,
    /// Grade (*Grid*) com as divisões abaixo (manual do VEGAS Pro 21, p. 198:
    /// divisões horizontais e verticais da grade nas Preferências).
    pub grid: bool,
    pub grid_h: u8,
    pub grid_v: u8,
    /// Réguas em pixels do projeto nas bordas da imagem.
    pub rulers: bool,
}

impl Default for SafeGuidesPrefs {
    fn default() -> Self {
        Self {
            center_cross: true,
            thirds: false,
            cut_4x3: false,
            cut_9x16: false,
            cut_1x1: false,
            action_title: true,
            grid: false,
            grid_h: 8,
            grid_v: 8,
            rulers: false,
        }
    }
}

pub const MAX_TOOLBAR_BUTTONS: usize = 64;
/// Máximo de pastas de plug-ins mapeadas e tamanho máximo de cada caminho.
pub const MAX_PLUGIN_FOLDERS: usize = 32;
pub const MAX_PLUGIN_FOLDER_LEN: usize = 1024;

pub fn default_toolbar_buttons() -> Vec<String> {
    [
        "file.new",
        "file.open",
        "file.save",
        "file.render",
        "view.tab.encoder",
        "file.project_props",
        "|",
        "file.import_media",
        "|",
        "edit.cut",
        "edit.copy",
        "edit.paste",
        "|",
        "edit.undo",
        "edit.redo",
        "|",
        "options.snapping",
        "options.snap_to_grid",
        "options.auto_crossfades",
        "options.auto_ripple",
        "view.envelopes",
        "options.ignore_grouping",
        "|",
        "edit.properties.layout",
        "tools.integrations",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

/// Preferências do dispositivo secundário/externo de prévia de vídeo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PreviewDevicePrefs {
    pub device_mode: String,
    pub scale_to_fit: bool,
    pub show_alpha_checkerboard: bool,
    pub match_project_fps: bool,
    pub bg_gray: u8,
}

impl Default for PreviewDevicePrefs {
    fn default() -> Self {
        Self {
            device_mode: "secondary_monitor".to_string(),
            scale_to_fit: true,
            show_alpha_checkerboard: false,
            match_project_fps: true,
            bg_gray: 12,
        }
    }
}

impl PreviewDevicePrefs {
    pub fn sanitize(&mut self) {
        if !matches!(
            self.device_mode.as_str(),
            "window" | "secondary_monitor" | "external_deck"
        ) {
            self.device_mode = "secondary_monitor".to_string();
        }
        self.bg_gray = self.bg_gray.min(48);
    }
}

/// Preferências de driver e latência do dispositivo de áudio.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioDevicePrefs {
    pub driver_mode: String,
    /// Saída de áudio pelo nome (vazio = padrão do sistema).
    pub preferred_device: String,
    /// Entrada de gravação pelo nome (vazio = padrão do sistema).
    pub preferred_input_device: String,
    pub buffer_ms: u32,
    pub record_offset_ms: i32,
    pub default_record_dir: String,
}

impl Default for AudioDevicePrefs {
    fn default() -> Self {
        Self {
            driver_mode: "os_default".to_string(),
            preferred_device: String::new(),
            preferred_input_device: String::new(),
            buffer_ms: 20,
            record_offset_ms: 0,
            default_record_dir: String::new(),
        }
    }
}

impl AudioDevicePrefs {
    pub fn sanitize(&mut self) {
        if !matches!(
            self.driver_mode.as_str(),
            "os_default" | "wasapi_shared" | "wasapi_exclusive" | "low_latency"
        ) {
            self.driver_mode = "os_default".to_string();
        }
        self.preferred_device = clean_text_field(&self.preferred_device, 160);
        self.preferred_input_device = clean_text_field(&self.preferred_input_device, 160);
        self.buffer_ms = self.buffer_ms.clamp(5, 250);
        self.record_offset_ms = self.record_offset_ms.clamp(-500, 500);
        self.default_record_dir = clean_text_field(&self.default_record_dir, 512);
    }
}

/// Preferências de MIDI, sincronização MTC/SMPTE e superfícies de controle externas.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MidiSyncPrefs {
    pub mtc_input_enabled: bool,
    pub mtc_output_enabled: bool,
    pub midi_in_device: String,
    pub midi_out_device: String,
    pub sync_fps: String,
    pub sync_offset_ms: i32,
    pub control_surface_enabled: bool,
    pub control_surface_protocol: String,
    pub control_surface_sensitivity: f32,
}

impl Default for MidiSyncPrefs {
    fn default() -> Self {
        Self {
            mtc_input_enabled: false,
            mtc_output_enabled: false,
            midi_in_device: String::new(),
            midi_out_device: String::new(),
            sync_fps: "29.97".to_string(),
            sync_offset_ms: 0,
            control_surface_enabled: false,
            control_surface_protocol: "mackie".to_string(),
            control_surface_sensitivity: 1.0,
        }
    }
}

impl MidiSyncPrefs {
    pub fn sanitize(&mut self) {
        self.midi_in_device = clean_text_field(&self.midi_in_device, 160);
        self.midi_out_device = clean_text_field(&self.midi_out_device, 160);
        if !matches!(self.sync_fps.as_str(), "24" | "25" | "29.97" | "30") {
            self.sync_fps = "29.97".to_string();
        }
        self.sync_offset_ms = self.sync_offset_ms.clamp(-60_000, 60_000);
        if !matches!(
            self.control_surface_protocol.as_str(),
            "mackie" | "generic_cc" | "osc"
        ) {
            self.control_surface_protocol = "mackie".to_string();
        }
        if !self.control_surface_sensitivity.is_finite() {
            self.control_surface_sensitivity = 1.0;
        }
        self.control_surface_sensitivity = self.control_surface_sensitivity.clamp(0.2, 3.0);
    }
}

/// Preferências de entrada e saída de arquivos e aceleração por hardware.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileIoPrefs {
    pub hardware_accel_decode: bool,
    pub hardware_accel_encode: bool,
    #[serde(default = "default_true")]
    pub gpu_compositing: bool,
    pub image_sequence_fps: f32,
    pub default_project_dir: String,
    pub default_proxy_dir: String,
    pub auto_build_proxies_4k: bool,
    pub prefer_system_demuxer: bool,
}

impl Default for FileIoPrefs {
    fn default() -> Self {
        Self {
            hardware_accel_decode: true,
            hardware_accel_encode: true,
            gpu_compositing: true,
            image_sequence_fps: 29.97,
            default_project_dir: String::new(),
            default_proxy_dir: String::new(),
            auto_build_proxies_4k: false,
            prefer_system_demuxer: true,
        }
    }
}

impl FileIoPrefs {
    pub fn sanitize(&mut self) {
        if !self.image_sequence_fps.is_finite() {
            self.image_sequence_fps = 29.97;
        }
        self.image_sequence_fps = self.image_sequence_fps.clamp(1.0, 120.0);
        self.default_project_dir = clean_text_field(&self.default_project_dir, 512);
        self.default_proxy_dir = clean_text_field(&self.default_proxy_dir, 512);
    }
}

fn clean_text_field(raw: &str, max_chars: usize) -> String {
    raw.trim()
        .chars()
        .filter(|&c| c != '\0')
        .take(max_chars)
        .collect()
}

pub const MAX_USER_FX_PRESETS: usize = 256;
pub const MAX_SAVED_FX_CHAINS: usize = 128;
pub const MAX_FX_CHAIN_ITEMS: usize = 32;

/// Preset de efeito salvo pelo usuário (`FxKind` serializado em string).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UserFxPresetPref {
    pub fx_kind: String,
    pub name: String,
    pub values: Vec<f32>,
}

impl UserFxPresetPref {
    pub fn sanitize(&mut self) -> bool {
        self.fx_kind = self.fx_kind.trim().chars().take(64).collect();
        self.name = self.name.trim().chars().take(80).collect();
        if self.fx_kind.is_empty() || self.name.is_empty() {
            return false;
        }
        self.values.truncate(32);
        for v in &mut self.values {
            if !v.is_finite() {
                *v = 0.0;
            }
        }
        true
    }
}

/// Um item dentro de uma cadeia/pacote de efeitos salvo.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedFxChainItemPref {
    pub fx_kind: String,
    pub enabled: bool,
    pub values: Vec<f32>,
    /// Animação de cada parâmetro (paralelo a `values`): o pacote leva os
    /// quadros-chave, como os *filter packages* com animação do VEGAS Pro.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub anim: Vec<SavedParamAnim>,
}

/// Máximo de quadros-chave por parâmetro num pacote (arquivo hostil, §0.4).
pub const MAX_FX_CHAIN_KEYS: usize = 4096;

/// Quadros-chave de um parâmetro num pacote de efeitos (tempo local ao efeito).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedParamAnim {
    pub keys: Vec<(crate::time::Ticks, f32)>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub curves: Vec<Curve>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub eases: Vec<Option<crate::ease::KeyEase>>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub bypassed: bool,
}

impl SavedParamAnim {
    /// Tira quadros-chave inválidos e deixa os tempos em ordem e sem repetir.
    fn sanitize(&mut self) {
        let mut rows: Vec<_> = self
            .keys
            .iter()
            .enumerate()
            .filter(|(_, k)| k.1.is_finite() && k.0 >= crate::time::Ticks::ZERO)
            .take(MAX_FX_CHAIN_KEYS)
            .map(|(i, k)| {
                (
                    *k,
                    self.curves.get(i).copied(),
                    self.eases.get(i).copied().flatten(),
                )
            })
            .collect();
        rows.sort_by_key(|r| r.0 .0);
        rows.dedup_by_key(|r| r.0 .0);
        self.keys = rows.iter().map(|r| r.0).collect();
        self.curves = rows.iter().map(|r| r.1.unwrap_or_default()).collect();
        self.eases = rows.iter().map(|r| r.2).collect();
    }
}

/// Cadeia/pacote reutilizável de efeitos de vídeo ou áudio.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedFxChainPref {
    pub name: String,
    pub audio: bool,
    pub items: Vec<SavedFxChainItemPref>,
}

impl SavedFxChainPref {
    pub fn sanitize(&mut self) -> bool {
        self.name = self.name.trim().chars().take(80).collect();
        if self.name.is_empty() {
            return false;
        }
        self.items.truncate(MAX_FX_CHAIN_ITEMS);
        self.items.retain_mut(|it| {
            it.fx_kind = it.fx_kind.trim().chars().take(64).collect();
            if it.fx_kind.is_empty() {
                return false;
            }
            it.values.truncate(32);
            for v in &mut it.values {
                if !v.is_finite() {
                    *v = 0.0;
                }
            }
            it.anim.truncate(it.values.len());
            it.anim.iter_mut().for_each(SavedParamAnim::sanitize);
            true
        });
        !self.items.is_empty()
    }
}

/// Propriedades padrão herdadas por novas trilhas de vídeo ou áudio.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DefaultTrackPrefs {
    pub video_height: f32,
    pub video_opacity: f32,
    pub video_blend: String,
    pub audio_height: f32,
    pub audio_volume_db: f32,
    pub audio_pan: f32,
    pub mute: bool,
    pub solo: bool,
}

impl Default for DefaultTrackPrefs {
    fn default() -> Self {
        Self {
            video_height: 72.0,
            video_opacity: 1.0,
            video_blend: "SourceAlpha".to_string(),
            audio_height: 72.0,
            audio_volume_db: 0.0,
            audio_pan: 0.0,
            mute: false,
            solo: false,
        }
    }
}

impl DefaultTrackPrefs {
    pub fn sanitize(&mut self) {
        let fin = |v: f32, d: f32| if v.is_finite() { v } else { d };
        self.video_height = fin(self.video_height, 72.0).clamp(28.0, 400.0);
        self.audio_height = fin(self.audio_height, 72.0).clamp(28.0, 400.0);
        self.video_opacity = fin(self.video_opacity, 1.0).clamp(0.0, 1.0);
        self.audio_volume_db = fin(self.audio_volume_db, 0.0).clamp(-120.0, 24.0);
        self.audio_pan = fin(self.audio_pan, 0.0).clamp(-1.0, 1.0);
        if self.video_blend.trim().is_empty() || self.video_blend.len() > 32 {
            self.video_blend = "SourceAlpha".to_string();
        }
    }
}

const MAX_RECENT_PROJECTS: usize = 20;
const MAX_RENDER_FAVORITES: usize = 64;

fn default_lang() -> String {
    "pt-BR".to_string()
}

fn default_theme() -> String {
    "vegas-escuro".to_string()
}

fn default_ram_cache_mb() -> u32 {
    256
}

fn default_frame_cache() -> usize {
    48
}

fn default_show_splash() -> bool {
    true
}

fn default_custom_cursors() -> bool {
    true
}

fn default_system_ui_font() -> bool {
    true
}

fn default_allow_floating_dock() -> bool {
    true
}

fn default_ui_scale_pct() -> u16 {
    100
}

/// Limites e passo da escala da interface (%).
pub const UI_SCALE_MIN: u16 = 50;
pub const UI_SCALE_MAX: u16 = 300;
pub const UI_SCALE_STEP: u16 = 10;

impl Preferences {
    /// Escala da interface já limitada, como fator (1.0 = 100%).
    pub fn ui_scale_factor(&self) -> f32 {
        f32::from(self.ui_scale_pct.clamp(UI_SCALE_MIN, UI_SCALE_MAX)) / 100.0
    }

    /// Muda a escala em `steps` passos de `UI_SCALE_STEP` (negativo diminui);
    /// `None` volta a 100%. Devolve a escala nova, sempre dentro dos limites.
    pub fn step_ui_scale(&mut self, steps: Option<i32>) -> u16 {
        let cur = i32::from(self.ui_scale_pct.clamp(UI_SCALE_MIN, UI_SCALE_MAX));
        let next = match steps {
            None => 100,
            Some(n) => cur.saturating_add(n.saturating_mul(i32::from(UI_SCALE_STEP))),
        };
        let next = next.clamp(i32::from(UI_SCALE_MIN), i32::from(UI_SCALE_MAX));
        self.ui_scale_pct = u16::try_from(next).unwrap_or(100);
        self.ui_scale_pct
    }
}

fn default_show_welcome() -> bool {
    true
}

fn default_true() -> bool {
    true
}

fn default_max_recent_projects() -> usize {
    10
}

fn default_autosave_secs() -> u64 {
    60
}

fn default_autosave_history_copies() -> usize {
    3
}

/// Uma cópia `.bak`, como o `.veg.bak` do VEGAS Pro; mais cópias nas Preferências.
fn default_backup_copies() -> usize {
    1
}

/// Pastas recentes guardadas no Renderizar como.
pub const MAX_RENDER_RECENT_FOLDERS: usize = 10;

impl Preferences {
    /// Põe `dir` no topo das pastas recentes do Renderizar como, sem repetir.
    pub fn push_render_recent_folder(&mut self, dir: &str) {
        let dir = dir.trim();
        if dir.is_empty() {
            return;
        }
        self.render_recent_folders.retain(|d| d != dir);
        self.render_recent_folders.insert(0, dir.to_string());
        self.render_recent_folders
            .truncate(MAX_RENDER_RECENT_FOLDERS);
    }
}

fn default_large_import_mb() -> u32 {
    1500
}

fn default_still_image_secs() -> f32 {
    5.0
}

fn default_cut_to_overlap_secs() -> f32 {
    1.0
}

fn default_audio_crossfade_curve() -> Curve {
    Curve::Fast
}

fn default_video_crossfade_curve() -> Curve {
    Curve::Linear
}

fn default_time_format() -> TimeFormat {
    TimeFormat::SmpteDrop
}

fn default_sample_rate() -> u32 {
    48000
}

fn default_action_safe_pct() -> u8 {
    90
}

fn default_title_safe_pct() -> u8 {
    80
}

fn sanitize_string_list(
    list: &mut Vec<String>,
    max_items: usize,
    max_len: usize,
    ignore_case: bool,
) {
    let mut cleaned: Vec<String> = Vec::with_capacity(list.len().min(max_items));
    for raw in list.drain(..) {
        let s = raw.trim();
        if s.is_empty() || s.len() > max_len || s.contains('\0') {
            continue;
        }
        let dup = cleaned.iter().any(|existing| {
            if ignore_case {
                existing.eq_ignore_ascii_case(s)
            } else {
                existing == s
            }
        });
        if !dup {
            cleaned.push(s.to_string());
            if cleaned.len() >= max_items {
                break;
            }
        }
    }
    *list = cleaned;
}

/// Número padrão de workers proporcionais aos núcleos disponíveis (§3.6),
/// reservando fôlego para a interface gráfica.
pub fn recommended_worker_threads() -> usize {
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2);
    if cores <= 2 {
        1
    } else {
        (cores - 1).min(8)
    }
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            language: default_lang(),
            theme: default_theme(),
            theme_overrides: ThemeOverrides::default(),
            custom_themes: Vec::new(),
            ram_preview_mb: default_ram_cache_mb(),
            frame_cache_cap: default_frame_cache(),
            worker_threads: 0,
            shortcuts: HashMap::new(),
            window_layout: None,
            edit_layout: EditLayoutPrefs::default(),
            workflow_mode: WorkflowMode::default(),
            track_header: TrackHeaderPrefs::default(),
            trimmer_hidden_buttons: Vec::new(),
            event_hidden_buttons_video: Vec::new(),
            event_hidden_buttons_audio: Vec::new(),
            event_extra_buttons_video: Vec::new(),
            event_extra_buttons_audio: Vec::new(),
            preview_transport_hidden_buttons: Vec::new(),
            preview_retain_split_screen: false,
            preview_saved_split_mode: String::new(),
            custom_cursors: default_custom_cursors(),
            docked_dialogs: Vec::new(),
            pan_crop_presets: Vec::new(),
            show_splash: default_show_splash(),
            system_ui_font: default_system_ui_font(),
            allow_floating_dock: default_allow_floating_dock(),
            display: DisplayPrefs::default(),
            ui_scale_pct: default_ui_scale_pct(),
            show_welcome: default_show_welcome(),
            reopen_last_project: false,
            last_session_project: None,
            double_click_loads_trimmer: false,
            recent_projects: Vec::new(),
            render_favorites: Vec::new(),
            fx_favorites: Vec::new(),
            gen_favorites: Vec::new(),
            max_recent_projects: default_max_recent_projects(),
            autosave_enabled: true,
            autosave_secs: default_autosave_secs(),
            autosave_history_copies: default_autosave_history_copies(),
            project_backup_enabled: true,
            project_backup_copies: default_backup_copies(),
            still_image_secs: default_still_image_secs(),
            large_import_offer: true,
            large_import_mb: default_large_import_mb(),
            render_recent_folders: Vec::new(),
            playback_scroll: PlaybackScrollMode::Page,
            timeline_mouse_scroll: TimelineMouseScroll::ZoomDefault,
            always_draw_marker_lines: true,
            show_tooltips: true,
            default_snapping: true,
            default_auto_crossfades: true,
            cut_to_overlap_secs: default_cut_to_overlap_secs(),
            cut_to_overlap_align: CutToOverlapAlign::default(),
            auto_overlap_multiple_media: false,
            default_audio_crossfade_curve: default_audio_crossfade_curve(),
            default_video_crossfade_curve: default_video_crossfade_curve(),
            default_quantize: true,
            default_show_waveforms: true,
            default_show_thumbs: true,
            default_show_envelopes: true,
            default_loop_playback: false,
            default_preview_quality: PreviewQuality::Preview,
            default_time_format: default_time_format(),
            default_sample_rate: default_sample_rate(),
            action_safe_pct: default_action_safe_pct(),
            title_safe_pct: default_title_safe_pct(),
            safe_guides: SafeGuidesPrefs::default(),
            external_apps: ExternalAppsPrefs::default(),
            default_track: DefaultTrackPrefs::default(),
            user_fx_presets: Vec::new(),
            fx_chains: Vec::new(),
            toolbar_buttons: default_toolbar_buttons(),
            preview_device: PreviewDevicePrefs::default(),
            preview_simulate_device_aspect: true,
            audio_device: AudioDevicePrefs::default(),
            midi_sync: MidiSyncPrefs::default(),
            file_io: FileIoPrefs::default(),
            plugin_folders: Vec::new(),
            advanced_save: AdvancedSavePrefs::default(),
            spacebar_play_pause: true,
        }
    }
}

impl Preferences {
    /// Projeto a reabrir na inicialização com *Abrir automaticamente o último
    /// projeto*: só sem recuperação pendente e se o projeto que estava aberto
    /// ao sair ainda existe.
    pub fn startup_reopen_project(&self, recovery_pending: bool) -> Option<PathBuf> {
        if !self.reopen_last_project || recovery_pending {
            return None;
        }
        let p = PathBuf::from(self.last_session_project.as_deref()?);
        p.is_file().then_some(p)
    }

    pub fn file_path() -> PathBuf {
        util::base_dir().join("preferencias.json")
    }

    pub fn layouts_dir() -> PathBuf {
        util::base_dir().join("layouts")
    }

    pub fn effective_worker_threads(&self) -> usize {
        if self.worker_threads == 0 {
            recommended_worker_threads()
        } else {
            self.worker_threads.clamp(1, 16)
        }
    }

    /// Registra um projeto recente no topo da lista (deduplicado, máx. configurável).
    pub fn record_recent_project(&mut self, path: &std::path::Path) {
        let raw = path.to_string_lossy();
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.len() > 1024 || trimmed.contains('\0') {
            return;
        }
        let cap = self.max_recent_projects.clamp(1, MAX_RECENT_PROJECTS);
        self.recent_projects
            .retain(|p| !p.eq_ignore_ascii_case(trimmed));
        self.recent_projects.insert(0, trimmed.to_string());
        self.recent_projects.truncate(cap);
    }

    pub fn remove_recent_project(&mut self, raw: &str) {
        self.recent_projects
            .retain(|p| !p.eq_ignore_ascii_case(raw));
    }

    pub fn clear_recent_projects(&mut self) {
        self.recent_projects.clear();
    }

    pub fn lang(&self) -> Language {
        Language::from_pref(&self.language)
    }

    pub fn set_lang(&mut self, lang: Language) {
        self.language = lang.code().to_string();
    }

    pub fn sanitize(&mut self) {
        // combinações que o tipo de layout salvo não tem (ex.: Moderno com a
        // timeline no topo, gravado à mão ou por uma versão antiga)
        self.edit_layout.normalize();
        self.theme_overrides.sanitize();
        self.custom_themes.truncate(MAX_CUSTOM_THEMES);
        for ct in &mut self.custom_themes {
            ct.name = ct
                .name
                .chars()
                .filter(|c| !c.is_control())
                .take(64)
                .collect::<String>()
                .trim()
                .to_string();
            ct.base_theme = ct
                .base_theme
                .chars()
                .filter(|c| !c.is_control())
                .take(48)
                .collect::<String>()
                .trim()
                .to_string();
            ct.overrides.sanitize();
        }
        self.custom_themes.retain(|ct| !ct.name.is_empty());
        self.display.sanitize();
        self.language = Language::from_pref(&self.language).code().to_string();
        if self.theme.trim().is_empty() || self.theme.len() > 48 {
            self.theme = default_theme();
        }
        self.ram_preview_mb = self.ram_preview_mb.clamp(32, 8192);
        self.ui_scale_pct = self.ui_scale_pct.clamp(UI_SCALE_MIN, UI_SCALE_MAX);
        self.frame_cache_cap = self.frame_cache_cap.clamp(4, 512);
        self.worker_threads = self.worker_threads.min(16);
        self.max_recent_projects = self.max_recent_projects.clamp(1, MAX_RECENT_PROJECTS);
        self.autosave_secs = self.autosave_secs.clamp(15, 600);
        self.autosave_history_copies = self.autosave_history_copies.clamp(1, 10);
        self.project_backup_copies = self.project_backup_copies.clamp(1, 10);
        if !self.still_image_secs.is_finite() {
            self.still_image_secs = default_still_image_secs();
        }
        self.still_image_secs = self.still_image_secs.clamp(0.5, 60.0);
        self.large_import_mb = self.large_import_mb.clamp(100, 100_000);
        self.render_recent_folders
            .truncate(MAX_RENDER_RECENT_FOLDERS);
        if !self.cut_to_overlap_secs.is_finite() {
            self.cut_to_overlap_secs = default_cut_to_overlap_secs();
        }
        self.cut_to_overlap_secs = self.cut_to_overlap_secs.clamp(0.05, 30.0);
        if self.default_audio_crossfade_curve == Curve::Hold {
            self.default_audio_crossfade_curve = default_audio_crossfade_curve();
        }
        if self.default_video_crossfade_curve == Curve::Hold {
            self.default_video_crossfade_curve = default_video_crossfade_curve();
        }
        if !matches!(self.default_sample_rate, 44100 | 48000 | 96000) {
            self.default_sample_rate = default_sample_rate();
        }
        self.action_safe_pct = self.action_safe_pct.clamp(70, 98);
        self.title_safe_pct = self.title_safe_pct.clamp(50, self.action_safe_pct);
        self.shortcuts.retain(|k, _| !k.is_empty() && k.len() <= 80);
        if self
            .window_layout
            .as_ref()
            .is_some_and(|s| s.trim().is_empty() || s.len() > 260)
        {
            self.window_layout = None;
        }
        sanitize_string_list(
            &mut self.recent_projects,
            self.max_recent_projects,
            1024,
            cfg!(windows),
        );
        sanitize_string_list(&mut self.render_favorites, MAX_RENDER_FAVORITES, 80, false);
        sanitize_string_list(&mut self.fx_favorites, MAX_RENDER_FAVORITES, 80, false);
        sanitize_string_list(&mut self.gen_favorites, MAX_RENDER_FAVORITES, 80, false);
        sanitize_string_list(&mut self.docked_dialogs, 64, 80, false);
        sanitize_string_list(&mut self.event_hidden_buttons_video, 32, 48, false);
        sanitize_string_list(&mut self.event_hidden_buttons_audio, 32, 48, false);
        sanitize_string_list(&mut self.event_extra_buttons_video, 32, 48, false);
        sanitize_string_list(&mut self.event_extra_buttons_audio, 32, 48, false);
        sanitize_string_list(&mut self.preview_transport_hidden_buttons, 32, 48, false);
        if self.preview_saved_split_mode.len() > 32 {
            self.preview_saved_split_mode.clear();
        }
        self.external_apps.sanitize();
        self.default_track.sanitize();
        self.user_fx_presets.truncate(MAX_USER_FX_PRESETS);
        self.user_fx_presets.retain_mut(|p| p.sanitize());
        self.fx_chains.truncate(MAX_SAVED_FX_CHAINS);
        self.fx_chains.retain_mut(|c| c.sanitize());
        self.pan_crop_presets.truncate(MAX_PAN_CROP_PRESETS);
        self.pan_crop_presets.retain_mut(|p| p.sanitize());
        self.toolbar_buttons.truncate(MAX_TOOLBAR_BUTTONS);
        self.toolbar_buttons.retain(|id| {
            let t = id.trim();
            !t.is_empty() && t.len() <= 80 && !t.contains('\0')
        });
        for id in &mut self.toolbar_buttons {
            *id = id.trim().to_string();
        }
        self.preview_device.sanitize();
        self.audio_device.sanitize();
        self.midi_sync.sanitize();
        self.file_io.sanitize();
        self.advanced_save.sanitize();
        sanitize_string_list(
            &mut self.plugin_folders,
            MAX_PLUGIN_FOLDERS,
            MAX_PLUGIN_FOLDER_LEN,
            cfg!(windows),
        );
    }

    /// Mapeia uma pasta de plug-ins. Devolve `false` se o caminho é inválido,
    /// já está na lista ou a lista está cheia.
    pub fn add_plugin_folder(&mut self, path: &std::path::Path) -> bool {
        let raw = path.to_string_lossy();
        let s = raw.trim();
        if s.is_empty()
            || s.len() > MAX_PLUGIN_FOLDER_LEN
            || s.contains('\0')
            || self.plugin_folders.len() >= MAX_PLUGIN_FOLDERS
            || self
                .plugin_folders
                .iter()
                .any(|f| f == s || (cfg!(windows) && f.eq_ignore_ascii_case(s)))
        {
            return false;
        }
        self.plugin_folders.push(s.to_string());
        true
    }

    /// Troca o caminho de uma pasta mapeada (pasta movida ou unidade nova).
    pub fn replace_plugin_folder(&mut self, index: usize, path: &std::path::Path) -> bool {
        let Some(old) = self.plugin_folders.get(index).cloned() else {
            return false;
        };
        self.plugin_folders.remove(index);
        if self.add_plugin_folder(path) {
            let last = self.plugin_folders.len().saturating_sub(1);
            let moved = self.plugin_folders.remove(last);
            self.plugin_folders
                .insert(index.min(self.plugin_folders.len()), moved);
            true
        } else {
            self.plugin_folders
                .insert(index.min(self.plugin_folders.len()), old);
            false
        }
    }

    pub fn load_or_default() -> Self {
        let p = Self::file_path();
        let Ok(bytes) = std::fs::read(p) else {
            return Self::default();
        };
        let Ok(mut prefs) = serde_json::from_slice::<Preferences>(&bytes) else {
            return Self::default();
        };
        prefs.sanitize();
        prefs
    }

    pub fn save(&self) -> Result<(), String> {
        let mut copy = self.clone();
        copy.sanitize();
        let p = Self::file_path();
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(&copy).map_err(|e| e.to_string())?;
        let tmp = p.with_extension("tmp");
        std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod fx_chain_anim_tests {
    use super::*;
    use crate::time::Ticks;

    /// Pacote vindo de arquivo: quadro-chave NaN, negativo ou repetido sai, a
    /// ordem é refeita e curvas e Bézier acompanham cada quadro-chave.
    #[test]
    fn animacao_do_pacote_e_saneada() {
        let t = Ticks::from_raw;
        let mut c = SavedFxChainPref {
            name: "Pulso".into(),
            audio: false,
            items: vec![SavedFxChainItemPref {
                fx_kind: "Sepia".into(),
                enabled: true,
                values: vec![0.5],
                anim: vec![
                    SavedParamAnim {
                        keys: vec![
                            (t(900), 1.0),
                            (t(-5), 0.0),
                            (t(100), f32::NAN),
                            (t(0), 0.2),
                            (t(900), 0.3),
                        ],
                        curves: vec![Curve::Fast, Curve::Slow],
                        ..Default::default()
                    },
                    SavedParamAnim::default(),
                ],
            }],
        };
        assert!(c.sanitize());
        let it = &c.items[0];
        // anim não passa do número de valores
        assert_eq!(it.anim.len(), 1);
        assert_eq!(it.anim[0].keys, vec![(t(0), 0.2), (t(900), 1.0)]);
        assert_eq!(it.anim[0].curves, vec![Curve::default(), Curve::Fast]);
        assert_eq!(it.anim[0].eases, vec![None, None]);
        // pacote antigo, sem animação, continua lendo
        let old: SavedFxChainItemPref =
            serde_json::from_str(r#"{"fx_kind":"Sepia","enabled":true,"values":[0.5]}"#)
                .expect("lê");
        assert!(old.anim.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reabrir_o_ultimo_projeto_so_quando_pedido_e_se_ele_existe() {
        let dir = std::env::temp_dir().join(format!("neoveg_reabrir_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("pasta");
        let proj = dir.join("ultimo.neoveg");
        std::fs::write(&proj, b"x").expect("grava");
        let mut p = Preferences {
            last_session_project: Some(proj.to_string_lossy().into_owned()),
            ..Preferences::default()
        };
        // desligado por padrão, como no VEGAS Pro
        assert!(!p.reopen_last_project);
        assert_eq!(p.startup_reopen_project(false), None);
        p.reopen_last_project = true;
        assert_eq!(p.startup_reopen_project(false), Some(proj.clone()));
        // recuperação pendente tem prioridade
        assert_eq!(p.startup_reopen_project(true), None);
        // projeto apagado ou nenhum projeto aberto ao sair: nada a reabrir
        std::fs::remove_file(&proj).expect("apaga");
        assert_eq!(p.startup_reopen_project(false), None);
        p.last_session_project = None;
        assert_eq!(p.startup_reopen_project(false), None);
        // preferências antigas, sem os campos, abrem com a opção desligada
        let antigo: Preferences = serde_json::from_str("{}").expect("json");
        assert!(!antigo.reopen_last_project && antigo.last_session_project.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preferencias_hostis_sao_saneadas() {
        let raw = r#"{"language":"","theme":"x","ram_preview_mb":99999999,"frame_cache_cap":0,"worker_threads":9999}"#;
        let mut p: Preferences = serde_json::from_str(raw).unwrap();
        p.sanitize();
        assert_eq!(p.language, "pt-BR");
        assert_eq!(p.ram_preview_mb, 8192);
        assert_eq!(p.frame_cache_cap, 4);
        assert_eq!(p.worker_threads, 16);
        assert!(p.show_splash);
        assert!(p.show_welcome);
        assert!(!p.toolbar_buttons.is_empty());

        let hostile_io = FileIoPrefs {
            image_sequence_fps: f32::NAN,
            default_project_dir: "a\0b".repeat(300),
            ..Default::default()
        };
        let mut p2 = Preferences {
            preview_device: PreviewDevicePrefs {
                device_mode: "invalido".into(),
                bg_gray: 250,
                ..Default::default()
            },
            audio_device: AudioDevicePrefs {
                driver_mode: "desconhecido".into(),
                buffer_ms: 99999,
                record_offset_ms: -99999,
                ..Default::default()
            },
            midi_sync: MidiSyncPrefs {
                sync_fps: "999".into(),
                control_surface_sensitivity: f32::INFINITY,
                ..Default::default()
            },
            file_io: hostile_io,
            plugin_folders: {
                let mut v = vec![String::new(), "   ".into(), "x\0y".into(), "a".repeat(5000)];
                v.extend((0..5000).map(|i| format!("G:\\Meu Drive\\plugins{}", i % 40)));
                v.push("G:\\MEU DRIVE\\PLUGINS0".into());
                v
            },
            ..Default::default()
        };
        p2.sanitize();
        assert!(p2.plugin_folders.len() <= MAX_PLUGIN_FOLDERS);
        assert!(p2.plugin_folders.iter().all(|f| !f.trim().is_empty()
            && f.len() <= MAX_PLUGIN_FOLDER_LEN
            && !f.contains('\0')));
        let mut seen = std::collections::HashSet::new();
        assert!(p2
            .plugin_folders
            .iter()
            .all(|f| seen.insert(if cfg!(windows) {
                f.to_ascii_lowercase()
            } else {
                f.clone()
            })));
        assert_eq!(p2.preview_device.device_mode, "secondary_monitor");
        assert_eq!(p2.preview_device.bg_gray, 48);
        assert_eq!(p2.audio_device.driver_mode, "os_default");
        assert_eq!(p2.audio_device.buffer_ms, 250);
        assert_eq!(p2.audio_device.record_offset_ms, -500);
        assert_eq!(p2.midi_sync.sync_fps, "29.97");
        assert_eq!(p2.file_io.image_sequence_fps, 29.97);
        assert!(!p2.file_io.default_project_dir.contains('\0'));

        let p_no_splash: Preferences =
            serde_json::from_str(r#"{"show_splash":false,"show_welcome":false}"#).unwrap();
        assert!(!p_no_splash.show_splash);
        // preferências antigas, sem o campo: fontes do sistema ligadas
        assert!(p_no_splash.system_ui_font);
        assert_eq!(p_no_splash.ui_scale_pct, 100);
        assert!(!p_no_splash.show_welcome);

        let mut p_rec = Preferences {
            recent_projects: vec![
                "".to_string(),
                "a\0b.neoveg".to_string(),
                "proj1.neoveg".to_string(),
                "proj1.neoveg".to_string(),
            ],
            ..Default::default()
        };
        p_rec.sanitize();
        assert_eq!(p_rec.recent_projects, vec!["proj1.neoveg".to_string()]);
        for i in 0..15 {
            p_rec.record_recent_project(std::path::Path::new(&format!("p{i}.neoveg")));
        }
        assert_eq!(p_rec.recent_projects.len(), 10);
        assert_eq!(p_rec.recent_projects[0], "p14.neoveg");
        p_rec.remove_recent_project("p14.neoveg");
        assert_eq!(p_rec.recent_projects[0], "p13.neoveg");

        let mut rf = Preferences::default();
        for i in 0..12 {
            rf.push_render_recent_folder(&format!("C:/r{i}"));
        }
        rf.push_render_recent_folder("C:/r5");
        rf.push_render_recent_folder("  ");
        assert_eq!(rf.render_recent_folders.len(), MAX_RENDER_RECENT_FOLDERS);
        assert_eq!(
            rf.render_recent_folders[0], "C:/r5",
            "a mais recente no topo, sem repetir"
        );
        assert_eq!(
            rf.render_recent_folders
                .iter()
                .filter(|d| *d == "C:/r5")
                .count(),
            1
        );

        let mut p_ext = Preferences {
            max_recent_projects: 999,
            autosave_secs: 1,
            autosave_history_copies: 99,
            project_backup_copies: 0,
            still_image_secs: f32::NAN,
            default_sample_rate: 12345,
            action_safe_pct: 72,
            title_safe_pct: 95,
            ..Default::default()
        };
        p_ext.sanitize();
        assert_eq!(p_ext.max_recent_projects, MAX_RECENT_PROJECTS);
        assert_eq!(p_ext.autosave_secs, 15);
        assert_eq!(p_ext.autosave_history_copies, 10);
        assert_eq!(p_ext.project_backup_copies, 1);
        assert!((p_ext.still_image_secs - 5.0).abs() < f32::EPSILON);
        assert_eq!(p_ext.default_sample_rate, 48000);
        assert_eq!(p_ext.action_safe_pct, 72);
        assert_eq!(p_ext.title_safe_pct, 72);
    }

    #[test]
    fn resolucoes_de_previa_e_aliases_legados() {
        let names: Vec<&str> = PreviewQuality::ALL.iter().map(|q| q.name()).collect();
        assert_eq!(names, vec!["Rascunho", "Prévia", "Boa", "Melhor"]);
        assert_eq!(PreviewQuality::Draft.scale(), 0.25);
        assert_eq!(PreviewQuality::Preview.scale(), 0.5);
        assert_eq!(PreviewQuality::Good.scale(), 1.0);
        assert_eq!(PreviewQuality::Best.scale(), 1.0);
        assert!(PreviewQuality::Draft.prefer_proxy());
        assert!(PreviewQuality::Preview.prefer_proxy());
        assert!(!PreviewQuality::Good.prefer_proxy());
        assert!(!PreviewQuality::Best.prefer_proxy());

        for (raw, expected) in [
            ("DraftQuarter", PreviewQuality::Draft),
            ("DraftHalf", PreviewQuality::Draft),
            ("DraftFull", PreviewQuality::Draft),
            ("PreviewQuarter", PreviewQuality::Preview),
            ("PreviewHalf", PreviewQuality::Preview),
            ("PreviewFull", PreviewQuality::Preview),
            ("GoodQuarter", PreviewQuality::Good),
            ("GoodHalf", PreviewQuality::Good),
            ("GoodFull", PreviewQuality::Good),
            ("BestQuarter", PreviewQuality::Best),
            ("BestHalf", PreviewQuality::Best),
            ("BestFull", PreviewQuality::Best),
        ] {
            let json = format!(r#"{{"default_preview_quality":"{raw}"}}"#);
            let parsed: Preferences = serde_json::from_str(&json).unwrap();
            assert_eq!(parsed.default_preview_quality, expected);
        }
    }

    #[test]
    fn botoes_do_cabecalho_tem_padrao_e_sobrevivem_a_ida_e_volta() {
        // preferências antigas, sem o campo: todos os botões visíveis
        let p: Preferences = serde_json::from_str("{}").unwrap();
        assert_eq!(p.track_header, TrackHeaderPrefs::default());
        assert!(p.track_header.get(true).solo && p.track_header.get(false).fx);
        // campo parcial: o que falta fica visível
        let p: Preferences =
            serde_json::from_str(r#"{"track_header":{"audio":{"mute":false}}}"#).unwrap();
        assert!(!p.track_header.audio.mute && p.track_header.audio.solo);
        assert_eq!(p.track_header.video, HeaderButtons::default());
        let mut p = Preferences::default();
        p.track_header.set(true, HeaderButtons::all(false));
        let back: Preferences = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(back.track_header.get(true), HeaderButtons::all(false));
        assert_eq!(back.track_header.get(false), HeaderButtons::default());
    }

    #[test]
    fn aba_exibicao_padroes_limites_e_ida_e_volta() {
        let mut d = DisplayPrefs::default();
        assert_eq!(d.icon_strength_pct, 100);
        assert!(!d.auto_hide_dock && !d.reverse_event_bg);
        d.set_track_color(2, Some([1, 2, 3]));
        d.set_track_color(99, Some([9, 9, 9]));
        assert_eq!(d.track_color(2), Some([1, 2, 3]));
        assert_eq!(d.track_color(99), None);
        d.icon_strength_pct = 9999;
        d.sanitize();
        assert_eq!(d.icon_strength_pct, DisplayPrefs::ICON_STRENGTH_MAX);
        let p = Preferences {
            display: d.clone(),
            ..Default::default()
        };
        let back: Preferences = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(back.display, d);
        // preferências antigas, sem o campo, abrem com os padrões
        let old: DisplayPrefs = serde_json::from_str("{}").unwrap();
        assert_eq!(old, DisplayPrefs::default());
    }

    #[test]
    fn tipos_de_layout_e_aliases_funcionam() {
        assert_eq!(LayoutType::ALL.len(), 4);
        assert_eq!(LayoutType::from_pref("moderno"), LayoutType::Moderno);
        assert_eq!(LayoutType::from_pref("Modern"), LayoutType::Moderno);
        // na geração Moderno a timeline fica sempre embaixo
        let mut m = EditLayoutPrefs::for_type(LayoutType::Moderno);
        assert!(m.timeline_at_bottom && m.master_bus_docked && m.transport_at_bottom);
        assert!(!LayoutType::Moderno.allows_timeline_on_top());
        m.timeline_at_bottom = false;
        m.normalize();
        assert!(
            m.timeline_at_bottom,
            "preferência salva com timeline no topo é corrigida"
        );
        let mut r = EditLayoutPrefs::for_type(LayoutType::Magix);
        r.timeline_at_bottom = false;
        r.apply_type(LayoutType::Moderno);
        assert!(r.timeline_at_bottom);
        assert_eq!(
            LayoutType::SonicFoundry.default_theme_id(),
            "vegas-classico"
        );
        assert_eq!(LayoutType::Sony.default_theme_id(), "vegas-prata");
        assert_eq!(LayoutType::Magix.default_theme_id(), "vegas-escuro");
        assert_eq!(LayoutType::Moderno.default_theme_id(), "vegas-moderno");
        assert_eq!(
            IconStyle::Auto.resolve(LayoutType::Moderno),
            IconStyle::Modern
        );
        assert_eq!(
            IconStyle::Auto.resolve(LayoutType::Sony),
            IconStyle::Classic
        );
        assert_eq!(
            IconStyle::Auto.resolve(LayoutType::Magix),
            IconStyle::Colored
        );
        // Resolução automática por tema + layout: Brancos, Cinzas e Coloridos do VEGAS
        assert_eq!(
            IconStyle::Auto.resolve_for(LayoutType::Magix, "vegas-escuro"),
            IconStyle::White
        );
        assert_eq!(
            IconStyle::Auto.resolve_for(LayoutType::Moderno, "vegas-moderno"),
            IconStyle::White
        );
        assert_eq!(
            IconStyle::Auto.resolve_for(LayoutType::Magix, "vegas-medio"),
            IconStyle::Gray
        );
        assert_eq!(
            IconStyle::Auto.resolve_for(LayoutType::Magix, "vegas-claro"),
            IconStyle::Gray
        );
        assert_eq!(
            IconStyle::Auto.resolve_for(LayoutType::Magix, "vegas-branco"),
            IconStyle::Gray
        );
        assert_eq!(
            IconStyle::Auto.resolve_for(LayoutType::SonicFoundry, "vegas-classico"),
            IconStyle::Colored
        );
        assert_eq!(
            IconStyle::Auto.resolve_for(LayoutType::Sony, "vegas-prata"),
            IconStyle::Colored
        );
        assert_eq!(
            IconStyle::White.resolve_for(LayoutType::Magix, "vegas-claro"),
            IconStyle::White
        );
        assert_eq!(
            IconStyle::Gray.resolve_for(LayoutType::Magix, "vegas-escuro"),
            IconStyle::Gray
        );
        assert_eq!(
            IconStyle::Colored.resolve_for(LayoutType::Moderno, "vegas-moderno"),
            IconStyle::Colored
        );
        let back: LayoutType =
            serde_json::from_str(&serde_json::to_string(&LayoutType::Moderno).unwrap()).unwrap();
        assert_eq!(back, LayoutType::Moderno);
        assert_eq!(
            LayoutType::from_pref("Sonic Fonudry"),
            LayoutType::SonicFoundry
        );
        assert_eq!(
            LayoutType::from_pref("Sonic Foundry"),
            LayoutType::SonicFoundry
        );
        assert_eq!(LayoutType::from_pref("Sony"), LayoutType::Sony);
        assert_eq!(LayoutType::from_pref("MAGIX"), LayoutType::Magix);
        assert_eq!(LayoutType::from_pref("desconhecido"), LayoutType::Magix);
        // os nomes mostrados na interface também são aceitos
        for lt in LayoutType::ALL {
            assert_eq!(LayoutType::from_pref(lt.label()), lt);
            assert_eq!(LayoutType::from_pref(lt.id()), lt);
        }

        let sf = EditLayoutPrefs::for_type(LayoutType::SonicFoundry);
        assert!(!sf.timeline_at_bottom);
        assert!(!sf.tabs_at_top);
        assert!(!sf.transport_at_bottom);
        assert!(sf.master_bus_docked);
        assert_eq!(sf.master_bus_placement, MasterBusPlacement::WithPreview);

        let sony = EditLayoutPrefs::for_type(LayoutType::Sony);
        assert!(sony.timeline_at_bottom);
        assert!(!sony.tabs_at_top);
        assert!(sony.transport_at_bottom);
        assert!(sony.master_bus_docked);
        assert_eq!(sony.master_bus_placement, MasterBusPlacement::Center);

        let magix = EditLayoutPrefs::for_type(LayoutType::Magix);
        assert!(magix.timeline_at_bottom);
        assert!(!magix.tabs_at_top);
        assert!(magix.transport_at_bottom);
        assert!(magix.master_bus_docked);
        assert_eq!(magix.master_bus_placement, MasterBusPlacement::Right);
        // preferências salvas antes do campo: Master Bus à direita
        let old: EditLayoutPrefs = serde_json::from_str(r#"{"layout_type":"Sony"}"#).unwrap();
        assert_eq!(old.master_bus_placement, MasterBusPlacement::Right);

        let raw = r#"{"edit_layout":{"layout_type":"Sonic Fonudry"}}"#;
        let p: Preferences = serde_json::from_str(raw).unwrap();
        assert_eq!(p.edit_layout.layout_type, LayoutType::SonicFoundry);
    }

    #[test]
    fn external_apps_prefs_sanitizam_entradas_hostis() {
        let raw = r#"{"external_apps":{"photocraft_path":"  /usr/bin/photocraft  ","blender_path":"bad\u0000path","rpc_timeout_secs":9999}}"#;
        let mut p: Preferences = serde_json::from_str(raw).unwrap();
        p.sanitize();
        assert_eq!(
            p.external_apps.path_for("photocraft"),
            "/usr/bin/photocraft"
        );
        assert_eq!(p.external_apps.path_for("blender"), "");
        assert_eq!(p.external_apps.rpc_timeout_secs, 300);
        assert!(p.external_apps.watch_edited_copies);
    }

    #[test]
    fn escala_da_interface_fica_nos_limites_com_entrada_hostil() {
        let mut p = Preferences::default();
        assert_eq!(p.ui_scale_factor(), 1.0);
        assert_eq!(p.step_ui_scale(Some(1)), 110);
        assert_eq!(p.step_ui_scale(Some(-2)), 90);
        assert_eq!(p.step_ui_scale(None), 100);
        assert_eq!(p.step_ui_scale(Some(i32::MAX)), UI_SCALE_MAX);
        assert_eq!(p.step_ui_scale(Some(i32::MIN)), UI_SCALE_MIN);
        // arquivo de preferências com valor fora da faixa
        let mut h: Preferences = serde_json::from_str(r#"{"ui_scale_pct":0}"#).unwrap();
        assert_eq!(h.ui_scale_factor(), f32::from(UI_SCALE_MIN) / 100.0);
        h.sanitize();
        assert_eq!(h.ui_scale_pct, UI_SCALE_MIN);
        let mut h: Preferences = serde_json::from_str(r#"{"ui_scale_pct":65535}"#).unwrap();
        assert_eq!(h.step_ui_scale(Some(1)), UI_SCALE_MAX);
        h.sanitize();
        assert_eq!(h.ui_scale_pct, UI_SCALE_MAX);
        assert!(serde_json::from_str::<Preferences>(r#"{"ui_scale_pct":-5}"#).is_err());
    }

    #[test]
    fn workflow_mode_padrao_e_roundtrip_json() {
        let def = Preferences::default();
        assert_eq!(def.workflow_mode, WorkflowMode::Intermediate);

        // JSON antigo sem o campo cai no padrão Intermediário
        let legacy: Preferences = serde_json::from_str(r#"{"language":"pt-BR"}"#).unwrap();
        assert_eq!(legacy.workflow_mode, WorkflowMode::Intermediate);

        let classic = Preferences {
            workflow_mode: WorkflowMode::Classic,
            ..Default::default()
        };
        let json = serde_json::to_string(&classic).unwrap();
        let back: Preferences = serde_json::from_str(&json).unwrap();
        assert_eq!(back.workflow_mode, WorkflowMode::Classic);

        for m in WorkflowMode::ALL {
            assert!(!m.label_in(Language::PtBr).is_empty());
            assert!(!m.description_in(Language::PtBr).is_empty());
        }
    }

    #[test]
    fn header_buttons_e_botoes_extras_roundtrip() {
        let def = HeaderButtons::default();
        assert!(def.automation && def.compositing_mode);
        assert!(
            !def.lock
                && !def.bypass_motion_blur
                && !def.expand_layers
                && !def.parent_motion
                && !def.record_input
        );
        let all_on = HeaderButtons::all(true);
        assert!(
            all_on.lock
                && all_on.bypass_motion_blur
                && all_on.expand_layers
                && all_on.parent_motion
                && all_on.record_input
                && all_on.automation
                && all_on.compositing_mode
        );
        let all_off = HeaderButtons::all(false);
        assert!(!all_off.automation && !all_off.compositing_mode && !all_off.lock);

        let p = Preferences {
            event_extra_buttons_video: vec!["mute".into(), "freeze_frame".into()],
            event_extra_buttons_audio: vec!["invert_phase".into()],
            preview_transport_hidden_buttons: vec!["record".into()],
            preview_retain_split_screen: true,
            preview_saved_split_mode: "fx_bypass".into(),
            ..Preferences::default()
        };
        let json = serde_json::to_string(&p).unwrap();
        let mut back: Preferences = serde_json::from_str(&json).unwrap();
        back.sanitize();
        assert_eq!(back.event_extra_buttons_video, p.event_extra_buttons_video);
        assert_eq!(back.event_extra_buttons_audio, p.event_extra_buttons_audio);
        assert_eq!(
            back.preview_transport_hidden_buttons,
            p.preview_transport_hidden_buttons
        );
        assert!(back.preview_retain_split_screen);
        assert_eq!(back.preview_saved_split_mode, "fx_bypass");
    }

    #[test]
    fn theme_overrides_e_temas_personalizados_roundtrip_e_hostis() {
        let mut p = Preferences {
            theme_overrides: ThemeOverrides {
                brightness_pct: 999,
                corner_radius: Some(99),
                classic_bevel: Some(true),
                accent: Some([255, 128, 32]),
                ..ThemeOverrides::default()
            },
            custom_themes: vec![
                CustomThemePreset {
                    name: "  Meu VEGAS Azul\0  ".into(),
                    base_theme: "vegas-escuro".into(),
                    overrides: ThemeOverrides {
                        brightness_pct: -100,
                        panel_fill: Some([24, 28, 36]),
                        ..ThemeOverrides::default()
                    },
                },
                CustomThemePreset {
                    name: "   ".into(),
                    base_theme: "vegas-escuro".into(),
                    overrides: ThemeOverrides::default(),
                },
            ],
            ..Preferences::default()
        };
        p.sanitize();
        assert_eq!(
            p.theme_overrides.brightness_pct,
            ThemeOverrides::MAX_BRIGHTNESS
        );
        assert_eq!(
            p.theme_overrides.corner_radius,
            Some(ThemeOverrides::MAX_CORNER_RADIUS)
        );
        assert_eq!(p.custom_themes.len(), 1);
        assert_eq!(p.custom_themes[0].name, "Meu VEGAS Azul");
        assert_eq!(
            p.custom_themes[0].overrides.brightness_pct,
            ThemeOverrides::MIN_BRIGHTNESS
        );
        let json = serde_json::to_string(&p).unwrap();
        let back: Preferences = serde_json::from_str(&json).unwrap();
        assert_eq!(back.theme_overrides, p.theme_overrides);
        assert_eq!(back.custom_themes, p.custom_themes);
    }
}
