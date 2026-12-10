//! Modelo de dados do projeto (equivalente ao arquivo .veg do VEGAS Pro).
//!
//! Conceitos seguem a terminologia dos manuais:
//! projeto -> trilhas (track list) -> eventos (events) que referenciam mídias do
//! "Project Media", com fades, envelopes, pan/crop, track motion, efeitos
//! (event FX / track FX / master bus FX), transições, marcadores e regiões.

pub use crate::curve::*;
pub use crate::time::*;
pub use neoveg_common::ease::{EaseKey, EaseMode, EaseSide, KeyEase};
use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Projeto
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProjectSettings {
    pub width: u32,
    pub height: u32,
    pub fps: FrameRate,
    /// Usa contagem SMPTE Drop-Frame (`HH:MM:SS;FF`) quando a taxa é 29,97 ou 59,94.
    #[serde(default = "yes")]
    pub drop_frame: bool,
    pub sample_rate: u32,
    #[serde(default = "default_bg")]
    pub background: [f32; 3],
    /// Indica se o formato do projeto foi escolhido explicitamente pelo usuário (§3.1).
    #[serde(default)]
    pub manually_configured: bool,
    /// Layout de canais da mixagem (estéreo ou 5.1 surround).
    #[serde(default)]
    pub channel_layout: ChannelLayout,
    /// Modo de visualização/renderização 3D estereoscópica (manual p. 426).
    #[serde(default)]
    pub stereo_3d: Stereo3dMode,
    /// Distância interocular da câmera estereoscópica 3D (em fração da largura do quadro).
    #[serde(default = "default_stereo_interocular")]
    pub stereo_3d_interocular: f32,
    /// Plano de convergência Z da câmera estereoscópica 3D (0.0 = plano da tela).
    #[serde(default)]
    pub stereo_3d_convergence: f32,
    /// Tempo musical em batidas por minuto para régua e grade de compassos (p. 232).
    #[serde(default = "default_bpm")]
    pub bpm: f64,
    /// Formato de pixel do projeto (8-bit ou 32-bit ponto flutuante).
    #[serde(default)]
    pub pixel_format: crate::color::PixelFormat,
    /// Gama de composição (2,222 vídeo ou 1,000 linear).
    #[serde(default)]
    pub compositing_gamma: crate::color::CompositingGamma,
    /// Espaço de cor do projeto / ACES.
    #[serde(default)]
    pub color_space: crate::color::ProjectColorSpace,
    /// Transformação de visualização na prévia (View Transform).
    #[serde(default)]
    pub view_transform: crate::color::ViewTransform,
    /// Ordem dos campos (Propriedades do projeto → Vídeo).
    #[serde(default)]
    pub field_order: FieldOrder,
    /// Proporção do pixel (1,0 = quadrado).
    #[serde(default = "default_pixel_aspect")]
    pub pixel_aspect: f32,
    /// Qualidade da renderização em resolução total.
    #[serde(default)]
    pub render_quality: RenderQuality,
    /// Método de desentrelaçamento.
    #[serde(default)]
    pub deinterlace: DeinterlaceMethod,
    /// Ajustar a mídia de origem para combinar melhor com o projeto.
    #[serde(default = "default_true_setting")]
    pub adapt_source_media: bool,
    /// Profundidade de bits do áudio do projeto (16, 24 ou 32).
    #[serde(default = "default_audio_bit_depth")]
    pub audio_bit_depth: u16,
    /// Qualidade da reamostragem e do esticamento de áudio.
    #[serde(default)]
    pub resample_quality: RenderQuality,
    /// Batidas por compasso (Propriedades do projeto → Régua).
    #[serde(default = "default_beats")]
    pub beats_per_measure: u32,
    /// Figura que vale uma batida (2, 4, 8 ou 16).
    #[serde(default = "default_beats")]
    pub beat_note: u32,
    /// Informações do projeto (Propriedades do projeto → Resumo).
    #[serde(default)]
    pub summary: ProjectSummary,
    /// Dados do CD de áudio (Propriedades do projeto → CD de áudio).
    #[serde(default)]
    pub audio_cd: AudioCdInfo,
    /// Rotação de saída do projeto (*Creating rotated projects*, sinalização digital / vertical).
    #[serde(default)]
    pub output_rotation: OutputRotation,
    /// Modo de panorâmica (panning) estéreo padrão do projeto (VEGAS Pro Audio Panning Modes).
    #[serde(default)]
    pub pan_mode: AudioPanMode,
}

/// Modo de lei de panorâmica (panning) estéreo (paridade com *Audio Panning Modes* do VEGAS Pro).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AudioPanMode {
    /// Soma os canais (L+R) mantendo volume total ao deslocar para um lado (0 dB centro, +6 dB nos extremos se mono).
    AddChannels,
    /// Balanço 0 dB (padrão clássico: atenua o canal oposto linearmente, 0 dB no centro).
    #[default]
    Balance0dB,
    /// Balanço -3 dB no centro.
    BalanceMinus3dB,
    /// Balanço -6 dB no centro.
    BalanceMinus6dB,
    /// Potência constante (seno/cosseno, -3 dB no centro).
    ConstantPower,
    /// Modo Cinema/Filme (curva suave -4,5 dB no centro).
    Film,
}

impl AudioPanMode {
    pub const ALL: [Self; 6] = [
        Self::AddChannels,
        Self::Balance0dB,
        Self::BalanceMinus3dB,
        Self::BalanceMinus6dB,
        Self::ConstantPower,
        Self::Film,
    ];

    pub fn name_in(self, lang: neoveg_common::Language) -> &'static str {
        let pt = match self {
            Self::AddChannels => "Somar canais (0 dB centro)",
            Self::Balance0dB => "Balanço (0 dB centro)",
            Self::BalanceMinus3dB => "Balanço (-3 dB centro)",
            Self::BalanceMinus6dB => "Balanço (-6 dB centro)",
            Self::ConstantPower => "Potência constante (-3 dB)",
            Self::Film => "Filme (-4,5 dB centro)",
        };
        neoveg_common::tr(lang, pt)
    }

    pub fn name(self) -> &'static str {
        self.name_in(neoveg_common::Language::PtBr)
    }

    /// Aplica o modo de panorâmica estéreo a uma amostra `(l, r)` com `pan in [-1.0, 1.0]`.
    #[inline]
    pub fn apply_stereo(self, l: f32, r: f32, pan: f32) -> (f32, f32) {
        let p = if pan.is_finite() {
            pan.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        match self {
            Self::AddChannels => {
                // Em Add Channels, o canal oposto é parcialmente somado ao canal alvo
                // para preservar conteúdo estéreo ao panoramizar.
                if p < 0.0 {
                    let a = -p;
                    (l + r * a, r * (1.0 - a))
                } else if p > 0.0 {
                    let a = p;
                    (l * (1.0 - a), r + l * a)
                } else {
                    (l, r)
                }
            }
            Self::Balance0dB => {
                let gl = (1.0 - p).min(1.0);
                let gr = (1.0 + p).min(1.0);
                (l * gl, r * gr)
            }
            Self::BalanceMinus3dB => {
                // Centro = -3 dB (~0.7071), extremo = 0 dB (1.0)
                const C3: f32 = std::f32::consts::FRAC_1_SQRT_2;
                let (gl, gr) = if p < 0.0 {
                    let a = -p;
                    (C3 + (1.0 - C3) * a, C3 * (1.0 - a))
                } else {
                    let a = p;
                    (C3 * (1.0 - a), C3 + (1.0 - C3) * a)
                };
                (l * gl, r * gr)
            }
            Self::BalanceMinus6dB => {
                // Centro = -6 dB (0.5), extremo = 0 dB (1.0)
                let gl = 0.5 * (1.0 - p);
                let gr = 0.5 * (1.0 + p);
                (l * gl, r * gr)
            }
            Self::ConstantPower => {
                let angle = (p + 1.0) * 0.25 * std::f32::consts::PI;
                (l * angle.cos(), r * angle.sin())
            }
            Self::Film => {
                // -4.5 dB no centro (~0.5957), curva de potência 0.75
                let u = (p + 1.0) * 0.5;
                let gl = (1.0 - u).max(0.0).powf(0.75);
                let gr = u.max(0.0).powf(0.75);
                (l * gl, r * gr)
            }
        }
    }
}

/// Rotação de saída aplicada ao quadro final do projeto (Propriedades do projeto → Vídeo).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OutputRotation {
    #[default]
    Deg0,
    Cw90,
    Ccw90,
    Deg180,
}

impl OutputRotation {
    pub const ALL: [Self; 4] = [Self::Deg0, Self::Cw90, Self::Ccw90, Self::Deg180];

    pub fn name_in(self, lang: neoveg_common::Language) -> &'static str {
        let pt = match self {
            Self::Deg0 => "0° (Original)",
            Self::Cw90 => "90° sentido horário",
            Self::Ccw90 => "90° sentido anti-horário",
            Self::Deg180 => "180° (Invertido)",
        };
        neoveg_common::tr(lang, pt)
    }

    pub fn name(self) -> &'static str {
        self.name_in(neoveg_common::Language::PtBr)
    }

    pub fn swaps_axes(self) -> bool {
        matches!(self, Self::Cw90 | Self::Ccw90)
    }
}

fn default_bpm() -> f64 {
    120.0
}

fn default_pixel_aspect() -> f32 {
    1.0
}

fn default_true_setting() -> bool {
    true
}

fn default_audio_bit_depth() -> u16 {
    16
}

fn default_beats() -> u32 {
    4
}

/// Tamanho máximo de cada campo de texto do Resumo.
pub const SUMMARY_FIELD_MAX: usize = 4096;

/// Informações textuais do projeto (aba *Resumo*).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectSummary {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub engineer: String,
    #[serde(default)]
    pub copyright: String,
    #[serde(default)]
    pub comments: String,
}

/// Dados do CD de áudio (aba *CD de áudio*), usados na exportação `.cue`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioCdInfo {
    /// Código UPC/EAN do disco (12 ou 13 dígitos; vazio = nenhum).
    #[serde(default)]
    pub upc: String,
    /// Número da primeira faixa (1..99).
    #[serde(default = "default_first_track")]
    pub first_track: u32,
}

fn default_first_track() -> u32 {
    1
}

impl Default for AudioCdInfo {
    fn default() -> Self {
        AudioCdInfo {
            upc: String::new(),
            first_track: 1,
        }
    }
}

impl AudioCdInfo {
    /// O código para a linha `CATALOG` (13 dígitos), se o UPC for válido.
    pub fn catalog(&self) -> Option<String> {
        let digits: String = self.upc.chars().filter(char::is_ascii_digit).collect();
        match digits.len() {
            13 => Some(digits),
            12 => Some(format!("0{digits}")),
            _ => None,
        }
    }
}

/// Ordem dos campos do vídeo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum FieldOrder {
    #[default]
    Progressive,
    UpperFirst,
    LowerFirst,
}

impl FieldOrder {
    pub const ALL: [FieldOrder; 3] = [
        FieldOrder::Progressive,
        FieldOrder::UpperFirst,
        FieldOrder::LowerFirst,
    ];
    pub fn name_in(self, lang: neoveg_common::Language) -> &'static str {
        let pt = match self {
            FieldOrder::Progressive => "Nenhuma (progressivo)",
            FieldOrder::UpperFirst => "Campo superior primeiro",
            FieldOrder::LowerFirst => "Campo inferior primeiro",
        };
        neoveg_common::tr(lang, pt)
    }
}

/// Qualidade de renderização / reamostragem.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum RenderQuality {
    Draft,
    Preview,
    #[default]
    Good,
    Best,
}

impl RenderQuality {
    pub const ALL: [RenderQuality; 4] = [
        RenderQuality::Draft,
        RenderQuality::Preview,
        RenderQuality::Good,
        RenderQuality::Best,
    ];
    pub fn name_in(self, lang: neoveg_common::Language) -> &'static str {
        let pt = match self {
            RenderQuality::Draft => "Rascunho",
            RenderQuality::Preview => "Prévia",
            RenderQuality::Good => "Boa",
            RenderQuality::Best => "Melhor",
        };
        neoveg_common::tr(lang, pt)
    }
}

/// Método de desentrelaçamento.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum DeinterlaceMethod {
    #[default]
    None,
    BlendFields,
    Interpolate,
}

impl DeinterlaceMethod {
    pub const ALL: [DeinterlaceMethod; 3] = [
        DeinterlaceMethod::None,
        DeinterlaceMethod::BlendFields,
        DeinterlaceMethod::Interpolate,
    ];
    pub fn name_in(self, lang: neoveg_common::Language) -> &'static str {
        let pt = match self {
            DeinterlaceMethod::None => "Nenhum",
            DeinterlaceMethod::BlendFields => "Mesclar campos",
            DeinterlaceMethod::Interpolate => "Interpolar campos",
        };
        neoveg_common::tr(lang, pt)
    }
}

fn default_stereo_interocular() -> f32 {
    0.035
}

/// Modo 3D estereoscópico do projeto (*Project Properties → Video → Stereoscopic 3D mode*).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum Stereo3dMode {
    #[default]
    Off,
    AnaglyphRedCyan,
    SideBySideHalf,
    SideBySideFull,
    TopBottomHalf,
    LeftOnly,
    RightOnly,
}

impl Stereo3dMode {
    pub const ALL: [Stereo3dMode; 7] = [
        Stereo3dMode::Off,
        Stereo3dMode::AnaglyphRedCyan,
        Stereo3dMode::SideBySideHalf,
        Stereo3dMode::SideBySideFull,
        Stereo3dMode::TopBottomHalf,
        Stereo3dMode::LeftOnly,
        Stereo3dMode::RightOnly,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Stereo3dMode::Off => "Desligado (2D)",
            Stereo3dMode::AnaglyphRedCyan => "Anáglifo (Vermelho / Ciano)",
            Stereo3dMode::SideBySideHalf => "Lado a lado (50% largura)",
            Stereo3dMode::SideBySideFull => "Lado a lado (largura cheia)",
            Stereo3dMode::TopBottomHalf => "Acima / Abaixo (50% altura)",
            Stereo3dMode::LeftOnly => "Somente olho esquerdo",
            Stereo3dMode::RightOnly => "Somente olho direito",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Stereo3dMode::Off => "2D",
            Stereo3dMode::AnaglyphRedCyan => "3D Anáglifo",
            Stereo3dMode::SideBySideHalf => "3D L/R 50%",
            Stereo3dMode::SideBySideFull => "3D L/R 100%",
            Stereo3dMode::TopBottomHalf => "3D Cima/Baixo",
            Stereo3dMode::LeftOnly => "3D Esq.",
            Stereo3dMode::RightOnly => "3D Dir.",
        }
    }
}

/// Disposição de origem dos dois olhos em um clipe/evento 3D estereoscópico.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum Stereo3dSourceLayout {
    #[default]
    Mono2D,
    SideBySideHalf,
    SideBySideFull,
    TopBottomHalf,
}

impl Stereo3dSourceLayout {
    pub const ALL: [Stereo3dSourceLayout; 4] = [
        Stereo3dSourceLayout::Mono2D,
        Stereo3dSourceLayout::SideBySideHalf,
        Stereo3dSourceLayout::SideBySideFull,
        Stereo3dSourceLayout::TopBottomHalf,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Stereo3dSourceLayout::Mono2D => "2D padrão (sintetizar profundidade)",
            Stereo3dSourceLayout::SideBySideHalf => "Lado a lado (50%)",
            Stereo3dSourceLayout::SideBySideFull => "Lado a lado (completo)",
            Stereo3dSourceLayout::TopBottomHalf => "Acima / Abaixo (50%)",
        }
    }
}

/// Ajuste 3D estereoscópico por evento de vídeo (convergência horizontal e inversão L/R).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Stereo3dClip {
    pub layout: Stereo3dSourceLayout,
    pub swap_lr: bool,
    /// Deslocamento horizontal relativo à largura do quadro (`-0.25..=0.25`).
    pub horizontal_offset: f32,
}

impl Stereo3dClip {
    pub fn sanitized(self) -> Self {
        let off = if self.horizontal_offset.is_finite() {
            self.horizontal_offset.clamp(-0.25, 0.25)
        } else {
            0.0
        };
        Self {
            layout: self.layout,
            swap_lr: self.swap_lr,
            horizontal_offset: off,
        }
    }

    pub fn is_default(&self) -> bool {
        self.layout == Stereo3dSourceLayout::Mono2D
            && !self.swap_lr
            && self.horizontal_offset.abs() <= 1e-6
    }
}

fn is_false(v: &bool) -> bool {
    !*v
}

/// Layout de canais do projeto (*Project Properties → Audio → Master bus mode*).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum ChannelLayout {
    #[default]
    Stereo,
    /// 5.1 na ordem FL, FR, C, LFE, BL, BR (ver `engine::surround`).
    Surround51,
}

impl ChannelLayout {
    pub const ALL: [ChannelLayout; 2] = [ChannelLayout::Stereo, ChannelLayout::Surround51];

    pub fn channels(self) -> usize {
        match self {
            ChannelLayout::Stereo => 2,
            ChannelLayout::Surround51 => 6,
        }
    }

    pub fn name_in(self, lang: neoveg_common::Language) -> &'static str {
        let pt = match self {
            ChannelLayout::Stereo => "Estéreo",
            ChannelLayout::Surround51 => "5.1 Surround",
        };
        neoveg_common::tr(lang, pt)
    }

    pub fn name(self) -> &'static str {
        self.name_in(neoveg_common::Language::PtBr)
    }
}

/// Posição no *Surround Panner* 5.1. `x`: -1 esquerda .. 1 direita;
/// `y`: -1 frente .. 1 trás. `lfe`: nível linear 0..1 enviado ao LFE.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SurroundPan {
    #[serde(default)]
    pub x: f32,
    #[serde(default = "minus_one")]
    pub y: f32,
    /// Usa o alto-falante central; sem ele, a frente vira um par fantasma L/R.
    #[serde(default = "yes")]
    pub use_center: bool,
    #[serde(default)]
    pub lfe: f32,
}

impl Default for SurroundPan {
    fn default() -> Self {
        SurroundPan {
            x: 0.0,
            y: -1.0,
            use_center: true,
            lfe: 0.0,
        }
    }
}

impl SurroundPan {
    /// Valores finitos e dentro da faixa (entrada hostil, §0.4).
    pub fn sanitized(self) -> Self {
        let fin = |v: f32, d: f32| if v.is_finite() { v } else { d };
        SurroundPan {
            x: fin(self.x, 0.0).clamp(-1.0, 1.0),
            y: fin(self.y, -1.0).clamp(-1.0, 1.0),
            use_center: self.use_center,
            lfe: fin(self.lfe, 0.0).clamp(0.0, 1.0),
        }
    }
}

fn minus_one() -> f32 {
    -1.0
}

fn default_bg() -> [f32; 3] {
    [0.0, 0.0, 0.0]
}

impl Default for ProjectSettings {
    fn default() -> Self {
        ProjectSettings {
            width: 1920,
            height: 1080,
            fps: FrameRate::FPS_29_97,
            drop_frame: true,
            sample_rate: 48000,
            background: default_bg(),
            manually_configured: false,
            channel_layout: ChannelLayout::Stereo,
            stereo_3d: Stereo3dMode::Off,
            stereo_3d_interocular: default_stereo_interocular(),
            stereo_3d_convergence: 0.0,
            bpm: default_bpm(),
            pixel_format: crate::color::PixelFormat::Bits8,
            compositing_gamma: crate::color::CompositingGamma::Gamma2_222,
            color_space: crate::color::ProjectColorSpace::DefaultSrgb,
            view_transform: crate::color::ViewTransform::Off,
            field_order: FieldOrder::Progressive,
            pixel_aspect: default_pixel_aspect(),
            render_quality: RenderQuality::Good,
            deinterlace: DeinterlaceMethod::None,
            adapt_source_media: true,
            audio_bit_depth: default_audio_bit_depth(),
            resample_quality: RenderQuality::Good,
            beats_per_measure: default_beats(),
            beat_note: default_beats(),
            summary: ProjectSummary::default(),
            audio_cd: AudioCdInfo::default(),
            output_rotation: OutputRotation::Deg0,
            pan_mode: AudioPanMode::Balance0dB,
        }
    }
}

impl ProjectSettings {
    pub fn frame_dur(&self) -> Ticks {
        self.fps.ticks_per_frame()
    }
    pub fn quantize(&self, t: Ticks) -> Ticks {
        self.fps.quantize(t)
    }
    pub fn effective_time_format(&self, fmt: TimeFormat) -> TimeFormat {
        if fmt == TimeFormat::SmpteDrop && !self.drop_frame {
            TimeFormat::SmpteNonDrop
        } else {
            fmt
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Project {
    pub settings: ProjectSettings,
    pub media: Vec<MediaItem>,
    pub tracks: Vec<Track>,
    #[serde(default)]
    pub markers: Vec<Marker>,
    #[serde(default)]
    pub regions: Vec<Region>,
    #[serde(default)]
    pub master: MasterBus,
    /// Barramentos auxiliares de áudio (até 26, endereçáveis de trilhas ou entre si
    /// de forma acíclica para o Master Bus).
    #[serde(default)]
    pub audio_buses: Vec<AudioBus>,
    /// Barramentos de entrada (*Input Bus*): a entrada de áudio passa por eles
    /// antes de ser gravada nas trilhas que os usam como entrada.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub input_buses: Vec<InputBus>,
    #[serde(default)]
    pub notes: String,
    /// Notas estruturadas do projeto vinculadas a timecode (painel *Notas do Projeto* v21/2026).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub project_notes: Vec<ProjectNote>,
    #[serde(default)]
    pub loop_region: Option<(Ticks, Ticks)>,
    /// Pastas manuais (*bins*) da janela Mídia do Projeto.
    #[serde(default)]
    pub media_bins: Vec<MediaBin>,
    /// Pastas inteligentes (*smart bins*) personalizadas do projeto.
    #[serde(default)]
    pub smart_bins: Vec<SmartBin>,
    /// Sequências de *storyboard* para montagem rápida na timeline.
    #[serde(default)]
    pub storyboards: Vec<Storyboard>,
    /// Sequências inativas guardadas no projeto (item 13 do backlog / estilo Premiere Pro).
    /// O campo vazio não é gravado, preservando compatibilidade com projetos legados.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sequences: Vec<Sequence>,
    /// ID da sequência ativa no momento.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_sequence_id: Option<Id>,
    /// Nome da sequência ativa no momento.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_sequence_name: Option<String>,
    /// Ordem estável das abas de sequência na timeline.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sequence_order: Vec<Id>,
    /// Versão do formato de arquivo do projeto (versão 2 inclui suporte a múltiplas sequências).
    #[serde(
        default = "default_format_version",
        skip_serializing_if = "is_default_format_version"
    )]
    pub format_version: u32,
    /// Transcrição de fala por IA (AI Speech to Text / VEGAS Pro manual p. 674).
    #[serde(default)]
    pub transcript: Option<crate::speech::Transcript>,
    /// Mapeamento de pastas de trabalho do projeto (item 14 do roadmap).
    #[serde(default, skip_serializing_if = "WorkFolders::is_empty")]
    pub work_folders: WorkFolders,
    /// Efeitos aplicados diretamente a itens da Mídia do Projeto (`Media.Effects`,
    /// manual do VEGAS Pro: *Media FX*, ex.: Timecode por mídia).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub media_fx: std::collections::BTreeMap<Id, Vec<FxInstance>>,
}

fn default_format_version() -> u32 {
    1
}

fn is_default_format_version(v: &u32) -> bool {
    *v <= 1
}

/// Limite máximo de notas estruturadas por projeto (§0.4).
pub const MAX_PROJECT_NOTES: usize = 512;

/// Nota estruturada do projeto com etiqueta colorida, timecode e estado de resolução.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectNote {
    pub id: Id,
    pub label: String,
    pub text: String,
    pub timecode: Option<Ticks>,
    pub color: [u8; 3],
    pub resolved: bool,
    pub created_at: String,
}

impl Default for ProjectNote {
    fn default() -> Self {
        Self {
            id: 0,
            label: String::new(),
            text: String::new(),
            timecode: Some(Ticks::ZERO),
            color: [74, 144, 210],
            resolved: false,
            created_at: String::new(),
        }
    }
}

impl ProjectNote {
    pub fn new(
        label: impl Into<String>,
        text: impl Into<String>,
        timecode: Option<Ticks>,
        color: [u8; 3],
    ) -> Self {
        Self {
            id: new_id(),
            label: label.into(),
            text: text.into(),
            timecode,
            color,
            resolved: false,
            created_at: chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(),
        }
    }

    pub fn sanitize(&mut self) {
        self.label = self
            .label
            .chars()
            .filter(|&c| c != '\0' && c != '\n' && c != '\r')
            .take(128)
            .collect();
        self.text = self
            .text
            .chars()
            .filter(|&c| c != '\0')
            .take(4096)
            .collect();
        self.created_at = self
            .created_at
            .chars()
            .filter(|&c| c != '\0' && c != '\n' && c != '\r')
            .take(64)
            .collect();
        self.timecode = self.timecode.map(|t| t.clamp_safe(Ticks::ZERO, Ticks::MAX));
    }
}

/// Sequência em aba na timeline (item 13 do backlog / estilo Premiere Pro).
///
/// Cada sequência mantém sua própria coleção de trilhas, eventos, marcadores,
/// regiões e região de loop, permitindo múltiplos cortes e montagens no mesmo projeto.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Sequence {
    pub id: Id,
    pub name: String,
    #[serde(default)]
    pub tracks: Vec<Track>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<Marker>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub regions: Vec<Region>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loop_region: Option<(Ticks, Ticks)>,
    #[serde(default)]
    pub cursor: Ticks,
    #[serde(default)]
    pub scroll_x: Ticks,
    #[serde(default)]
    pub px_per_sec: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript: Option<crate::speech::Transcript>,
}

impl Sequence {
    pub fn new(id: Id, name: &str) -> Self {
        Self {
            id,
            name: name.to_string(),
            tracks: Vec::new(),
            markers: Vec::new(),
            regions: Vec::new(),
            loop_region: None,
            cursor: Ticks::ZERO,
            scroll_x: Ticks::ZERO,
            px_per_sec: 100.0,
            transcript: None,
        }
    }
}

/// Mapeamento de pastas de trabalho do projeto (item 14 do roadmap).
/// Define os diretórios onde o projeto guarda mídias capturadas ou importadas,
/// gravações de áudio, arquivos pré-renderizados, proxies e exportações.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct WorkFolders {
    /// Pasta para mídias capturadas ou importadas.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub captured_media: String,
    /// Pasta para gravações de áudio direto da timeline.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub audio_recordings: String,
    /// Pasta para trechos pré-renderizados da timeline.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prerendered_files: String,
    /// Pasta para geração de proxies de vídeo.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub proxies: String,
    /// Pasta para exportações e renders finais.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub render_exports: String,
}

impl WorkFolders {
    pub fn is_empty(&self) -> bool {
        self.captured_media.is_empty()
            && self.audio_recordings.is_empty()
            && self.prerendered_files.is_empty()
            && self.proxies.is_empty()
            && self.render_exports.is_empty()
    }

    pub fn sanitize(&mut self) {
        self.captured_media = Self::sanitize_path(&self.captured_media);
        self.audio_recordings = Self::sanitize_path(&self.audio_recordings);
        self.prerendered_files = Self::sanitize_path(&self.prerendered_files);
        self.proxies = Self::sanitize_path(&self.proxies);
        self.render_exports = Self::sanitize_path(&self.render_exports);
    }

    fn sanitize_path(s: &str) -> String {
        s.chars()
            .filter(|&c| c != '\0')
            .take(1024)
            .collect::<String>()
            .trim()
            .to_string()
    }

    pub fn effective_captured_media(
        &self,
        proj_path: Option<&std::path::Path>,
    ) -> std::path::PathBuf {
        if !self.captured_media.trim().is_empty() {
            std::path::PathBuf::from(self.captured_media.trim())
        } else if let Some(parent) = proj_path.and_then(|p| p.parent()) {
            parent.join("capturas")
        } else {
            neoveg_common::util::base_dir().join("capturas")
        }
    }

    pub fn effective_audio_recordings(
        &self,
        proj_path: Option<&std::path::Path>,
        prefs_dir: Option<&str>,
    ) -> std::path::PathBuf {
        if !self.audio_recordings.trim().is_empty() {
            std::path::PathBuf::from(self.audio_recordings.trim())
        } else if let Some(pref) = prefs_dir.filter(|p| !p.trim().is_empty()) {
            std::path::PathBuf::from(pref.trim())
        } else if let Some(parent) = proj_path.and_then(|p| p.parent()) {
            parent.join("audio_rec")
        } else {
            std::env::temp_dir().join("neoveg_recordings")
        }
    }

    pub fn effective_prerendered_files(
        &self,
        proj_path: Option<&std::path::Path>,
    ) -> std::path::PathBuf {
        if !self.prerendered_files.trim().is_empty() {
            std::path::PathBuf::from(self.prerendered_files.trim())
        } else if let Some(parent) = proj_path.and_then(|p| p.parent()) {
            parent.join("prerender")
        } else {
            neoveg_common::util::base_dir().join("prerender")
        }
    }

    pub fn effective_proxies(&self, proj_path: Option<&std::path::Path>) -> std::path::PathBuf {
        if !self.proxies.trim().is_empty() {
            std::path::PathBuf::from(self.proxies.trim())
        } else if let Some(parent) = proj_path.and_then(|p| p.parent()) {
            parent.join("proxies")
        } else {
            neoveg_common::util::base_dir().join("proxies")
        }
    }

    pub fn effective_render_exports(
        &self,
        proj_path: Option<&std::path::Path>,
    ) -> std::path::PathBuf {
        if !self.render_exports.trim().is_empty() {
            std::path::PathBuf::from(self.render_exports.trim())
        } else if let Some(parent) = proj_path.and_then(|p| p.parent()) {
            parent.join("renders")
        } else {
            neoveg_common::util::base_dir().join("renders")
        }
    }

    pub fn default_captured_media(proj_path: Option<&std::path::Path>) -> std::path::PathBuf {
        Self::default().effective_captured_media(proj_path)
    }

    pub fn default_audio_recordings(
        proj_path: Option<&std::path::Path>,
        prefs_dir: Option<&str>,
    ) -> std::path::PathBuf {
        Self::default().effective_audio_recordings(proj_path, prefs_dir)
    }

    pub fn default_prerendered_files(proj_path: Option<&std::path::Path>) -> std::path::PathBuf {
        Self::default().effective_prerendered_files(proj_path)
    }

    pub fn default_proxies(proj_path: Option<&std::path::Path>) -> std::path::PathBuf {
        Self::default().effective_proxies(proj_path)
    }

    pub fn default_render_exports(proj_path: Option<&std::path::Path>) -> std::path::PathBuf {
        Self::default().effective_render_exports(proj_path)
    }
}

impl Project {
    pub fn new_default() -> Self {
        let mut p = Project {
            format_version: 1,
            ..Default::default()
        };
        p.tracks.push(Track::new(TrackKind::Video, "Vídeo 1"));
        p.tracks.push(Track::new(TrackKind::Audio, "Áudio 1"));
        p.ensure_sequences();
        p
    }

    /// Garante que o projeto tenha pelo menos uma sequência ativa configurada.
    pub fn ensure_sequences(&mut self) {
        if self.format_version == 0 {
            self.format_version = 1;
        }
        if self.active_sequence_id.is_none() {
            let seq_id = new_id();
            self.active_sequence_id = Some(seq_id);
            if self.active_sequence_name.is_none() {
                self.active_sequence_name = Some(DEFAULT_SEQUENCE_NAME.to_string());
            }
        }
        let act_id = self.active_sequence_id.unwrap_or(0);
        if !self.sequence_order.contains(&act_id) {
            self.sequence_order.insert(0, act_id);
        }
        for s in &self.sequences {
            if !self.sequence_order.contains(&s.id) {
                self.sequence_order.push(s.id);
            }
        }
        if !self.sequences.is_empty() {
            self.format_version = 2;
        }
    }

    /// Informações para renderização das abas de sequência (ID, nome, se é ativa).
    pub fn sequence_tab_info(&self) -> Vec<(Id, String, bool)> {
        let active_id = self.active_sequence_id.unwrap_or(0);
        let active_name = self
            .active_sequence_name
            .as_deref()
            .unwrap_or(DEFAULT_SEQUENCE_NAME);
        let mut tabs = Vec::new();

        if self.sequence_order.is_empty() {
            tabs.push((active_id, active_name.to_string(), true));
            for s in &self.sequences {
                tabs.push((s.id, s.name.clone(), false));
            }
            return tabs;
        }

        for &id in &self.sequence_order {
            if id == active_id {
                tabs.push((id, active_name.to_string(), true));
            } else if let Some(s) = self.sequences.iter().find(|s| s.id == id) {
                tabs.push((id, s.name.clone(), false));
            }
        }

        if tabs.is_empty() {
            tabs.push((active_id, active_name.to_string(), true));
        }
        tabs
    }

    /// Retorna o nome da sequência pelo ID.
    pub fn sequence_name(&self, id: Id) -> Option<String> {
        if self.active_sequence_id == Some(id) {
            Some(
                self.active_sequence_name
                    .clone()
                    .unwrap_or_else(|| DEFAULT_SEQUENCE_NAME.to_string()),
            )
        } else {
            self.sequences
                .iter()
                .find(|s| s.id == id)
                .map(|s| s.name.clone())
        }
    }

    /// Sincroniza o estado atual das trilhas/marcadores com a sequência ativa.
    pub fn sync_to_active_sequence(&mut self) {
        self.ensure_sequences();
    }

    /// Alterna para uma sequência diferente pelo ID, guardando a ativa nas inativas com parâmetros de visualização.
    pub fn switch_sequence_with_view(
        &mut self,
        target_id: Id,
        current_cursor: Ticks,
        current_scroll_x: Ticks,
        current_px_per_sec: f32,
    ) -> Option<(Ticks, Ticks, f32)> {
        self.ensure_sequences();
        if self.active_sequence_id == Some(target_id) {
            return Some((current_cursor, current_scroll_x, current_px_per_sec));
        }
        let pos = self.sequences.iter().position(|s| s.id == target_id)?;

        let saved_seq =
            self.take_active_sequence(current_cursor, current_scroll_x, current_px_per_sec);
        let target = self.sequences.remove(pos);
        self.sequences.push(saved_seq);
        let target_id = target.id;
        let view = self.install_active_sequence(target);
        if !self.sequence_order.contains(&target_id) {
            self.sequence_order.push(target_id);
        }
        Some(view)
    }

    /// Tira o conteúdo da sequência ativa (trilhas, marcadores, regiões, loop e
    /// transcrição) como uma [`Sequence`], deixando-o vazio no projeto. O id e
    /// o nome da ativa continuam no projeto.
    pub fn take_active_sequence(
        &mut self,
        cursor: Ticks,
        scroll_x: Ticks,
        px_per_sec: f32,
    ) -> Sequence {
        let id = match self.active_sequence_id {
            Some(id) => id,
            None => {
                let id = new_id();
                self.active_sequence_id = Some(id);
                id
            }
        };
        let name = self
            .active_sequence_name
            .clone()
            .unwrap_or_else(|| DEFAULT_SEQUENCE_NAME.to_string());
        Sequence {
            id,
            name,
            tracks: std::mem::take(&mut self.tracks),
            markers: std::mem::take(&mut self.markers),
            regions: std::mem::take(&mut self.regions),
            loop_region: self.loop_region.take(),
            cursor,
            scroll_x,
            px_per_sec,
            transcript: self.transcript.take(),
        }
    }

    /// Põe `seq` como a sequência ativa (o contrário de
    /// [`Self::take_active_sequence`]) e devolve a vista guardada nela
    /// (cursor, rolagem e zoom).
    pub fn install_active_sequence(&mut self, seq: Sequence) -> (Ticks, Ticks, f32) {
        let view = (seq.cursor, seq.scroll_x, seq.px_per_sec);
        self.tracks = seq.tracks;
        self.markers = seq.markers;
        self.regions = seq.regions;
        self.loop_region = seq.loop_region;
        self.transcript = seq.transcript;
        self.active_sequence_id = Some(seq.id);
        self.active_sequence_name = Some(seq.name);
        view
    }

    /// Alterna para uma sequência diferente pelo ID, guardando a ativa nas inativas.
    pub fn switch_sequence(&mut self, target_id: Id) -> bool {
        self.switch_sequence_with_view(target_id, Ticks::ZERO, Ticks::ZERO, 100.0)
            .is_some()
    }

    /// Cria uma nova sequência no projeto e a torna ativa.
    pub fn create_sequence(&mut self, name: Option<&str>) -> Id {
        self.create_sequence_with_view(name, Ticks::ZERO, Ticks::ZERO, 100.0)
    }

    /// Cria uma nova sequência preservando a posição da agulha e a visão da
    /// sequência que estava ativa.
    pub fn create_sequence_with_view(
        &mut self,
        name: Option<&str>,
        current_cursor: Ticks,
        current_scroll_x: Ticks,
        current_px_per_sec: f32,
    ) -> Id {
        self.ensure_sequences();
        // Salva a sequência ativa atual com a visão dela
        let saved_seq =
            self.take_active_sequence(current_cursor, current_scroll_x, current_px_per_sec);
        self.sequences.push(saved_seq);

        let new_id = new_id();
        let total = self.sequences.len() + 1;
        let new_name = name
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("Sequência {total:02}"));

        self.tracks = vec![
            Track::new(TrackKind::Video, "Vídeo 1"),
            Track::new(TrackKind::Audio, "Áudio 1"),
        ];
        self.markers.clear();
        self.regions.clear();
        self.loop_region = None;
        self.transcript = None;
        self.active_sequence_id = Some(new_id);
        self.active_sequence_name = Some(new_name);
        self.sequence_order.push(new_id);
        self.format_version = 2;
        new_id
    }

    /// Duplica uma sequência existente com remapeamento completo de todos os IDs.
    pub fn duplicate_sequence(&mut self, source_id: Id) -> Option<Id> {
        self.ensure_sequences();
        let (
            source_name,
            source_tracks,
            source_markers,
            source_regions,
            source_loop,
            source_cursor,
            source_scroll_x,
            source_px_per_sec,
            source_transcript,
        ) = {
            if self.active_sequence_id == Some(source_id) {
                (
                    self.active_sequence_name
                        .clone()
                        .unwrap_or_else(|| DEFAULT_SEQUENCE_NAME.to_string()),
                    self.tracks.clone(),
                    self.markers.clone(),
                    self.regions.clone(),
                    self.loop_region,
                    Ticks::ZERO,
                    Ticks::ZERO,
                    100.0f32,
                    self.transcript.clone(),
                )
            } else {
                let s = self.sequences.iter().find(|s| s.id == source_id)?;
                (
                    s.name.clone(),
                    s.tracks.clone(),
                    s.markers.clone(),
                    s.regions.clone(),
                    s.loop_region,
                    s.cursor,
                    s.scroll_x,
                    s.px_per_sec,
                    s.transcript.clone(),
                )
            }
        };

        let new_seq_id = new_id();
        let new_name = format!("{source_name} (Cópia)");

        // Mapeamento de IDs para renumeração atômica (§3.1)
        let mut track_map: std::collections::HashMap<Id, Id> = std::collections::HashMap::new();
        for t in &source_tracks {
            track_map.insert(t.id, new_id());
        }

        let mut event_map: std::collections::HashMap<Id, Id> = std::collections::HashMap::new();
        for t in &source_tracks {
            for e in &t.events {
                event_map.insert(e.id, new_id());
            }
        }

        let mut group_map: std::collections::HashMap<Id, Id> = std::collections::HashMap::new();
        for t in &source_tracks {
            for e in &t.events {
                if let Some(gid) = e.group {
                    group_map.entry(gid).or_insert_with(new_id);
                }
            }
        }

        let mut new_tracks = Vec::with_capacity(source_tracks.len());
        for mut t in source_tracks {
            let new_t_id = *track_map.get(&t.id).unwrap_or(&new_id());
            let new_parent_id = t
                .parent_track_id
                .and_then(|pid| track_map.get(&pid).copied());

            let mut new_fx = Vec::with_capacity(t.fx.len());
            for f in t.fx {
                let mut nf = f;
                nf.id = new_id();
                new_fx.push(nf);
            }

            let events = std::mem::take(&mut t.events);
            let mut new_events = Vec::with_capacity(events.len());
            for mut e in events {
                e.id = *event_map.get(&e.id).unwrap_or(&new_id());
                if let Some(gid) = e.group {
                    e.group = group_map.get(&gid).copied();
                }
                if let Some(sm) = e.sync_link_master {
                    e.sync_link_master = event_map.get(&sm).copied();
                }
                for f in &mut e.fx {
                    f.id = new_id();
                }
                new_events.push(e);
            }

            t.id = new_t_id;
            t.parent_track_id = new_parent_id;
            t.fx = new_fx;
            t.events = new_events;
            new_tracks.push(t);
        }

        let new_markers = source_markers
            .into_iter()
            .map(|mut m| {
                m.id = new_id();
                m
            })
            .collect();

        let new_regions = source_regions
            .into_iter()
            .map(|mut r| {
                r.id = new_id();
                r
            })
            .collect();

        let dup = Sequence {
            id: new_seq_id,
            name: new_name,
            tracks: new_tracks,
            markers: new_markers,
            regions: new_regions,
            loop_region: source_loop,
            cursor: source_cursor,
            scroll_x: source_scroll_x,
            px_per_sec: source_px_per_sec,
            transcript: source_transcript,
        };

        self.sequences.push(dup);
        self.sequence_order.push(new_seq_id);
        self.format_version = 2;
        Some(new_seq_id)
    }

    /// Remove uma sequência se houver mais de uma. Nunca apaga mídia do projeto
    /// e impede exclusão se a sequência estiver aninhada em eventos do projeto.
    pub fn delete_sequence(&mut self, seq_id: Id) -> bool {
        self.ensure_sequences();
        let total = 1 + self.sequences.len();
        if total <= 1 {
            return false;
        }
        if self.is_sequence_nested_in_events(seq_id) {
            return false;
        }
        let was_active = self.active_sequence_id == Some(seq_id);
        self.sequence_order.retain(|&id| id != seq_id);
        if was_active {
            let next_id = self.sequence_order.first().copied().unwrap_or(0);
            let idx = self
                .sequences
                .iter()
                .position(|s| s.id == next_id)
                .unwrap_or(0);
            let next = self.sequences.remove(idx);
            self.tracks = next.tracks;
            self.markers = next.markers;
            self.regions = next.regions;
            self.loop_region = next.loop_region;
            self.transcript = next.transcript;
            self.active_sequence_id = Some(next.id);
            self.active_sequence_name = Some(next.name);
        } else {
            self.sequences.retain(|s| s.id != seq_id);
        }
        if self.sequences.is_empty() {
            self.format_version = 1;
        }
        true
    }

    /// Renomeia uma sequência pelo ID.
    pub fn rename_sequence(&mut self, seq_id: Id, new_name: &str) -> bool {
        let cleaned: String = new_name
            .trim()
            .replace('\0', "")
            .chars()
            .take(128)
            .collect();
        let final_name = if cleaned.is_empty() {
            "Sequência".to_string()
        } else {
            cleaned
        };

        if self.active_sequence_id == Some(seq_id) {
            self.active_sequence_name = Some(final_name);
            return true;
        }
        if let Some(seq) = self.sequences.iter_mut().find(|s| s.id == seq_id) {
            seq.name = final_name;
            return true;
        }
        false
    }

    /// Devolve as trilhas da sequência especificada (seja a ativa ou uma inativa).
    pub fn sequence_tracks(&self, seq_id: Id) -> Option<&Vec<Track>> {
        if self.active_sequence_id == Some(seq_id) {
            Some(&self.tracks)
        } else {
            self.sequences
                .iter()
                .find(|s| s.id == seq_id)
                .map(|s| &s.tracks)
        }
    }

    /// Calcula a duração de uma sequência pelo tempo final do seu último evento.
    pub fn sequence_duration(&self, seq_id: Id) -> Ticks {
        self.sequence_tracks(seq_id)
            .map(|tracks| {
                tracks
                    .iter()
                    .flat_map(|t| t.events.iter())
                    .map(|e| e.end())
                    .fold(Ticks::ZERO, Ticks::max)
            })
            .unwrap_or(Ticks::ZERO)
    }

    /// Devolve todos os IDs de sequências referenciadas pelas mídias dos eventos em uma fatia de trilhas.
    pub fn sequence_ids_in_tracks(&self, tracks: &[Track]) -> std::collections::HashSet<Id> {
        let mut ids = std::collections::HashSet::new();
        for t in tracks {
            for e in &t.events {
                for mid in crate::takes::media_ids(e) {
                    if let Some(m) = self.media(mid) {
                        if let MediaSource::Sequence { id } = m.source {
                            ids.insert(id);
                        }
                    }
                }
            }
        }
        ids
    }

    /// Devolve todos os IDs de sequências referenciadas diretamente pelos eventos de uma dada sequência.
    pub fn referenced_sequences(&self, seq_id: Id) -> std::collections::HashSet<Id> {
        if let Some(tracks) = self.sequence_tracks(seq_id) {
            self.sequence_ids_in_tracks(tracks)
        } else {
            std::collections::HashSet::new()
        }
    }

    /// Verifica se aninhar `child_seq_id` dentro de `parent_seq_id` criaria um ciclo
    /// ou excederia o limite máximo de profundidade de aninhamento (AGENTS.md §0.4 / §0.5).
    pub fn validate_no_sequence_cycle(
        &self,
        parent_seq_id: Id,
        child_seq_id: Id,
    ) -> Result<(), String> {
        if parent_seq_id == child_seq_id {
            return Err("Uma sequência não pode ser aninhada dentro de si mesma".into());
        }
        let mut visited = std::collections::HashSet::new();
        let mut stack = vec![(child_seq_id, 1usize)];
        while let Some((curr, depth)) = stack.pop() {
            if depth > MAX_NESTED_SEQUENCE_DEPTH {
                return Err(format!(
                    "Profundidade máxima de aninhamento ({MAX_NESTED_SEQUENCE_DEPTH}) excedida"
                ));
            }
            if curr == parent_seq_id {
                return Err("Referência cíclica detectada entre sequências aninhadas".into());
            }
            if visited.insert(curr) {
                for next_child in self.referenced_sequences(curr) {
                    stack.push((next_child, depth + 1));
                }
            }
        }
        Ok(())
    }

    /// Verifica se uma sequência está atualmente aninhada em eventos do projeto
    /// (seja na timeline da sequência ativa ou em qualquer outra sequência guardada).
    pub fn is_sequence_nested_in_events(&self, seq_id: Id) -> bool {
        if self.sequence_ids_in_tracks(&self.tracks).contains(&seq_id) {
            return true;
        }
        for s in &self.sequences {
            if self.sequence_ids_in_tracks(&s.tracks).contains(&seq_id) {
                return true;
            }
        }
        false
    }

    pub fn duration(&self) -> Ticks {
        self.tracks
            .iter()
            .flat_map(|t| t.events.iter())
            .map(|e| e.end())
            .fold(Ticks::ZERO, Ticks::max)
    }

    pub fn media(&self, id: Id) -> Option<&MediaItem> {
        self.media.iter().find(|m| m.id == id)
    }

    pub fn media_fx(&self, id: Id) -> &[FxInstance] {
        self.media_fx.get(&id).map_or(&[], Vec::as_slice)
    }

    pub fn set_media_fx(&mut self, id: Id, fx: Vec<FxInstance>) {
        if fx.is_empty() {
            self.media_fx.remove(&id);
        } else {
            self.media_fx.insert(id, fx);
        }
    }

    pub fn find_event(&self, id: Id) -> Option<(usize, usize)> {
        for (ti, t) in self.tracks.iter().enumerate() {
            if let Some(ei) = t.events.iter().position(|e| e.id == id) {
                return Some((ti, ei));
            }
        }
        None
    }

    pub fn event(&self, id: Id) -> Option<&Event> {
        self.find_event(id).map(|(t, e)| &self.tracks[t].events[e])
    }

    pub fn event_mut(&mut self, id: Id) -> Option<&mut Event> {
        let (t, e) = self.find_event(id)?;
        Some(&mut self.tracks[t].events[e])
    }

    pub fn any_solo(&self, kind: TrackKind) -> bool {
        self.tracks
            .iter()
            .any(|t| !t.is_folder && t.kind == kind && self.is_track_effectively_soloed(t.id))
    }

    pub fn any_bus_solo(&self) -> bool {
        self.audio_buses.iter().any(|b| b.solo)
    }

    pub fn audio_bus(&self, id: Id) -> Option<&AudioBus> {
        self.audio_buses.iter().find(|b| b.id == id)
    }

    pub fn audio_bus_mut(&mut self, id: Id) -> Option<&mut AudioBus> {
        self.audio_buses.iter_mut().find(|b| b.id == id)
    }

    pub fn next_audio_bus_name(&self) -> String {
        for idx in 0..MAX_AUDIO_BUSES {
            let letter = (b'A' + idx as u8) as char;
            let candidate = format!("Bus {letter}");
            if !self.audio_buses.iter().any(|b| b.name == candidate) {
                return candidate;
            }
        }
        format!("Bus {}", self.audio_buses.len() + 1)
    }

    /// Próximo nome livre de canal de FX atribuível: "FX 1", "FX 2"...
    pub fn next_assignable_fx_name(&self) -> String {
        for n in 1..=MAX_AUDIO_BUSES {
            let candidate = format!("FX {n}");
            if !self.audio_buses.iter().any(|b| b.name == candidate) {
                return candidate;
            }
        }
        format!("FX {}", self.audio_buses.len() + 1)
    }

    /// Cria um canal de FX atribuível (*Assignable FX*): um barramento que
    /// recebe os envios das trilhas, passa pela cadeia de efeitos dele e sai
    /// no Master. Conta no mesmo limite dos barramentos.
    pub fn add_assignable_fx(&mut self) -> Option<Id> {
        if self.audio_buses.len() >= MAX_AUDIO_BUSES {
            return None;
        }
        let mut bus = AudioBus::new(&self.next_assignable_fx_name());
        bus.assignable_fx = true;
        let id = bus.id;
        self.audio_buses.push(bus);
        Some(id)
    }

    /// Próximo nome livre de barramento de entrada: "Entrada A", "Entrada B"...
    pub fn next_input_bus_name(&self) -> String {
        for idx in 0..MAX_INPUT_BUSES {
            let letter = (b'A' + idx as u8) as char;
            let candidate = format!("Entrada {letter}");
            if !self.input_buses.iter().any(|b| b.name == candidate) {
                return candidate;
            }
        }
        format!("Entrada {}", self.input_buses.len() + 1)
    }

    /// Cria um barramento de entrada (até `MAX_INPUT_BUSES`).
    pub fn add_input_bus(&mut self) -> Option<Id> {
        if self.input_buses.len() >= MAX_INPUT_BUSES {
            return None;
        }
        let bus = InputBus::new(&self.next_input_bus_name());
        let id = bus.id;
        self.input_buses.push(bus);
        Some(id)
    }

    pub fn input_bus(&self, id: Id) -> Option<&InputBus> {
        self.input_buses.iter().find(|b| b.id == id)
    }

    pub fn input_bus_mut(&mut self, id: Id) -> Option<&mut InputBus> {
        self.input_buses.iter_mut().find(|b| b.id == id)
    }

    /// Remove o barramento de entrada; as trilhas que gravavam dele voltam a
    /// gravar da entrada do sistema.
    pub fn remove_input_bus(&mut self, id: Id) -> bool {
        let Some(pos) = self.input_buses.iter().position(|b| b.id == id) else {
            return false;
        };
        self.input_buses.remove(pos);
        for t in self
            .tracks
            .iter_mut()
            .chain(self.sequences.iter_mut().flat_map(|s| s.tracks.iter_mut()))
        {
            if t.input_bus == Some(id) {
                t.input_bus = None;
            }
        }
        true
    }

    pub fn add_audio_bus(&mut self, name: Option<&str>) -> Option<Id> {
        if self.audio_buses.len() >= MAX_AUDIO_BUSES {
            return None;
        }
        let label = name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| self.next_audio_bus_name());
        let bus = AudioBus::new(&label);
        let id = bus.id;
        self.audio_buses.push(bus);
        Some(id)
    }

    /// Garante que atribuir `target` como saída do barramento `bus_id` não cria ciclo
    /// nem ultrapassa o limite máximo de profundidade (`AGENTS.md §0.5`).
    pub fn validate_bus_route(&self, bus_id: Id, target: Option<Id>) -> bool {
        let Some(mut cur) = target else {
            return true;
        };
        if cur == bus_id {
            return false;
        }
        let mut steps = 0usize;
        while steps < MAX_AUDIO_BUSES {
            let Some(next_bus) = self.audio_bus(cur) else {
                return false;
            };
            let Some(next) = next_bus.output_bus else {
                return true;
            };
            if next == bus_id {
                return false;
            }
            cur = next;
            steps += 1;
        }
        false
    }

    /// Ordem topológica dos índices de `audio_buses` (emissores antes dos destinos),
    /// protegida contra ciclos para uso seguro na mixagem em passada única.
    pub fn topological_bus_order(&self) -> Vec<usize> {
        let n = self.audio_buses.len().min(MAX_AUDIO_BUSES);
        let mut emitted = vec![false; n];
        let mut order = Vec::with_capacity(n);
        for _pass in 0..n {
            let mut progressed = false;
            for idx in 0..n {
                if emitted[idx] {
                    continue;
                }
                let bid = self.audio_buses[idx].id;
                let blocked = self.audio_buses[..n]
                    .iter()
                    .enumerate()
                    .any(|(src_idx, src)| {
                        src_idx != idx && !emitted[src_idx] && src.output_bus == Some(bid)
                    });
                if !blocked {
                    emitted[idx] = true;
                    order.push(idx);
                    progressed = true;
                }
            }
            if !progressed {
                break;
            }
        }
        for (idx, done) in emitted.into_iter().enumerate() {
            if !done {
                order.push(idx);
            }
        }
        order
    }

    /// Índice da trilha por ID.
    pub fn track_index(&self, track_id: Id) -> Option<usize> {
        self.tracks.iter().position(|t| t.id == track_id)
    }

    /// Profundidade hierárquica da trilha (0 = raiz), protegida contra ciclos (§0.5).
    pub fn track_depth(&self, track_id: Id) -> usize {
        let mut depth = 0usize;
        let mut cur = track_id;
        let mut visited = std::collections::HashSet::new();
        visited.insert(cur);
        while depth < MAX_TRACK_DEPTH {
            let Some(tr) = self.tracks.iter().find(|t| t.id == cur) else {
                break;
            };
            let Some(pid) = tr.parent_track_id else {
                break;
            };
            if !visited.insert(pid) || !self.tracks.iter().any(|t| t.id == pid) {
                break;
            }
            depth += 1;
            cur = pid;
        }
        depth
    }

    /// Valida atribuição acíclica de `parent_id` para `child_id` dentro de `MAX_TRACK_DEPTH` (§0.5).
    pub fn validate_track_parent(&self, child_id: Id, parent_id: Option<Id>) -> Result<(), String> {
        Self::validate_tracks_parent_in_slice(&self.tracks, child_id, parent_id)
    }

    /// Valida vínculo pai/filho acíclico dentro de uma coleção de trilhas (§0.5).
    pub fn validate_tracks_parent_in_slice(
        tracks: &[Track],
        child_id: Id,
        parent_id: Option<Id>,
    ) -> Result<(), String> {
        let Some(pid) = parent_id else {
            return Ok(());
        };
        if pid == child_id {
            return Err("uma trilha não pode ser pai de si mesma".into());
        }
        let Some(child) = tracks.iter().find(|t| t.id == child_id) else {
            return Err("trilha filha inexistente".into());
        };
        let Some(parent) = tracks.iter().find(|t| t.id == pid) else {
            return Err("trilha pai inexistente".into());
        };
        if !parent.is_folder && parent.kind != child.kind {
            return Err("composição pai/filho requer trilhas do mesmo tipo (ou uma pasta)".into());
        }
        let mut cur = pid;
        let mut depth = 1usize;
        let mut visited = std::collections::HashSet::new();
        visited.insert(child_id);
        while depth <= MAX_TRACK_DEPTH {
            if !visited.insert(cur) {
                return Err("vínculo pai/filho criaria ciclo".into());
            }
            let Some(tr) = tracks.iter().find(|t| t.id == cur) else {
                return Err("ancestral inexistente".into());
            };
            let Some(next) = tr.parent_track_id else {
                return Ok(());
            };
            cur = next;
            depth += 1;
        }
        Err(format!(
            "hierarquia de trilhas excede o limite de {MAX_TRACK_DEPTH} níveis"
        ))
    }

    /// Verdadeiro se alguma pasta ancestral da trilha está recolhida.
    pub fn is_track_hidden_by_folder(&self, track_id: Id) -> bool {
        let mut cur = self
            .tracks
            .iter()
            .find(|t| t.id == track_id)
            .and_then(|t| t.parent_track_id);
        let mut steps = 0usize;
        while let Some(pid) = cur {
            if steps >= MAX_TRACK_DEPTH || pid == track_id {
                break;
            }
            let Some(anc) = self.tracks.iter().find(|t| t.id == pid) else {
                break;
            };
            if anc.is_folder && anc.collapsed {
                return true;
            }
            cur = anc.parent_track_id;
            steps += 1;
        }
        false
    }

    /// Verdadeiro se a trilha ou alguma pasta/pai ancestral estiver em mudo.
    pub fn is_track_effectively_muted(&self, track_id: Id) -> bool {
        let mut cur = Some(track_id);
        let mut steps = 0usize;
        let mut visited = std::collections::HashSet::new();
        while let Some(tid) = cur {
            if steps > MAX_TRACK_DEPTH || !visited.insert(tid) {
                break;
            }
            let Some(tr) = self.tracks.iter().find(|t| t.id == tid) else {
                break;
            };
            if tr.mute {
                return true;
            }
            cur = tr.parent_track_id;
            steps += 1;
        }
        false
    }

    /// Verdadeiro se a trilha ou alguma pasta/pai ancestral estiver em solo.
    pub fn is_track_effectively_soloed(&self, track_id: Id) -> bool {
        let mut cur = Some(track_id);
        let mut steps = 0usize;
        let mut visited = std::collections::HashSet::new();
        while let Some(tid) = cur {
            if steps > MAX_TRACK_DEPTH || !visited.insert(tid) {
                break;
            }
            let Some(tr) = self.tracks.iter().find(|t| t.id == tid) else {
                break;
            };
            if tr.solo {
                return true;
            }
            cur = tr.parent_track_id;
            steps += 1;
        }
        false
    }

    /// Verdadeiro se houver pelo menos uma trilha filha apontando para `track_id`.
    pub fn has_track_children(&self, track_id: Id) -> bool {
        self.tracks
            .iter()
            .any(|t| t.parent_track_id == Some(track_id))
    }

    /// Maior id usado em qualquer objeto do projeto (para continuar a numeração
    /// após carregar um arquivo).
    pub fn max_id(&self) -> Id {
        let mut m = 0;
        for x in &self.media {
            m = m.max(x.id);
        }
        for f in self.media_fx.values().flatten() {
            m = m.max(f.id);
        }
        for n in &self.project_notes {
            m = m.max(n.id);
        }
        for t in &self.tracks {
            m = m.max(t.id);
            for f in &t.fx {
                m = m.max(f.id);
            }
            for e in &t.events {
                m = m.max(e.id).max(e.group.unwrap_or(0));
                for f in &e.fx {
                    m = m.max(f.id);
                }
            }
        }
        for s in &self.sequences {
            m = m.max(s.id);
            for t in &s.tracks {
                m = m.max(t.id);
                for f in &t.fx {
                    m = m.max(f.id);
                }
                for e in &t.events {
                    m = m.max(e.id).max(e.group.unwrap_or(0));
                    for f in &e.fx {
                        m = m.max(f.id);
                    }
                }
            }
            for x in &s.markers {
                m = m.max(x.id);
            }
            for x in &s.regions {
                m = m.max(x.id);
            }
        }
        for f in self.master.fx.iter().chain(self.master.video_fx.iter()) {
            m = m.max(f.id);
        }
        for b in &self.audio_buses {
            m = m.max(b.id);
            for f in &b.fx {
                m = m.max(f.id);
            }
        }
        for b in &self.input_buses {
            m = m.max(b.id);
            for f in &b.fx {
                m = m.max(f.id);
            }
        }
        for x in &self.markers {
            m = m.max(x.id);
        }
        for x in &self.regions {
            m = m.max(x.id);
        }
        for b in &self.media_bins {
            m = m.max(b.id);
        }
        for sb in &self.smart_bins {
            m = m.max(sb.id);
        }
        for st in &self.storyboards {
            m = m.max(st.id);
        }
        if let Some(id) = self.active_sequence_id {
            m = m.max(id);
        }
        m
    }

    /// Garante que atribuir `parent` a uma pasta (`bin_id`) é acíclico e respeita [`MAX_BIN_DEPTH`].
    pub fn validate_bin_parent(&self, bin_id: Id, parent: Option<Id>) -> bool {
        let Some(mut cur) = parent else {
            return true;
        };
        if cur == bin_id {
            return false;
        }
        let mut visited = std::collections::HashSet::new();
        visited.insert(bin_id);
        for _ in 0..MAX_BIN_DEPTH {
            if !visited.insert(cur) {
                return false;
            }
            let Some(bin) = self.media_bins.iter().find(|b| b.id == cur) else {
                return false;
            };
            match bin.parent_id {
                Some(next) => cur = next,
                None => return true,
            }
        }
        false
    }

    /// IDs das mídias efetivamente usadas na timeline (take ativo ou alternativo).
    pub fn used_media_ids(&self) -> std::collections::HashSet<Id> {
        let mut ids: std::collections::HashSet<Id> = self
            .tracks
            .iter()
            .flat_map(|t| t.events.iter().flat_map(crate::takes::media_ids))
            .collect();
        for s in &self.sequences {
            for t in &s.tracks {
                for e in &t.events {
                    for mid in crate::takes::media_ids(e) {
                        ids.insert(mid);
                    }
                }
            }
        }
        ids
    }

    /// Quantos eventos da linha do tempo referenciam a mídia `media_id`.
    pub fn media_usage_count(&self, media_id: Id) -> usize {
        let active_count = self
            .tracks
            .iter()
            .flat_map(|t| t.events.iter())
            .filter(|e| crate::takes::uses_media(e, media_id))
            .count();
        let inact_count: usize = self
            .sequences
            .iter()
            .flat_map(|s| s.tracks.iter())
            .flat_map(|t| t.events.iter())
            .filter(|e| crate::takes::uses_media(e, media_id))
            .count();
        active_count.saturating_add(inact_count)
    }

    /// Coleta IDs de mídia pertencentes à pasta `bin_id` (opcionalmente recursivo em subpastas).
    pub fn collect_bin_media(&self, bin_id: Id, recursive: bool) -> std::collections::HashSet<Id> {
        let mut out = std::collections::HashSet::new();
        let mut stack = vec![(bin_id, 0usize)];
        let mut seen_bins = std::collections::HashSet::new();
        while let Some((cur, depth)) = stack.pop() {
            if depth >= MAX_BIN_DEPTH || !seen_bins.insert(cur) {
                continue;
            }
            if let Some(bin) = self.media_bins.iter().find(|b| b.id == cur) {
                out.extend(bin.media_ids.iter().copied());
                if recursive {
                    for child in self.media_bins.iter().filter(|b| b.parent_id == Some(cur)) {
                        stack.push((child.id, depth + 1));
                    }
                }
            }
        }
        out
    }

    /// Ordena os eventos das trilhas por tempo de início.
    pub fn sort_events(&mut self) {
        for t in &mut self.tracks {
            t.events.sort_by_key(|e| e.start);
        }
    }

    /// Valida e corrige um projeto vindo de arquivo (entrada hostil, §0.4):
    /// números não finitos, faixas inválidas, ids duplicados, fades maiores
    /// que o evento, tamanhos que causariam alocações gigantes etc.
    /// Retorna a lista de correções aplicadas.
    pub fn sanitize(&mut self) -> Vec<String> {
        use crate::util::clampf;
        let mut fixes: Vec<String> = vec![];
        // ids novos (renumeração) precisam ficar acima dos já existentes
        bump_ids(self.max_id());
        let fin32 = |v: f32, d: f32| if v.is_finite() { v } else { d };

        let s = &mut self.settings;
        let (w0, h0) = (s.width, s.height);
        s.width = (s.width.clamp(16, MAX_DIM) / 2) * 2;
        s.height = (s.height.clamp(16, MAX_DIM) / 2) * 2;
        if (w0, h0) != (s.width, s.height) {
            fixes.push(format!(
                "resolução {w0}x{h0} ajustada para {}x{}",
                s.width, s.height
            ));
        }
        let fps_f = s.fps.as_f64();
        if !(1.0..=240.0).contains(&fps_f) {
            fixes.push(format!(
                "taxa de quadros inválida ({:.3}) trocada por 29,97",
                fps_f
            ));
            s.fps = FrameRate::FPS_29_97;
        }
        if !(8000..=384_000).contains(&s.sample_rate) {
            fixes.push(format!(
                "taxa de amostragem inválida ({}) trocada por 48000",
                s.sample_rate
            ));
            s.sample_rate = 48000;
        }
        for c in &mut s.background {
            *c = clampf(fin32(*c, 0.0), 0.0, 1.0);
        }
        s.pixel_aspect = clampf(fin32(s.pixel_aspect, 1.0), 0.1, 4.0);
        if ![16, 24, 32].contains(&s.audio_bit_depth) {
            s.audio_bit_depth = default_audio_bit_depth();
        }
        s.beats_per_measure = s.beats_per_measure.clamp(1, 32);
        if ![2, 4, 8, 16].contains(&s.beat_note) {
            s.beat_note = default_beats();
        }
        s.audio_cd.first_track = s.audio_cd.first_track.clamp(1, 99);
        s.audio_cd.upc = s
            .audio_cd
            .upc
            .chars()
            .filter(char::is_ascii_digit)
            .take(13)
            .collect();
        for f in [
            &mut s.summary.title,
            &mut s.summary.artist,
            &mut s.summary.engineer,
            &mut s.summary.copyright,
            &mut s.summary.comments,
        ] {
            if f.len() > SUMMARY_FIELD_MAX {
                let mut cut = SUMMARY_FIELD_MAX;
                while !f.is_char_boundary(cut) {
                    cut -= 1;
                }
                f.truncate(cut);
            }
        }
        if !s.bpm.is_finite() || s.bpm < 20.0 || s.bpm > 300.0 {
            s.bpm = default_bpm();
        }

        // mídia
        let mut seen_media = std::collections::HashSet::new();
        for m in &mut self.media {
            if !seen_media.insert(m.id) {
                let old = m.id;
                m.id = new_id();
                fixes.push(format!("id de mídia duplicado {old} renumerado"));
            }
            m.duration = m
                .duration
                .filter(|d| *d > Ticks::ZERO)
                .map(|d| d.min(Ticks::MAX));
            m.width = m.width.min(MAX_DIM * 4);
            m.height = m.height.min(MAX_DIM * 4);
            match &mut m.source {
                MediaSource::ImageSequence { fps, .. } => {
                    if !(1.0..=240.0).contains(&fps.as_f64()) {
                        *fps = FrameRate::FPS_30;
                    }
                }
                MediaSource::Generated(g) => sanitize_gen(g),
                MediaSource::File { .. }
                | MediaSource::NestedProject { .. }
                | MediaSource::Sequence { .. } => {}
            }
        }

        // trilhas e eventos da sequência ativa
        let mut seen_tracks = std::collections::HashSet::new();
        let mut seen_events = std::collections::HashSet::new();
        // ids de mídia do projeto: takes alternativos sem mídia são descartados
        let media_ids: std::collections::HashSet<Id> = self.media.iter().map(|m| m.id).collect();
        self.media_fx.retain(|id, list| {
            if !media_ids.contains(id) {
                return false;
            }
            for f in list.iter_mut() {
                sanitize_fx(f);
            }
            !list.is_empty()
        });
        sanitize_tracks_slice(
            &mut self.tracks,
            &mut seen_tracks,
            &mut seen_events,
            &media_ids,
            &mut fixes,
        );
        for f in self
            .master
            .fx
            .iter_mut()
            .chain(self.master.video_fx.iter_mut())
        {
            sanitize_fx(f);
        }
        sanitize_envelopes(
            &mut self.master.video_envelopes,
            &[EnvKind::Opacity, EnvKind::FadeToColor, EnvKind::MotionBlur],
        );
        self.master.volume_db = clampf(fin32(self.master.volume_db, 0.0), -120.0, 24.0);
        if self.audio_buses.len() > MAX_AUDIO_BUSES {
            self.audio_buses.truncate(MAX_AUDIO_BUSES);
            fixes.push(format!(
                "barramentos de áudio limitados ao máximo de {MAX_AUDIO_BUSES}"
            ));
        }
        let mut seen_buses = std::collections::HashSet::new();
        for b in &mut self.audio_buses {
            if !seen_buses.insert(b.id) {
                let old = b.id;
                b.id = new_id();
                fixes.push(format!("id de barramento duplicado {old} renumerado"));
                seen_buses.insert(b.id);
            }
            b.volume_db = clampf(fin32(b.volume_db, 0.0), -120.0, 24.0);
            b.pan = clampf(fin32(b.pan, 0.0), -1.0, 1.0);
            b.default_env_smoothness = clampf(fin32(b.default_env_smoothness, 0.0), 0.0, 1.0);
            b.surround = b.surround.sanitized();
            for f in &mut b.fx {
                sanitize_fx(f);
            }
            sanitize_envelopes(&mut b.envelopes, &[EnvKind::Volume, EnvKind::Pan]);
        }
        let bus_ids: std::collections::HashSet<Id> =
            self.audio_buses.iter().map(|b| b.id).collect();
        for bi in 0..self.audio_buses.len() {
            let bid = self.audio_buses[bi].id;
            let tgt = self.audio_buses[bi].output_bus;
            if let Some(tid) = tgt {
                if !bus_ids.contains(&tid) || !self.validate_bus_route(bid, Some(tid)) {
                    self.audio_buses[bi].output_bus = None;
                    fixes.push(format!(
                        "roteamento inválido/cíclico do barramento \"{}\" restaurado para Master",
                        self.audio_buses[bi].name
                    ));
                }
            }
        }
        sanitize_track_buses(&mut self.tracks, &bus_ids, &mut fixes);

        if self.input_buses.len() > MAX_INPUT_BUSES {
            self.input_buses.truncate(MAX_INPUT_BUSES);
            fixes.push(format!(
                "barramentos de entrada limitados ao máximo de {MAX_INPUT_BUSES}"
            ));
        }
        let mut seen_inputs = std::collections::HashSet::new();
        for b in &mut self.input_buses {
            if !seen_inputs.insert(b.id) {
                let old = b.id;
                b.id = new_id();
                fixes.push(format!(
                    "id de barramento de entrada duplicado {old} renumerado"
                ));
                seen_inputs.insert(b.id);
            }
            b.volume_db = clampf(fin32(b.volume_db, 0.0), -120.0, 24.0);
            for f in &mut b.fx {
                sanitize_fx(f);
            }
        }
        let input_ids: std::collections::HashSet<Id> =
            self.input_buses.iter().map(|b| b.id).collect();
        sanitize_track_inputs(&mut self.tracks, &input_ids, &mut fixes);

        // Sequências inativas e abas (item 13 do backlog / estilo Premiere Pro)
        if self.sequences.len() > MAX_SEQUENCES {
            self.sequences.truncate(MAX_SEQUENCES);
            fixes.push(format!("sequências limitadas ao máximo de {MAX_SEQUENCES}"));
        }
        if self.active_sequence_id.is_none() {
            if let Some(first) = self.sequences.first() {
                self.active_sequence_id = Some(first.id);
                self.active_sequence_name = Some(first.name.clone());
            } else {
                self.active_sequence_id = Some(new_id());
                self.active_sequence_name = Some(DEFAULT_SEQUENCE_NAME.to_string());
            }
        }
        if self.active_sequence_name.is_none() {
            self.active_sequence_name = Some(DEFAULT_SEQUENCE_NAME.to_string());
        }
        let mut seen_seqs = std::collections::HashSet::new();
        if let Some(aid) = self.active_sequence_id {
            seen_seqs.insert(aid);
        }
        for seq in &mut self.sequences {
            if !seen_seqs.insert(seq.id) {
                let old = seq.id;
                seq.id = new_id();
                fixes.push(format!("id de sequência duplicado {old} renumerado"));
                seen_seqs.insert(seq.id);
            }
            let cleaned: String = seq
                .name
                .trim()
                .replace('\0', "")
                .chars()
                .take(128)
                .collect();
            seq.name = if cleaned.is_empty() {
                "Sequência".to_string()
            } else {
                cleaned
            };
            sanitize_tracks_slice(
                &mut seq.tracks,
                &mut seen_tracks,
                &mut seen_events,
                &media_ids,
                &mut fixes,
            );
            sanitize_track_buses(&mut seq.tracks, &bus_ids, &mut fixes);
            sanitize_track_inputs(&mut seq.tracks, &input_ids, &mut fixes);
            sanitize_markers_and_regions(&mut seq.markers, &mut seq.regions, &mut seq.loop_region);
            seq.cursor = seq.cursor.clamp_safe(Ticks::ZERO, Ticks::MAX);
            seq.scroll_x = seq.scroll_x.clamp_safe(Ticks::ZERO, Ticks::MAX);
            seq.px_per_sec = clampf(fin32(seq.px_per_sec, 100.0), 1.0, 10000.0);
        }
        let act_id = self.active_sequence_id.unwrap_or(0);
        self.sequence_order.retain(|id| seen_seqs.contains(id));
        if !self.sequence_order.contains(&act_id) {
            self.sequence_order.insert(0, act_id);
        }
        for s in &self.sequences {
            if !self.sequence_order.contains(&s.id) {
                self.sequence_order.push(s.id);
            }
        }
        self.format_version = if self.sequences.is_empty() { 1 } else { 2 };

        sanitize_markers_and_regions(&mut self.markers, &mut self.regions, &mut self.loop_region);

        // Pastas manuais (bins), pastas inteligentes e storyboards (§0.4 e §0.5)
        if self.media_bins.len() > MAX_MEDIA_BINS {
            self.media_bins.truncate(MAX_MEDIA_BINS);
            fixes.push(format!("pastas de mídia limitadas a {MAX_MEDIA_BINS}"));
        }
        let mut seen_bins = std::collections::HashSet::new();
        for bin in &mut self.media_bins {
            if !seen_bins.insert(bin.id) {
                bin.id = new_id();
                seen_bins.insert(bin.id);
                fixes.push("id de pasta de mídia duplicado renumerado".into());
            }
            if bin.name.trim().is_empty() {
                bin.name = "Pasta".into();
            }
            let mut seen_m = std::collections::HashSet::new();
            bin.media_ids
                .retain(|id| media_ids.contains(id) && seen_m.insert(*id));
        }
        let bin_ids: std::collections::HashSet<Id> = self.media_bins.iter().map(|b| b.id).collect();
        for bi in 0..self.media_bins.len() {
            let bid = self.media_bins[bi].id;
            if let Some(pid) = self.media_bins[bi].parent_id {
                if !bin_ids.contains(&pid) || !self.validate_bin_parent(bid, Some(pid)) {
                    self.media_bins[bi].parent_id = None;
                    fixes.push(format!(
                        "hierarquia inválida/cíclica da pasta \"{}\" restaurada para a raiz",
                        self.media_bins[bi].name
                    ));
                }
            }
        }

        if self.smart_bins.len() > MAX_MEDIA_BINS {
            self.smart_bins.truncate(MAX_MEDIA_BINS);
            fixes.push(format!("pastas inteligentes limitadas a {MAX_MEDIA_BINS}"));
        }
        let mut seen_smart = std::collections::HashSet::new();
        for sb in &mut self.smart_bins {
            if !seen_smart.insert(sb.id) {
                sb.id = new_id();
                seen_smart.insert(sb.id);
                fixes.push("id de pasta inteligente duplicado renumerado".into());
            }
            if sb.name.trim().is_empty() {
                sb.name = sb.rule.label().into();
            }
            if sb.query.len() > 128 {
                sb.query = sb.query.chars().take(128).collect();
            }
        }

        if self.storyboards.len() > MAX_STORYBOARDS {
            self.storyboards.truncate(MAX_STORYBOARDS);
            fixes.push(format!("storyboards limitados a {MAX_STORYBOARDS}"));
        }
        let mut seen_sb = std::collections::HashSet::new();
        for st in &mut self.storyboards {
            if !seen_sb.insert(st.id) {
                st.id = new_id();
                seen_sb.insert(st.id);
                fixes.push("id de storyboard duplicado renumerado".into());
            }
            if st.name.trim().is_empty() {
                st.name = "Storyboard".into();
            }
            if st.items.len() > MAX_STORYBOARD_ITEMS {
                st.items.truncate(MAX_STORYBOARD_ITEMS);
                fixes.push(format!(
                    "itens do storyboard \"{}\" limitados a {MAX_STORYBOARD_ITEMS}",
                    st.name
                ));
            }
            st.items.retain(|it| media_ids.contains(&it.media_id));
            for it in &mut st.items {
                it.trim_in = it.trim_in.map(|t| t.clamp_safe(Ticks::ZERO, Ticks::MAX));
                it.duration_override = it
                    .duration_override
                    .filter(|d| *d > Ticks::ZERO)
                    .map(|d| d.min(Ticks::MAX));
            }
        }

        if self.project_notes.len() > MAX_PROJECT_NOTES {
            self.project_notes.truncate(MAX_PROJECT_NOTES);
            fixes.push(format!("notas do projeto limitadas a {MAX_PROJECT_NOTES}"));
        }
        let mut seen_notes = std::collections::HashSet::new();
        for note in &mut self.project_notes {
            if note.id == 0 || !seen_notes.insert(note.id) {
                note.id = new_id();
            }
            note.sanitize();
        }

        self.work_folders.sanitize();
        self.sort_events();
        fixes
    }
}

/// Maior dimensão de quadro aceita (evita alocações gigantes).
pub const MAX_DIM: u32 = 8192;

fn sanitize_tracks_slice(
    tracks: &mut [Track],
    seen_tracks: &mut std::collections::HashSet<Id>,
    seen_events: &mut std::collections::HashSet<Id>,
    media_ids: &std::collections::HashSet<Id>,
    fixes: &mut Vec<String>,
) {
    use crate::util::clampf;
    let fin32 = |v: f32, d: f32| if v.is_finite() { v } else { d };
    for t in tracks.iter_mut() {
        if !seen_tracks.insert(t.id) {
            t.id = new_id();
            fixes.push("id de trilha duplicado renumerado".into());
        }
        t.height = clampf(fin32(t.height, 72.0), 28.0, 400.0);
        t.volume_db = clampf(fin32(t.volume_db, 0.0), -120.0, 24.0);
        t.pan = clampf(fin32(t.pan, 0.0), -1.0, 1.0);
        t.surround = t.surround.sanitized();
        t.opacity = clampf(fin32(t.opacity, 1.0), 0.0, 1.0);
        t.default_env_smoothness = clampf(fin32(t.default_env_smoothness, 0.0), 0.0, 1.0);
        let sanitize_motion_list = |mk: &mut Keyframes<MotionKey>| {
            for k in &mut mk.keys {
                k.t = k.t.clamp_safe(Ticks::ZERO, Ticks::MAX);
                k.ease = k.ease.map(KeyEase::sanitized);
                let v = &mut k.value;
                v.x = clampf(fin32(v.x, 0.0), -100.0, 100.0);
                v.y = clampf(fin32(v.y, 0.0), -100.0, 100.0);
                v.scale_x = clampf(fin32(v.scale_x, 1.0), 0.001, 100.0);
                v.scale_y = clampf(fin32(v.scale_y, 1.0), 0.001, 100.0);
                v.rot = fin32(v.rot, 0.0) % 3600.0;
                v.z = clampf(fin32(v.z, 0.0), -100.0, 100.0);
                v.rot_x = fin32(v.rot_x, 0.0) % 3600.0;
                v.rot_y = fin32(v.rot_y, 0.0) % 3600.0;
            }
            mk.keys.sort_by_key(|k| k.t);
            if mk.keys.is_empty() {
                *mk = Keyframes::default();
            }
        };
        sanitize_motion_list(&mut t.motion);
        sanitize_motion_list(&mut t.parent_motion);
        sanitize_envelopes(
            &mut t.envelopes,
            &[
                EnvKind::Volume,
                EnvKind::Pan,
                EnvKind::Opacity,
                EnvKind::FadeToColor,
            ],
        );
        for f in &mut t.fx {
            sanitize_fx(f);
        }
        for e in &mut t.events {
            if !seen_events.insert(e.id) {
                e.id = new_id();
                fixes.push("id de evento duplicado renumerado".into());
            }
            e.start = e.start.clamp_safe(Ticks::ZERO, Ticks::MAX);
            if e.length <= Ticks::ZERO {
                fixes.push(format!("evento \"{}\" com duração inválida", e.name));
            }
            e.length = e.length.clamp_safe(Ticks::from_millis_i64(1), Ticks::MAX);
            e.offset = e.offset.clamp_safe(Ticks::ZERO, Ticks::MAX);
            fixes.extend(crate::takes::sanitize_takes(e, media_ids));
            if e.rate.as_f64() > 100.0 {
                e.rate = Rate::from_ratio(100, 1).unwrap_or(Rate::NORMAL);
            }
            e.gain_db = clampf(fin32(e.gain_db, 0.0), -120.0, 24.0);
            e.opacity = clampf(fin32(e.opacity, 1.0), 0.0, 1.0);
            e.pitch_semitones = clampf(fin32(e.pitch_semitones, 0.0), -24.0, 24.0);
            e.fade_in.len = e.fade_in.len.clamp_safe(Ticks::ZERO, e.length);
            e.fade_out.len = e
                .fade_out
                .len
                .clamp_safe(Ticks::ZERO, e.length - e.fade_in.len);
            if e.crossfade_in_curve == Some(Curve::Hold) {
                e.crossfade_in_curve = None;
            }
            if e.crossfade_out_curve == Some(Curve::Hold) {
                e.crossfade_out_curve = None;
            }
            for k in &mut e.pan_crop.keys {
                k.t = k.t.clamp_safe(Ticks::MIN_NEGATIVE, Ticks::MAX);
                k.ease = k.ease.map(KeyEase::sanitized);
                let v = &mut k.value;
                v.cx = clampf(fin32(v.cx, 0.5), -100.0, 100.0);
                v.cy = clampf(fin32(v.cy, 0.5), -100.0, 100.0);
                v.size = clampf(fin32(v.size, 1.0), 0.001, 100.0);
                v.rot = fin32(v.rot, 0.0) % 3600.0;
            }
            e.pan_crop.keys.sort_by_key(|k| k.t);
            if e.pan_crop.keys.is_empty() {
                e.pan_crop = Keyframes::default();
            }
            if let Some(mask) = e.pan_crop_mask.as_deref_mut() {
                mask.sanitize();
            }
            if let Some(tr) = &mut e.transition {
                tr.softness = clampf(fin32(tr.softness, 0.0), 0.0, 0.5);
            }
            for f in &mut e.fx {
                sanitize_fx(f);
            }
            sanitize_envelopes(
                &mut e.envelopes,
                &[
                    EnvKind::Volume,
                    EnvKind::Pan,
                    EnvKind::Opacity,
                    EnvKind::FadeToColor,
                    EnvKind::Velocity,
                ],
            );
            e.stereo_3d = e.stereo_3d.sanitized();
        }
    }

    // Saneamento da hierarquia pai/filho de trilhas (§0.5: referências inexistentes ou ciclos).
    let track_ids: Vec<Id> = tracks.iter().map(|t| t.id).collect();
    for ti in 0..track_ids.len() {
        let tid = track_ids[ti];
        if tracks[ti].parent_track_id.is_some()
            && Project::validate_tracks_parent_in_slice(tracks, tid, tracks[ti].parent_track_id)
                .is_err()
        {
            let name = tracks[ti].name.clone();
            tracks[ti].parent_track_id = None;
            fixes.push(format!(
                "vínculo pai/filho inválido ou cíclico removido da trilha \"{name}\""
            ));
        }
    }

    // Saneamento de Sync Links (§0.4 e §0.5: referências inexistentes ou ciclos).
    let valid_sync: std::collections::HashMap<Id, Id> = tracks
        .iter()
        .flat_map(|t| t.events.iter())
        .filter_map(|e| e.sync_link_master.map(|m| (e.id, m)))
        .collect();
    for t in tracks.iter_mut() {
        for e in &mut t.events {
            if let Some(mid) = e.sync_link_master {
                let mut cur = mid;
                let mut visited = std::collections::HashSet::new();
                visited.insert(e.id);
                let mut ok = seen_events.contains(&mid);
                let mut depth = 0usize;
                while ok {
                    if !visited.insert(cur) || depth >= 32 {
                        ok = false;
                        break;
                    }
                    depth += 1;
                    let Some(&next) = valid_sync.get(&cur) else {
                        break;
                    };
                    cur = next;
                }
                if !ok {
                    e.sync_link_master = None;
                    fixes.push(format!(
                        "Sync Link inválido ou cíclico removido do evento \"{}\"",
                        e.name
                    ));
                }
            }
        }
    }
}

/// Trilhas de vídeo não gravam áudio, e trilhas de áudio só apontam para
/// barramentos de entrada que existem.
fn sanitize_track_inputs(
    tracks: &mut [Track],
    input_ids: &std::collections::HashSet<Id>,
    fixes: &mut Vec<String>,
) {
    for t in tracks.iter_mut() {
        let Some(bid) = t.input_bus else {
            continue;
        };
        if t.kind != TrackKind::Audio || !input_ids.contains(&bid) {
            t.input_bus = None;
            fixes.push(format!(
                "barramento de entrada inexistente na trilha \"{}\" trocado pela entrada do sistema",
                t.name
            ));
        }
    }
}

fn sanitize_track_buses(
    tracks: &mut [Track],
    bus_ids: &std::collections::HashSet<Id>,
    fixes: &mut Vec<String>,
) {
    use crate::util::clampf;
    let fin32 = |v: f32, d: f32| if v.is_finite() { v } else { d };
    for t in tracks.iter_mut() {
        if t.kind != TrackKind::Audio {
            t.output_bus = None;
            t.sends.clear();
            continue;
        }
        if let Some(bid) = t.output_bus {
            if !bus_ids.contains(&bid) {
                t.output_bus = None;
                fixes.push(format!(
                    "barramento de saída inexistente na trilha \"{}\" restaurado para Master",
                    t.name
                ));
            }
        }
        t.sends.retain(|s| bus_ids.contains(&s.bus_id));
        if t.sends.len() > MAX_AUDIO_BUSES {
            t.sends.truncate(MAX_AUDIO_BUSES);
        }
        for s in &mut t.sends {
            s.level_db = clampf(fin32(s.level_db, -6.0), -120.0, 24.0);
        }
    }
}

fn sanitize_markers_and_regions(
    markers: &mut [Marker],
    regions: &mut [Region],
    loop_region: &mut Option<(Ticks, Ticks)>,
) {
    for m in markers.iter_mut() {
        m.t = m.t.clamp_safe(Ticks::ZERO, Ticks::MAX);
        m.label = m.label.chars().filter(|&c| c != '\0').take(256).collect();
        m.command_type = m
            .command_type
            .trim()
            .chars()
            .filter(|&c| c != '\0')
            .take(64)
            .collect();
        m.command_arg = m
            .command_arg
            .chars()
            .filter(|&c| c != '\0')
            .take(512)
            .collect();
    }
    for r in regions.iter_mut() {
        if r.end < r.start {
            std::mem::swap(&mut r.start, &mut r.end);
        }
        r.start = r.start.clamp_safe(Ticks::ZERO, Ticks::MAX);
        r.end = r.end.clamp_safe(r.start, Ticks::MAX);
    }
    *loop_region = loop_region
        .filter(|(a, b)| b > a && *a >= Ticks::ZERO)
        .map(|(a, b)| (a.min(Ticks::MAX), b.min(Ticks::MAX)));
}

fn sanitize_envelopes(envelopes: &mut Vec<Envelope>, allowed: &[EnvKind]) {
    let mut kinds = std::collections::HashSet::new();
    envelopes.retain(|e| allowed.contains(&e.kind) && kinds.insert(e.kind));
    for env in envelopes.iter_mut() {
        let (lo, hi) = env.kind.range();
        env.points.retain(|p| p.v.is_finite());
        for p in &mut env.points {
            p.t = p.t.clamp_safe(Ticks::ZERO, Ticks::MAX);
            p.v = crate::util::clampf(p.v, lo, hi);
            p.smoothness = if p.smoothness.is_finite() {
                crate::util::clampf(p.smoothness, 0.0, 1.0)
            } else {
                0.0
            };
        }
        env.sort();
        if env.points.is_empty() {
            *env = Envelope::new(env.kind);
        }
    }
}

fn sanitize_fx(f: &mut FxInstance) {
    // a referência OFX só vale em efeitos OFX; sem ela o efeito vira inofensivo
    if f.kind == FxKind::Ofx {
        match f.ofx.as_mut() {
            Some(o) => o.sanitize(),
            None => f.enabled = false,
        }
    } else {
        f.ofx = None;
    }
    // idem para a referência VST3
    if f.kind == FxKind::Vst3 {
        match f.vst3.as_mut() {
            Some(v) => v.sanitize(),
            None => f.enabled = false,
        }
    } else {
        f.vst3 = None;
    }
    if let Some(cg) = f.color_grade.as_mut() {
        if f.kind == FxKind::ColorCorrector {
            cg.sanitize();
        } else {
            f.color_grade = None;
        }
    }
    if let Some(bm) = f.bezier_mask.as_deref_mut() {
        if f.kind == FxKind::BezierMasking {
            bm.sanitize();
        } else {
            f.bezier_mask = None;
        }
    }
    let specs = f.kind.params();
    f.params.truncate(specs.len());
    while f.params.len() < specs.len() {
        let d = specs.get(f.params.len()).map(|s| s.default).unwrap_or(0.0);
        f.params.push(AnimParam {
            value: d,
            keys: vec![],
            curves: vec![],
            eases: vec![],
            bypassed: false,
        });
    }
    for (p, spec) in f.params.iter_mut().zip(specs.iter()) {
        if !p.value.is_finite() {
            p.value = spec.default;
        }
        p.keys.retain(|k| k.1.is_finite());
        for k in &mut p.keys {
            k.0 = k.0.clamp_safe(Ticks::MIN_NEGATIVE, Ticks::MAX);
        }
        p.keys.sort_by_key(|k| k.0);
        p.eases.truncate(p.keys.len());
        for e in p.eases.iter_mut().flatten() {
            *e = e.sanitized();
        }
    }
}

fn sanitize_gen(g: &mut GenSpec) {
    use crate::util::clampf;
    let col = |c: &mut [f32; 4]| {
        for v in c.iter_mut() {
            *v = if v.is_finite() {
                clampf(*v, 0.0, 1.0)
            } else {
                1.0
            };
        }
    };
    match g {
        GenSpec::SolidColor { color } => col(color),
        GenSpec::Gradient { a, b, angle, .. } => {
            col(a);
            col(b);
            if !angle.is_finite() {
                *angle = 0.0;
            }
        }
        GenSpec::Checkerboard { a, b, cells } => {
            col(a);
            col(b);
            *cells = (*cells).clamp(1, 512);
        }
        GenSpec::ColorBars | GenSpec::Noise { .. } => {}
        GenSpec::TestPattern { pattern } => *pattern = (*pattern).min(3),
        GenSpec::NoiseTexture {
            a,
            b,
            scale,
            octaves,
            ..
        } => {
            col(a);
            col(b);
            *scale = if scale.is_finite() {
                clampf(*scale, 0.01, 1.0)
            } else {
                0.2
            };
            *octaves = (*octaves).clamp(1, 8);
        }
        GenSpec::Ofx(r) => r.sanitize(),
        GenSpec::Shape(sh) => {
            col(&mut sh.fill);
            col(&mut sh.stroke);
            col(&mut sh.background);
            let f = |v: f32, d: f32, lo: f32, hi: f32| {
                if v.is_finite() {
                    clampf(v, lo, hi)
                } else {
                    d
                }
            };
            sh.x = f(sh.x, 0.5, 0.0, 1.0);
            sh.y = f(sh.y, 0.5, 0.0, 1.0);
            sh.width = f(sh.width, 0.4, 0.02, 1.0);
            sh.height = f(sh.height, 0.3, 0.02, 1.0);
            sh.stroke_width = f(sh.stroke_width, 0.01, 0.0, 0.15);
            sh.corner_radius = f(sh.corner_radius, 0.12, 0.0, 0.5);
            sh.rotation = f(sh.rotation, 0.0, -360.0, 360.0);
            sh.sides = sh.sides.clamp(3, 12);
        }
        GenSpec::Counter(ct) => {
            col(&mut ct.color);
            col(&mut ct.outline_color);
            col(&mut ct.background);
            let f = |v: f32, d: f32, lo: f32, hi: f32| {
                if v.is_finite() {
                    clampf(v, lo, hi)
                } else {
                    d
                }
            };
            ct.start_value = f(ct.start_value, 10.0, -1_000_000.0, 1_000_000.0);
            ct.end_value = f(ct.end_value, 0.0, -1_000_000.0, 1_000_000.0);
            ct.duration = f(ct.duration, 10.0, 0.1, 86400.0);
            ct.size = f(ct.size, 14.0, 2.0, 40.0);
            ct.outline = f(ct.outline, 0.3, 0.0, 4.0);
            ct.x = f(ct.x, 0.5, 0.0, 1.0);
            ct.y = f(ct.y, 0.5, 0.0, 1.0);
            if ct.prefix.len() > 64 {
                let mut end = 64;
                while !ct.prefix.is_char_boundary(end) {
                    end -= 1;
                }
                ct.prefix.truncate(end);
            }
            if ct.suffix.len() > 64 {
                let mut end = 64;
                while !ct.suffix.is_char_boundary(end) {
                    end -= 1;
                }
                ct.suffix.truncate(end);
            }
        }
        GenSpec::BroadcastBars { .. } => {}
        GenSpec::ColorGradient(cg) => {
            col(&mut cg.a);
            col(&mut cg.b);
            col(&mut cg.c);
            let f = |v: f32, d: f32, lo: f32, hi: f32| {
                if v.is_finite() {
                    clampf(v, lo, hi)
                } else {
                    d
                }
            };
            cg.cx = f(cg.cx, 0.5, 0.0, 1.0);
            cg.cy = f(cg.cy, 0.5, 0.0, 1.0);
            cg.angle = f(cg.angle, 0.0, -360.0, 360.0);
            cg.mid_pos = f(cg.mid_pos, 0.5, 0.05, 0.95);
            cg.aspect = f(cg.aspect, 1.0, 0.2, 5.0);
        }
        GenSpec::ProNoise(pn) => {
            col(&mut pn.a);
            col(&mut pn.b);
            col(&mut pn.c);
            let f = |v: f32, d: f32, lo: f32, hi: f32| {
                if v.is_finite() {
                    clampf(v, lo, hi)
                } else {
                    d
                }
            };
            pn.freq_x = f(pn.freq_x, 4.0, 0.5, 32.0);
            pn.freq_y = f(pn.freq_y, 4.0, 0.5, 32.0);
            pn.octaves = pn.octaves.clamp(1, 8);
            pn.speed = f(pn.speed, 0.5, 0.0, 10.0);
        }
        GenSpec::CreditRoll(cr) => {
            col(&mut cr.color);
            col(&mut cr.header_color);
            col(&mut cr.background);
            let f = |v: f32, d: f32, lo: f32, hi: f32| {
                if v.is_finite() {
                    clampf(v, lo, hi)
                } else {
                    d
                }
            };
            cr.font_size = f(cr.font_size, 5.5, 1.5, 30.0);
            cr.scroll_duration = f(cr.scroll_duration, 10.0, 0.5, 3600.0);
            cr.line_spacing = f(cr.line_spacing, 1.35, 0.8, 4.0);
            if cr.title.len() > 512 {
                let mut end = 512;
                while !cr.title.is_char_boundary(end) {
                    end -= 1;
                }
                cr.title.truncate(end);
            }
            if cr.lines.len() > 16384 {
                let mut end = 16384;
                while !cr.lines.is_char_boundary(end) {
                    end -= 1;
                }
                cr.lines.truncate(end);
            }
        }
        GenSpec::Text(t) => {
            col(&mut t.color);
            col(&mut t.outline_color);
            col(&mut t.background);
            let f = |v: f32, d: f32, lo: f32, hi: f32| {
                if v.is_finite() {
                    clampf(v, lo, hi)
                } else {
                    d
                }
            };
            t.size = f(t.size, 10.0, 0.5, 100.0);
            t.outline = f(t.outline, 0.0, 0.0, 10.0);
            t.line_spacing = f(t.line_spacing, 1.2, 0.5, 5.0);
            t.anim_duration = f(t.anim_duration, 5.0, 0.1, 3600.0);
            t.x = f(t.x, 0.5, -10.0, 10.0);
            t.y = f(t.y, 0.5, -10.0, 10.0);
            if t.text.len() > 100_000 {
                let mut cut = 100_000;
                while !t.text.is_char_boundary(cut) {
                    cut -= 1;
                }
                t.text.truncate(cut);
            }
        }
    }
}

impl Project {
    /// Carrega um projeto de JSON validando-o.
    pub fn from_json(text: &str) -> Result<(Project, Vec<String>), String> {
        let mut p: Project =
            serde_json::from_str(text).map_err(|e| format!("projeto inválido: {e}"))?;
        let fixes = p.sanitize();
        bump_ids(p.max_id());
        Ok((p, fixes))
    }

    /// Carrega um projeto `.neoveg` (ou `.nvp` legado) a partir de um arquivo.
    pub fn load_file(path: &std::path::Path) -> Result<(Project, Vec<String>), String> {
        const MAX_PROJECT_BYTES: u64 = 64 * 1024 * 1024;
        let meta = std::fs::metadata(path)
            .map_err(|e| format!("não foi possível acessar {}: {e}", path.display()))?;
        if meta.len() > MAX_PROJECT_BYTES {
            return Err(format!(
                "arquivo de projeto excede o limite de {} MiB",
                MAX_PROJECT_BYTES / (1024 * 1024)
            ));
        }
        let bytes =
            std::fs::read(path).map_err(|e| format!("erro ao ler {}: {e}", path.display()))?;
        Self::from_bytes(&bytes)
    }

    /// Carrega um projeto a partir dos bytes do arquivo: o pacote `.neoveg`
    /// (ZIP com `project.json` e uma entrada `.nvegseq` por sequência) ou o
    /// JSON dos projetos antigos e dos arquivos de recuperação.
    pub fn from_bytes(bytes: &[u8]) -> Result<(Project, Vec<String>), String> {
        if crate::package::is_package(bytes) {
            let (mut p, mut fixes) = crate::package::read_package(bytes)?;
            fixes.extend(p.sanitize());
            bump_ids(p.max_id());
            return Ok((p, fixes));
        }
        let text = std::str::from_utf8(bytes)
            .map_err(|_| "projeto inválido: não é um pacote .neoveg nem JSON".to_string())?;
        Self::from_json(text.trim_start_matches('\u{feff}'))
    }

    /// Salva o projeto em disco com o backup padrão: uma cópia `.bak` da
    /// versão anterior, como o `.veg.bak` do VEGAS Pro.
    pub fn save_file(&self, path: &std::path::Path) -> Result<(), String> {
        self.save_file_with_backup(path, true, 1)
    }

    /// Salva o projeto em disco gravando em arquivo temporário, rotacionando cópias
    /// de segurança existentes (.bak, .bak1, .bak2) e renomeando atomicamente.
    pub fn save_file_with_backup(
        &self,
        path: &std::path::Path,
        backup_enabled: bool,
        backup_copies: usize,
    ) -> Result<(), String> {
        let bytes = crate::package::write_package(self)?;
        let tmp = path.with_extension("neoveg.tmp");
        crate::recovery::write_file_synced(&tmp, &bytes)
            .map_err(|e| format!("erro ao gravar {}: {e}", tmp.display()))?;

        if backup_enabled && path.exists() {
            if let Err(e) = rotate_project_backups(path, backup_copies) {
                // Em caso de falha na rotação (ex.: permissão temporária de leitura),
                // não aborta o salvamento do projeto atual.
                crate::util::log_warn(&format!(
                    "falha ao rotacionar backups de {}: {e}",
                    path.display()
                ));
            }
        }

        std::fs::rename(&tmp, path)
            .map_err(|e| format!("erro ao finalizar {}: {e}", path.display()))
    }
}

/// Gera o caminho para a cópia de backup do projeto no índice `idx` (0-indexado).
///
/// O primeiro backup (índice 0) recebe a extensão canônica `.bak` (ex.: `projeto.neoveg.bak`).
/// Os backups históricos subsequentes recebem sufixos numerados `.bak1`, `.bak2`, etc.
pub fn backup_path_for(path: &std::path::Path, idx: usize) -> std::path::PathBuf {
    let file_name = path
        .file_name()
        .map(|f| f.to_string_lossy())
        .unwrap_or_else(|| std::borrow::Cow::Borrowed("projeto.neoveg"));
    let suffix = if idx == 0 {
        format!("{file_name}.bak")
    } else {
        format!("{file_name}.bak{idx}")
    };
    path.with_file_name(suffix)
}

/// Rotaciona as cópias de segurança existentes preservando até `copies` arquivos de backup.
pub fn rotate_project_backups(path: &std::path::Path, copies: usize) -> Result<(), String> {
    if copies == 0 || !path.exists() {
        return Ok(());
    }
    let max_idx = copies.saturating_sub(1);
    let oldest = backup_path_for(path, max_idx);
    if oldest.exists() {
        let _ = std::fs::remove_file(&oldest);
    }
    for i in (1..=max_idx).rev() {
        let prev = backup_path_for(path, i - 1);
        let curr = backup_path_for(path, i);
        if prev.exists() {
            let _ = std::fs::rename(&prev, &curr)
                .or_else(|_| std::fs::copy(&prev, &curr).and_then(|_| std::fs::remove_file(&prev)));
        }
    }
    let first = backup_path_for(path, 0);
    std::fs::copy(path, &first)
        .map_err(|e| format!("erro ao criar cópia de backup {}: {e}", first.display()))?;
    Ok(())
}

/// Extensões reconhecidas para arquivos de projeto do Neoveg (`.neoveg` padrão + `.nvp` legado).
pub const PROJECT_EXTS: [&str; 2] = ["neoveg", "nvp"];

pub fn is_project_file(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| PROJECT_EXTS.iter().any(|p| ext.eq_ignore_ascii_case(p)))
        .unwrap_or(false)
}

// ---------------------------------------------------------------------------
// Mídia
// ---------------------------------------------------------------------------

fn de_opt_fps<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<FrameRate>, D::Error> {
    use serde::de::{self, MapAccess, Visitor};
    struct V;
    impl<'de> Visitor<'de> for V {
        type Value = Option<FrameRate>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("taxa de quadros opcional ou null")
        }
        fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_some<D2: serde::Deserializer<'de>>(
            self,
            des: D2,
        ) -> Result<Self::Value, D2::Error> {
            des.deserialize_any(V)
        }
        fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
            Ok(if v <= 0 {
                None
            } else {
                FrameRate::from_f64(v as f64)
            })
        }
        fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
            Ok(if v == 0 {
                None
            } else {
                FrameRate::from_f64(v as f64)
            })
        }
        fn visit_f64<E: de::Error>(self, v: f64) -> Result<Self::Value, E> {
            Ok(if !v.is_finite() || v <= 0.0 {
                None
            } else {
                FrameRate::from_f64(v)
            })
        }
        fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
            let mut num: Option<u32> = None;
            let mut den: Option<u32> = None;
            while let Some(k) = map.next_key::<String>()? {
                match k.as_str() {
                    "num" => num = Some(map.next_value()?),
                    "den" => den = Some(map.next_value()?),
                    _ => {
                        let _: de::IgnoredAny = map.next_value()?;
                    }
                }
            }
            match (num, den) {
                (Some(n), Some(d)) => Ok(FrameRate::new(n, d)),
                _ => Ok(None),
            }
        }
    }
    d.deserialize_option(V)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MediaItem {
    pub id: Id,
    pub name: String,
    pub source: MediaSource,
    /// Duração exata em ticks (`None` = ilimitada: imagens estáticas e mídia gerada).
    pub duration: Option<Ticks>,
    pub has_video: bool,
    pub has_audio: bool,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default, deserialize_with = "de_opt_fps")]
    pub fps: Option<FrameRate>,
    #[serde(default)]
    pub info: String,
    /// Arquivo auxiliar leve de proxy para edição em hardware modesto (§3.6).
    #[serde(default)]
    pub proxy_path: Option<String>,
}

impl MediaItem {
    /// Proxies de vídeo só se aplicam a clipes de vídeo com duração finita
    /// (vídeo, sequência de imagens ou projeto/sequência aninhada) — nunca a
    /// imagens estáticas (`duration == None`), áudio puro ou mídia gerada.
    pub fn can_build_proxy(&self) -> bool {
        self.has_video
            && self.duration.is_some()
            && !matches!(self.source, MediaSource::Generated(_))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum MediaSource {
    File {
        path: String,
    },
    ImageSequence {
        paths: Vec<String>,
        fps: FrameRate,
    },
    Generated(GenSpec),
    /// Linha do tempo aninhada (projeto `.neoveg` inserido como evento, p. 114).
    NestedProject {
        path: String,
    },
    /// Sequência interna do projeto aninhada como mídia (Premiere Pro ref. pp. 290–291).
    Sequence {
        id: Id,
    },
}

pub const MAX_MEDIA_BINS: usize = 256;
pub const MAX_BIN_DEPTH: usize = 32;
pub const MAX_STORYBOARDS: usize = 64;
pub const MAX_STORYBOARD_ITEMS: usize = 1024;
pub const MAX_SEQUENCES: usize = 64;
/// Profundidade máxima de sequências aninhadas (AGENTS.md §0.5: aciclicidade e profundidade limitada).
pub const MAX_NESTED_SEQUENCE_DEPTH: usize = 32;
/// Nome da primeira sequência de um projeto novo.
pub const DEFAULT_SEQUENCE_NAME: &str = "Sequência 01";

/// Rótulo da aba de uma sequência: o nome do arquivo `.nvegseq` dela dentro
/// do pacote `.neoveg` (ex.: "Sequência 01.nvegseq").
pub fn sequence_file_label(name: &str) -> String {
    format!("{name}.{}", crate::package::SEQUENCE_EXT)
}

/// Pasta manual (*Bin*) para organização hierárquica da mídia do projeto.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaBin {
    pub id: Id,
    pub name: String,
    #[serde(default)]
    pub parent_id: Option<Id>,
    #[serde(default)]
    pub media_ids: Vec<Id>,
}

/// Critério de filtragem de uma pasta inteligente (*Smart Bin*).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SmartBinRule {
    #[default]
    AllVideo,
    AudioOnly,
    StillImages,
    Generated,
    Unused,
    WithProxy,
    NameContains,
}

impl SmartBinRule {
    pub const ALL: [SmartBinRule; 7] = [
        SmartBinRule::AllVideo,
        SmartBinRule::AudioOnly,
        SmartBinRule::StillImages,
        SmartBinRule::Generated,
        SmartBinRule::Unused,
        SmartBinRule::WithProxy,
        SmartBinRule::NameContains,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SmartBinRule::AllVideo => "Com vídeo",
            SmartBinRule::AudioOnly => "Somente áudio",
            SmartBinRule::StillImages => "Imagens estáticas",
            SmartBinRule::Generated => "Mídias geradas",
            SmartBinRule::Unused => "Não utilizadas",
            SmartBinRule::WithProxy => "Com proxy de vídeo",
            SmartBinRule::NameContains => "Texto no nome",
        }
    }

    pub fn matches(
        self,
        query: &str,
        m: &MediaItem,
        used_media: &std::collections::HashSet<Id>,
    ) -> bool {
        let base = match self {
            SmartBinRule::AllVideo => m.has_video && m.duration.is_some(),
            SmartBinRule::AudioOnly => m.has_audio && !m.has_video,
            SmartBinRule::StillImages => {
                m.has_video
                    && m.duration.is_none()
                    && !matches!(m.source, MediaSource::Generated(_))
            }
            SmartBinRule::Generated => matches!(m.source, MediaSource::Generated(_)),
            SmartBinRule::Unused => !used_media.contains(&m.id),
            SmartBinRule::WithProxy => m.proxy_path.is_some(),
            SmartBinRule::NameContains => true,
        };
        if !base {
            return false;
        }
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return true;
        }
        m.name.to_lowercase().contains(&q) || m.info.to_lowercase().contains(&q)
    }
}

/// Pasta inteligente (*Smart Bin*) persistente com filtro dinâmico.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmartBin {
    pub id: Id,
    pub name: String,
    pub rule: SmartBinRule,
    #[serde(default)]
    pub query: String,
}

/// Entrada ordenada de uma mídia dentro de um *Storyboard*.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoryboardItem {
    pub media_id: Id,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub trim_in: Option<Ticks>,
    #[serde(default)]
    pub duration_override: Option<Ticks>,
}

/// Sequência de *storyboard* do projeto para organização e inserção sequencial.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Storyboard {
    pub id: Id,
    pub name: String,
    #[serde(default)]
    pub items: Vec<StoryboardItem>,
}

/// Mídia gerada (Media Generators): cores sólidas, gradientes, padrões, texto.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum GenSpec {
    SolidColor {
        color: [f32; 4],
    },
    Gradient {
        a: [f32; 4],
        b: [f32; 4],
        angle: f32,
        radial: bool,
    },
    Checkerboard {
        a: [f32; 4],
        b: [f32; 4],
        cells: u32,
    },
    ColorBars,
    Noise {
        mono: bool,
        animated: bool,
    },
    /// Padrão de teste técnico (0: grade e círculo, 1: rampa de cinza,
    /// 2: placa de zona, 3: grade de pixels).
    TestPattern {
        pattern: u32,
    },
    /// Textura de ruído fractal suave entre duas cores.
    NoiseTexture {
        a: [f32; 4],
        b: [f32; 4],
        /// Tamanho do grão maior, em fração da altura (0,01..1).
        scale: f32,
        /// Camadas de detalhe (1..8).
        octaves: u32,
        animated: bool,
    },
    Text(TextSpec),
    /// Gerador de créditos rolantes (*Credit Roll*, VEGAS Pro).
    CreditRoll(CreditRollSpec),
    /// Gerador de mídia OFX externo (`OfxImageEffectContextGenerator` / `General`).
    Ofx(OfxFxRef),
    /// Gerador de formas geométricas vetoriais e callouts (*Shapes*).
    Shape(ShapeSpec),
    /// Gerador de contador regressivo/progressivo e cronômetro (*Countdown / Counter*).
    Counter(CounterSpec),
    /// Barras de cor broadcast profissionais (SMPTE 75%, EBU 75%, ARIB STD-B28, SMPTE RP 219).
    BroadcastBars {
        standard: BroadcastBarsStandard,
    },
    /// Gradiente avançado multi-cor (Linear, Radial, Elíptico e Retangular).
    ColorGradient(ColorGradientSpec),
    /// Textura de ruído procedural avançada (Nuvens, Mármore, Madeira, Anéis, Plasma, Células).
    ProNoise(ProNoiseSpec),
}

/// Tipo de forma geométrica vetorial do gerador `GenSpec::Shape`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ShapeKind {
    #[default]
    Rect,
    RoundedRect,
    Ellipse,
    Line,
    Arrow,
    Star,
    Polygon,
    Callout,
}

impl ShapeKind {
    pub const ALL: [ShapeKind; 8] = [
        Self::Rect,
        Self::RoundedRect,
        Self::Ellipse,
        Self::Line,
        Self::Arrow,
        Self::Star,
        Self::Polygon,
        Self::Callout,
    ];

    pub fn name_in(self, lang: neoveg_common::Language) -> &'static str {
        let pt = match self {
            Self::Rect => "Retângulo",
            Self::RoundedRect => "Retângulo arredondado",
            Self::Ellipse => "Elipse / Círculo",
            Self::Line => "Linha",
            Self::Arrow => "Seta",
            Self::Star => "Estrela",
            Self::Polygon => "Polígono",
            Self::Callout => "Balão (Callout)",
        };
        neoveg_common::tr(lang, pt)
    }
}

/// Especificação do gerador de formas geométricas vetoriais (`GenSpec::Shape`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShapeSpec {
    pub kind: ShapeKind,
    pub fill: [f32; 4],
    pub stroke: [f32; 4],
    pub background: [f32; 4],
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub stroke_width: f32,
    pub corner_radius: f32,
    pub rotation: f32,
    pub sides: u32,
}

impl Default for ShapeSpec {
    fn default() -> Self {
        Self {
            kind: ShapeKind::RoundedRect,
            fill: [0.16, 0.52, 0.92, 0.92],
            stroke: [1.0, 1.0, 1.0, 1.0],
            background: [0.0, 0.0, 0.0, 0.0],
            x: 0.5,
            y: 0.5,
            width: 0.42,
            height: 0.30,
            stroke_width: 0.012,
            corner_radius: 0.14,
            rotation: 0.0,
            sides: 5,
        }
    }
}

/// Formato de exibição do gerador `GenSpec::Counter`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum CounterFormat {
    #[default]
    MmSs,
    HhMmSs,
    SecondsDec,
    Integer,
}

impl CounterFormat {
    pub const ALL: [CounterFormat; 4] = [Self::MmSs, Self::HhMmSs, Self::SecondsDec, Self::Integer];

    pub fn name_in(self, lang: neoveg_common::Language) -> &'static str {
        let pt = match self {
            Self::MmSs => "MM:SS",
            Self::HhMmSs => "HH:MM:SS",
            Self::SecondsDec => "Segundos (0.0)",
            Self::Integer => "Número inteiro",
        };
        neoveg_common::tr(lang, pt)
    }
}

/// Especificação do gerador Contador / Cronômetro (`GenSpec::Counter`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CounterSpec {
    pub start_value: f32,
    pub end_value: f32,
    pub duration: f32,
    pub format: CounterFormat,
    pub prefix: String,
    pub suffix: String,
    pub font_path: String,
    pub size: f32,
    pub color: [f32; 4],
    pub outline_color: [f32; 4],
    pub outline: f32,
    pub background: [f32; 4],
    pub x: f32,
    pub y: f32,
}

impl Default for CounterSpec {
    fn default() -> Self {
        Self {
            start_value: 10.0,
            end_value: 0.0,
            duration: 10.0,
            format: CounterFormat::MmSs,
            prefix: String::new(),
            suffix: String::new(),
            font_path: String::new(),
            size: 16.0,
            color: [1.0, 1.0, 1.0, 1.0],
            outline_color: [0.0, 0.0, 0.0, 1.0],
            outline: 0.4,
            background: [0.0, 0.0, 0.0, 0.0],
            x: 0.5,
            y: 0.5,
        }
    }
}

/// Padrões broadcast de barras de cor (`GenSpec::BroadcastBars`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BroadcastBarsStandard {
    #[default]
    Smpte75,
    Ebu75,
    AribStdB28,
    SmpteRp219,
}

impl BroadcastBarsStandard {
    pub const ALL: [BroadcastBarsStandard; 4] = [
        Self::Smpte75,
        Self::Ebu75,
        Self::AribStdB28,
        Self::SmpteRp219,
    ];

    pub fn name_in(self, lang: neoveg_common::Language) -> &'static str {
        let pt = match self {
            Self::Smpte75 => "SMPTE 75% (SD)",
            Self::Ebu75 => "EBU 75% (PAL)",
            Self::AribStdB28 => "ARIB STD-B28 (HD)",
            Self::SmpteRp219 => "SMPTE RP 219 (HD)",
        };
        neoveg_common::tr(lang, pt)
    }
}

/// Geometria do gradiente avançado (`GenSpec::ColorGradient`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum GradientKind {
    #[default]
    Linear,
    Radial,
    Elliptical,
    Rectangular,
}

impl GradientKind {
    pub const ALL: [GradientKind; 4] = [
        Self::Linear,
        Self::Radial,
        Self::Elliptical,
        Self::Rectangular,
    ];

    pub fn name_in(self, lang: neoveg_common::Language) -> &'static str {
        let pt = match self {
            Self::Linear => "Linear",
            Self::Radial => "Radial",
            Self::Elliptical => "Elíptico",
            Self::Rectangular => "Retangular",
        };
        neoveg_common::tr(lang, pt)
    }
}

/// Especificação do gradiente avançado multi-cor (`GenSpec::ColorGradient`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorGradientSpec {
    pub kind: GradientKind,
    pub a: [f32; 4],
    pub b: [f32; 4],
    pub c: [f32; 4],
    pub use_mid: bool,
    pub mid_pos: f32,
    pub cx: f32,
    pub cy: f32,
    pub angle: f32,
    pub aspect: f32,
}

impl Default for ColorGradientSpec {
    fn default() -> Self {
        Self {
            kind: GradientKind::Elliptical,
            a: [0.98, 0.55, 0.18, 1.0],
            b: [0.65, 0.14, 0.46, 1.0],
            c: [0.06, 0.08, 0.24, 1.0],
            use_mid: true,
            mid_pos: 0.48,
            cx: 0.5,
            cy: 0.5,
            angle: 0.0,
            aspect: 1.5,
        }
    }
}

/// Estilo procedural do gerador `GenSpec::ProNoise` (paridade com VEGAS Noise Texture).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ProNoiseStyle {
    #[default]
    Clouds,
    Marble,
    Wood,
    Rings,
    Plasma,
    Cellular,
}

impl ProNoiseStyle {
    pub const ALL: [ProNoiseStyle; 6] = [
        Self::Clouds,
        Self::Marble,
        Self::Wood,
        Self::Rings,
        Self::Plasma,
        Self::Cellular,
    ];

    pub fn name_in(self, lang: neoveg_common::Language) -> &'static str {
        let pt = match self {
            Self::Clouds => "Nuvens volumosas",
            Self::Marble => "Mármore",
            Self::Wood => "Madeira",
            Self::Rings => "Anéis",
            Self::Plasma => "Plasma",
            Self::Cellular => "Células / Lava",
        };
        neoveg_common::tr(lang, pt)
    }
}

/// Especificação do gerador de textura procedural avançada (`GenSpec::ProNoise`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProNoiseSpec {
    pub style: ProNoiseStyle,
    pub a: [f32; 4],
    pub b: [f32; 4],
    pub c: [f32; 4],
    pub freq_x: f32,
    pub freq_y: f32,
    pub octaves: u32,
    pub animated: bool,
    pub speed: f32,
}

impl Default for ProNoiseSpec {
    fn default() -> Self {
        Self {
            style: ProNoiseStyle::Plasma,
            a: [0.08, 0.05, 0.25, 1.0],
            b: [0.20, 0.65, 0.90, 1.0],
            c: [0.98, 0.85, 0.35, 1.0],
            freq_x: 4.0,
            freq_y: 4.0,
            octaves: 5,
            animated: true,
            speed: 0.5,
        }
    }
}

/// Especificação do gerador *Rolagem de Créditos* (*Credit Roll*).
/// Linhas no formato `Função | Nome` são exibidas em duas colunas; linhas
/// iniciadas por `# ` viram cabeçalhos em destaque.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CreditRollSpec {
    pub title: String,
    pub lines: String,
    pub font_path: String,
    /// Tamanho base da fonte em % da altura do quadro.
    pub font_size: f32,
    pub color: [f32; 4],
    pub header_color: [f32; 4],
    pub background: [f32; 4],
    /// Duração total da rolagem em segundos.
    pub scroll_duration: f32,
    /// Quando `true`, desliza horizontalmente como letreiro (crawl).
    pub crawl_horizontal: bool,
    pub line_spacing: f32,
}

impl Default for CreditRollSpec {
    fn default() -> Self {
        Self {
            title: "CRÉDITOS FINAIS".into(),
            lines: "# Direção\nDiretor | Nome do Diretor\nProdução | Nome da Produção\n\n# Pós-Produção\nMontagem | Editor\nCor e Finalização | Colorista\nSom | Desenhista de Som".into(),
            font_path: String::new(),
            font_size: 5.5,
            color: [0.96, 0.96, 0.96, 1.0],
            header_color: [0.95, 0.78, 0.36, 1.0],
            background: [0.0, 0.0, 0.0, 0.0],
            scroll_duration: 10.0,
            crawl_horizontal: false,
            line_spacing: 1.35,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum TextAnim {
    #[default]
    None,
    ScrollUp,
    CrawlLeft,
    Typewriter,
    FadeInOut,
    PopIn,
    SlideUp,
    SlideLeft,
    ZoomIn,
    Glitch,
    LowerThirdBar,
}

impl TextAnim {
    pub const ALL: [TextAnim; 11] = [
        TextAnim::None,
        TextAnim::ScrollUp,
        TextAnim::CrawlLeft,
        TextAnim::Typewriter,
        TextAnim::FadeInOut,
        TextAnim::PopIn,
        TextAnim::SlideUp,
        TextAnim::SlideLeft,
        TextAnim::ZoomIn,
        TextAnim::Glitch,
        TextAnim::LowerThirdBar,
    ];
    pub fn name_in(self, lang: neoveg_common::Language) -> &'static str {
        let pt = match self {
            TextAnim::None => "Nenhuma",
            TextAnim::ScrollUp => "Rolagem (créditos)",
            TextAnim::CrawlLeft => "Letreiro (crawl)",
            TextAnim::Typewriter => "Máquina de escrever",
            TextAnim::FadeInOut => "Fade in/out",
            TextAnim::PopIn => "Entrada Pop-in",
            TextAnim::SlideUp => "Deslizar para cima",
            TextAnim::SlideLeft => "Deslizar da direita",
            TextAnim::ZoomIn => "Zoom de impacto",
            TextAnim::Glitch => "Glitch digital",
            TextAnim::LowerThirdBar => "Terço inferior animado",
        };
        neoveg_common::tr(lang, pt)
    }

    pub fn name(self) -> &'static str {
        self.name_in(neoveg_common::Language::PtBr)
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum TextAlign {
    Left,
    #[default]
    Center,
    Right,
}

/// Direção de base do parágrafo para títulos e legendas (UAX #9 + shaping árabe).
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum TextDirection {
    /// Detecta automaticamente com base no primeiro caractere forte (Unicode BiDi).
    #[default]
    Auto,
    /// Esquerda para a direita (LTR).
    Ltr,
    /// Direita para a esquerda (RTL — Árabe, Hebraico).
    Rtl,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TextSpec {
    pub text: String,
    /// Caminho de uma fonte TTF/OTF; vazio = fonte padrão embutida.
    pub font_path: String,
    /// Tamanho em % da altura do quadro.
    pub size: f32,
    pub color: [f32; 4],
    pub outline_color: [f32; 4],
    /// Espessura do contorno em % da altura.
    pub outline: f32,
    pub shadow: bool,
    pub background: [f32; 4],
    pub align: TextAlign,
    /// Posição do centro do bloco de texto (0..1).
    pub x: f32,
    pub y: f32,
    pub anim: TextAnim,
    /// Duração de referência para animações (segundos).
    pub anim_duration: f32,
    pub line_spacing: f32,
    /// Espaçamento entre caracteres (tracking/kerning manual, em fração do tamanho da fonte).
    #[serde(default)]
    pub tracking: f32,
    /// Quebra automática de linha baseada na largura da caixa.
    #[serde(default)]
    pub wrap: bool,
    /// Largura máxima para quebra automática de linha (% da largura do quadro).
    #[serde(default = "default_wrap_width")]
    pub wrap_width: f32,
    /// Direção de leitura do texto (automática, LTR ou RTL).
    #[serde(default)]
    pub direction: TextDirection,
    /// Palavra destacada (contando palavras separadas por espaço, a partir de
    /// 0): legenda animada palavra por palavra.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub highlight_word: Option<u32>,
    #[serde(default = "default_highlight_color")]
    pub highlight_color: [f32; 4],
}

fn default_wrap_width() -> f32 {
    80.0
}

impl Default for TextSpec {
    fn default() -> Self {
        TextSpec {
            text: "Texto de exemplo".into(),
            font_path: String::new(),
            size: 10.0,
            color: [1.0, 1.0, 1.0, 1.0],
            outline_color: [0.0, 0.0, 0.0, 1.0],
            outline: 0.0,
            shadow: true,
            background: [0.0, 0.0, 0.0, 0.0],
            align: TextAlign::Center,
            x: 0.5,
            y: 0.5,
            anim: TextAnim::None,
            anim_duration: 5.0,
            line_spacing: 1.2,
            tracking: 0.0,
            wrap: false,
            wrap_width: default_wrap_width(),
            direction: TextDirection::Auto,
            highlight_word: None,
            highlight_color: default_highlight_color(),
        }
    }
}

fn default_highlight_color() -> [f32; 4] {
    [1.0, 0.85, 0.1, 1.0]
}

impl GenSpec {
    pub fn label_in(&self, lang: neoveg_common::Language) -> String {
        use neoveg_common::{tr, tr_args};
        match self {
            GenSpec::SolidColor { .. } => tr(lang, "Cor sólida").into(),
            GenSpec::Gradient { radial, .. } => tr(
                lang,
                if *radial {
                    "Gradiente radial"
                } else {
                    "Gradiente linear"
                },
            )
            .into(),
            GenSpec::Checkerboard { .. } => tr(lang, "Xadrez").into(),
            GenSpec::ColorBars => tr(lang, "Barras de cor").into(),
            GenSpec::Noise { .. } => tr(lang, "Ruído").into(),
            GenSpec::TestPattern { .. } => tr(lang, "Padrão de teste").into(),
            GenSpec::NoiseTexture { .. } => tr(lang, "Textura de ruído").into(),
            GenSpec::Text(t) => {
                let first = t
                    .text
                    .lines()
                    .next()
                    .unwrap_or("")
                    .chars()
                    .take(24)
                    .collect::<String>();
                tr_args(lang, "Texto: {first}", &[("first", &first)])
            }
            GenSpec::CreditRoll(cr) => {
                let title = cr.title.trim();
                if title.is_empty() {
                    tr(lang, "Rolagem de créditos").into()
                } else {
                    let short: String = title.chars().take(24).collect();
                    tr_args(lang, "Créditos: {title}", &[("title", &short)])
                }
            }
            GenSpec::Ofx(r) => {
                if !r.label.is_empty() {
                    r.label.clone()
                } else {
                    r.plugin_id.clone()
                }
            }
            GenSpec::Shape(sh) => sh.kind.name_in(lang).into(),
            GenSpec::Counter(_) => tr(lang, "Contador / Cronômetro").into(),
            GenSpec::BroadcastBars { standard } => standard.name_in(lang).into(),
            GenSpec::ColorGradient(cg) => tr_args(
                lang,
                "Gradiente: {kind}",
                &[("kind", &cg.kind.name_in(lang))],
            ),
            GenSpec::ProNoise(pn) => pn.style.name_in(lang).into(),
        }
    }

    pub fn label(&self) -> String {
        self.label_in(neoveg_common::Language::PtBr)
    }
    pub fn is_animated(&self) -> bool {
        match self {
            GenSpec::Noise { animated, .. } | GenSpec::NoiseTexture { animated, .. } => *animated,
            GenSpec::ProNoise(pn) => pn.animated,
            GenSpec::Text(t) => t.anim != TextAnim::None,
            GenSpec::CreditRoll(_) | GenSpec::Ofx(_) | GenSpec::Counter(_) => true,
            _ => false,
        }
    }
}

// ---------------------------------------------------------------------------
// Trilhas
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub enum TrackKind {
    Video,
    Audio,
}

/// Modos de composição de trilha de vídeo (Compositing Mode).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BlendMode {
    #[default]
    SourceAlpha,
    Add,
    Subtract,
    Multiply,
    Screen,
    Overlay,
    HardLight,
    Lighten,
    Darken,
    Difference,
    /// Clarear cor (*Dodge*): ilumina o fundo pelo brilho da origem.
    Dodge,
    /// Escurecer cor (*Burn*): escurece o fundo pelo escuro da origem.
    Burn,
    /// Diferença ao quadrado (*Difference Squared*).
    DifferenceSquared,
    /// Recortar (*Cut*): a origem abre um buraco no fundo e não aparece.
    Cut,
    /// Mapa de deslocamento (*Custom › Displacement Map*): o brilho da origem
    /// desloca os pixels do fundo (claro para cima e à esquerda, cinza médio parado).
    DisplacementMap,
    /// Mapa de altura (*Custom › Height Map*): o relevo da origem refrata o fundo.
    HeightMap,
    /// Mapa de relevo (*Custom › Bump Map*): o relevo da origem ilumina o fundo
    /// com luz vinda do alto à esquerda (branco é alto).
    BumpMap,
}

impl BlendMode {
    pub const ALL: [BlendMode; 17] = [
        BlendMode::SourceAlpha,
        BlendMode::Add,
        BlendMode::Subtract,
        BlendMode::Multiply,
        BlendMode::Screen,
        BlendMode::Overlay,
        BlendMode::HardLight,
        BlendMode::Lighten,
        BlendMode::Darken,
        BlendMode::Difference,
        BlendMode::Dodge,
        BlendMode::Burn,
        BlendMode::DifferenceSquared,
        BlendMode::Cut,
        BlendMode::DisplacementMap,
        BlendMode::HeightMap,
        BlendMode::BumpMap,
    ];

    /// Modos *Custom* do VEGAS: a origem é um mapa aplicado ao fundo.
    pub fn is_map(self) -> bool {
        matches!(
            self,
            BlendMode::DisplacementMap | BlendMode::HeightMap | BlendMode::BumpMap
        )
    }
    pub fn name_in(self, lang: neoveg_common::Language) -> &'static str {
        let pt = match self {
            BlendMode::SourceAlpha => "Alfa da origem",
            BlendMode::Add => "Adicionar",
            BlendMode::Subtract => "Subtrair",
            BlendMode::Multiply => "Multiplicar (máscara)",
            BlendMode::Screen => "Tela (screen)",
            BlendMode::Overlay => "Sobrepor (overlay)",
            BlendMode::HardLight => "Luz forte",
            BlendMode::Lighten => "Clarear",
            BlendMode::Darken => "Escurecer",
            BlendMode::Difference => "Diferença",
            BlendMode::Dodge => "Subexpor cor (dodge)",
            BlendMode::Burn => "Superexpor cor (burn)",
            BlendMode::DifferenceSquared => "Diferença ao quadrado",
            BlendMode::Cut => "Recortar",
            BlendMode::DisplacementMap => "Mapa de deslocamento",
            BlendMode::HeightMap => "Mapa de altura",
            BlendMode::BumpMap => "Mapa de relevo",
        };
        neoveg_common::tr(lang, pt)
    }

    pub fn name(self) -> &'static str {
        self.name_in(neoveg_common::Language::PtBr)
    }

    pub fn id(self) -> &'static str {
        match self {
            BlendMode::SourceAlpha => "SourceAlpha",
            BlendMode::Add => "Add",
            BlendMode::Subtract => "Subtract",
            BlendMode::Multiply => "Multiply",
            BlendMode::Screen => "Screen",
            BlendMode::Overlay => "Overlay",
            BlendMode::HardLight => "HardLight",
            BlendMode::Lighten => "Lighten",
            BlendMode::Darken => "Darken",
            BlendMode::Difference => "Difference",
            BlendMode::Dodge => "Dodge",
            BlendMode::Burn => "Burn",
            BlendMode::DifferenceSquared => "DifferenceSquared",
            BlendMode::Cut => "Cut",
            BlendMode::DisplacementMap => "DisplacementMap",
            BlendMode::HeightMap => "HeightMap",
            BlendMode::BumpMap => "BumpMap",
        }
    }

    pub fn from_id(raw: &str) -> Self {
        match raw.trim() {
            "Add" => BlendMode::Add,
            "Subtract" => BlendMode::Subtract,
            "Multiply" => BlendMode::Multiply,
            "Screen" => BlendMode::Screen,
            "Overlay" => BlendMode::Overlay,
            "HardLight" => BlendMode::HardLight,
            "Lighten" => BlendMode::Lighten,
            "Darken" => BlendMode::Darken,
            "Difference" => BlendMode::Difference,
            "Dodge" => BlendMode::Dodge,
            "Burn" => BlendMode::Burn,
            "DifferenceSquared" => BlendMode::DifferenceSquared,
            "Cut" => BlendMode::Cut,
            "DisplacementMap" => BlendMode::DisplacementMap,
            "HeightMap" => BlendMode::HeightMap,
            "BumpMap" => BlendMode::BumpMap,
            _ => BlendMode::SourceAlpha,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub enum EnvKind {
    /// Volume da trilha de áudio (ganho linear 0..4, 1 = 0 dB).
    Volume,
    /// Pan da trilha de áudio (-1..1).
    Pan,
    /// Nível de composição (opacidade) da trilha de vídeo (0..1).
    Opacity,
    /// Fade para cor da trilha de vídeo (-1 = preto, 0 = nada, 1 = branco).
    FadeToColor,
    /// Velocidade de reprodução de evento de vídeo (-1.0 = -100% reverso, 0.0 = congelar, 1.0 = 100%, 3.0 = 300%).
    Velocity,
    /// Quantidade de desfoque de movimento na trilha do barramento de vídeo (0..1).
    MotionBlur,
}

impl EnvKind {
    pub fn name_in(self, lang: neoveg_common::Language) -> &'static str {
        let pt = match self {
            EnvKind::Volume => "Volume",
            EnvKind::Pan => "Pan",
            EnvKind::Opacity => "Nível de composição",
            EnvKind::FadeToColor => "Fade para cor",
            EnvKind::Velocity => "Velocidade",
            EnvKind::MotionBlur => "Desfoque de movimento",
        };
        neoveg_common::tr(lang, pt)
    }

    pub fn name(self) -> &'static str {
        self.name_in(neoveg_common::Language::PtBr)
    }
    pub fn range(self) -> (f32, f32) {
        match self {
            EnvKind::Volume => (0.0, 4.0),
            EnvKind::Pan => (-1.0, 1.0),
            EnvKind::Opacity => (0.0, 1.0),
            EnvKind::FadeToColor => (-1.0, 1.0),
            EnvKind::Velocity => (-1.0, 3.0),
            EnvKind::MotionBlur => (0.0, 1.0),
        }
    }
    pub fn default_value(self) -> f32 {
        match self {
            EnvKind::Volume | EnvKind::Opacity | EnvKind::Velocity => 1.0,
            _ => 0.0,
        }
    }
    /// Converte valor -> posição vertical normalizada (0 = base, 1 = topo).
    pub fn to_norm(self, v: f32) -> f32 {
        match self {
            EnvKind::Volume => {
                // escala em dB: -60 dB..+12 dB
                let db = lin_to_db(v).clamp(-60.0, 12.0);
                if v <= 0.0 {
                    0.0
                } else {
                    (db + 60.0) / 72.0
                }
            }
            _ => {
                let (a, b) = self.range();
                (v - a) / (b - a)
            }
        }
    }
    pub fn value_from_norm(self, n: f32) -> f32 {
        let n = n.clamp(0.0, 1.0);
        match self {
            EnvKind::Volume => {
                if n <= 0.001 {
                    0.0
                } else {
                    db_to_lin(n * 72.0 - 60.0)
                }
            }
            _ => {
                let (a, b) = self.range();
                a + (b - a) * n
            }
        }
    }
    pub fn format(self, v: f32) -> String {
        match self {
            EnvKind::Volume => {
                if v <= 0.0 {
                    "-inf dB".into()
                } else {
                    format!("{:+.1} dB", lin_to_db(v))
                }
            }
            EnvKind::Pan => {
                if v.abs() < 0.005 {
                    "Centro".into()
                } else if v < 0.0 {
                    format!("{:.0}% E", -v * 100.0)
                } else {
                    format!("{:.0}% D", v * 100.0)
                }
            }
            EnvKind::Opacity => format!("{:.0}%", v * 100.0),
            EnvKind::FadeToColor => {
                if v < 0.0 {
                    format!("{:.0}% preto", -v * 100.0)
                } else {
                    format!("{:.0}% branco", v * 100.0)
                }
            }
            EnvKind::Velocity => format!("{:.0}%", v * 100.0),
            EnvKind::MotionBlur => format!("{:.0}%", v * 100.0),
        }
    }
}

fn is_one_f32(v: &f32) -> bool {
    (*v - 1.0).abs() <= f32::EPSILON
}

fn is_zero_f32_env(v: &f32) -> bool {
    v.abs() <= f32::EPSILON
}

fn is_default_curve(c: &Curve) -> bool {
    *c == Curve::Linear
}

/// Move juntos os pontos `sel` de um envelope (índices em ordem crescente),
/// partindo das posições originais `orig` (mesma ordem): `dt` no tempo e `dn`
/// na altura normalizada (0 = base, 1 = topo), como o arraste da timeline.
/// O tempo para antes de encostar nos pontos vizinhos não selecionados (com
/// folga `gap`) e não passa de zero; cada valor fica na faixa do envelope.
pub fn move_env_points(
    points: &mut [EnvPoint],
    kind: EnvKind,
    sel: &[usize],
    orig: &[(Ticks, f32)],
    dt: Ticks,
    dn: f32,
    gap: Ticks,
) {
    if sel.len() != orig.len() || sel.is_empty() {
        return;
    }
    let selected = |i: usize| sel.binary_search(&i).is_ok();
    let (mut lo, mut hi) = (Ticks::MIN_NEGATIVE, Ticks::MAX);
    for (&i, &(t, _)) in sel.iter().zip(orig) {
        // vizinho não selecionado mais próximo de cada lado
        let prev = (0..i)
            .rev()
            .find(|&j| !selected(j))
            .and_then(|j| points.get(j));
        let next = (i + 1..points.len())
            .find(|&j| !selected(j))
            .and_then(|j| points.get(j));
        let min_t = prev.map_or(Ticks::ZERO, |p| p.t + gap);
        let max_t = next.map_or(Ticks::MAX, |p| p.t - gap);
        lo = lo.max(min_t - t);
        hi = hi.min(max_t - t);
    }
    let dt = if lo > hi {
        Ticks::ZERO
    } else {
        dt.clamp_safe(lo, hi)
    };
    let dn = if dn.is_finite() { dn } else { 0.0 };
    for (&i, &(t, v)) in sel.iter().zip(orig) {
        if let Some(p) = points.get_mut(i) {
            p.t = (t + dt).max(Ticks::ZERO);
            p.v = kind.value_from_norm(kind.to_norm(v) + dn);
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EnvPoint {
    /// Tempo absoluto na timeline (em ticks).
    pub t: Ticks,
    pub v: f32,
    #[serde(default)]
    pub curve: Curve,
    /// Suavização (0.0..=1.0) da interpolação a partir deste ponto (tangentes suaves / Hermite).
    #[serde(default, skip_serializing_if = "is_zero_f32_env")]
    pub smoothness: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Envelope {
    pub kind: EnvKind,
    pub points: Vec<EnvPoint>,
    #[serde(default = "yes")]
    pub visible: bool,
}

fn yes() -> bool {
    true
}

impl Envelope {
    pub fn new(kind: EnvKind) -> Self {
        Envelope {
            kind,
            points: vec![EnvPoint {
                t: Ticks::ZERO,
                v: kind.default_value(),
                curve: Curve::Linear,
                smoothness: 0.0,
            }],
            visible: true,
        }
    }
    pub fn eval(&self, t: Ticks) -> f32 {
        let p = &self.points;
        if p.is_empty() {
            return self.kind.default_value();
        }
        if t <= p[0].t {
            return p[0].v;
        }
        let (lo, hi) = self.kind.range();
        for i in 0..p.len().saturating_sub(1) {
            let a = &p[i];
            let b = &p[i + 1];
            if t >= a.t && t < b.t {
                let x = Ticks::lerp_factor(t, a.t, b.t);
                let y = a.curve.shape(x);
                let base = a.v + (b.v - a.v) * y;
                let sm = if a.smoothness.is_finite() {
                    a.smoothness.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                if sm > 0.0 && a.curve != Curve::Hold {
                    let prev_v = if i > 0 { p[i - 1].v } else { a.v };
                    let next_v = p.get(i + 2).map(|q| q.v).unwrap_or(b.v);
                    let m0 = 0.5 * (b.v - prev_v);
                    let m1 = 0.5 * (next_v - a.v);
                    let u = y;
                    let u2 = u * u;
                    let u3 = u2 * u;
                    let h00 = 2.0 * u3 - 3.0 * u2 + 1.0;
                    let h10 = u3 - 2.0 * u2 + u;
                    let h01 = -2.0 * u3 + 3.0 * u2;
                    let h11 = u3 - u2;
                    let hermite = (h00 * a.v + h10 * m0 + h01 * b.v + h11 * m1).clamp(lo, hi);
                    return base + (hermite - base) * sm;
                }
                return base;
            }
        }
        p.last().map(|x| x.v).unwrap_or(self.kind.default_value())
    }
    pub fn sort(&mut self) {
        self.points.sort_by_key(|p| p.t);
    }

    /// Índice do ponto inicial do segmento que contém `t` (para editar a curva do segmento).
    pub fn segment_index_at(&self, t: Ticks) -> Option<usize> {
        if self.points.is_empty() {
            return None;
        }
        if self.points.len() == 1 || t <= self.points[0].t {
            return Some(0);
        }
        for i in 0..self.points.len().saturating_sub(1) {
            if t >= self.points[i].t && t < self.points[i + 1].t {
                return Some(i);
            }
        }
        Some(self.points.len().saturating_sub(1))
    }

    /// Aplica uma curva (e opcionalmente suavização) a todos os pontos do envelope.
    pub fn set_all_curves(&mut self, curve: Curve, smoothness: Option<f32>) {
        let sm = smoothness.map(|s| {
            if s.is_finite() {
                s.clamp(0.0, 1.0)
            } else {
                0.0
            }
        });
        for p in &mut self.points {
            p.curve = curve;
            if let Some(s) = sm {
                p.smoothness = s;
            }
        }
    }

    pub fn set_point(&mut self, t: Ticks, v: f32, tol: Ticks) {
        let (lo, hi) = self.kind.range();
        let v = if v.is_finite() {
            crate::util::clampf(v, lo, hi)
        } else {
            self.kind.default_value()
        };
        let t = t.clamp_safe(Ticks::ZERO, Ticks::MAX);
        if let Some(p) = self.points.iter_mut().find(|p| p.t.abs_diff(t) <= tol) {
            p.v = v;
        } else {
            self.points.push(EnvPoint {
                t,
                v,
                curve: Curve::Linear,
                smoothness: 0.0,
            });
            self.sort();
        }
    }
}

/// Track Motion (movimento 2D da trilha inteira).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct MotionKey {
    /// Deslocamento do centro em fração da largura/altura do quadro.
    pub x: f32,
    pub y: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    /// Rotação em graus (em torno do eixo Z, a única do modo 2D).
    pub rot: f32,
    /// Modo 3D (*Alfa da origem 3D*, manual do VEGAS Pro 21, pp. 748–756):
    /// deslocamento em Z em fração da largura do quadro (positivo = mais
    /// perto de quem assiste). Ignorado no modo 2D.
    #[serde(default)]
    pub z: f32,
    /// Modo 3D: rotação em torno dos eixos X e Y, em graus.
    #[serde(default)]
    pub rot_x: f32,
    #[serde(default)]
    pub rot_y: f32,
    /// Deslocamento do eixo de rotação (pivô / ponto de ancoragem) em fração do quadro.
    #[serde(default)]
    pub pivot_x: f32,
    #[serde(default)]
    pub pivot_y: f32,
    #[serde(default)]
    pub pivot_z: f32,
    /// Orientação 3D separada da rotação (manual VEGAS Pro 21, p. 752), em graus.
    #[serde(default)]
    pub orient_x: f32,
    #[serde(default)]
    pub orient_y: f32,
    #[serde(default)]
    pub orient_z: f32,
}

impl Default for MotionKey {
    fn default() -> Self {
        MotionKey {
            x: 0.0,
            y: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            rot: 0.0,
            z: 0.0,
            rot_x: 0.0,
            rot_y: 0.0,
            pivot_x: 0.0,
            pivot_y: 0.0,
            pivot_z: 0.0,
            orient_x: 0.0,
            orient_y: 0.0,
            orient_z: 0.0,
        }
    }
}

impl Lerp for MotionKey {
    fn lerp(&self, o: &Self, t: f32) -> Self {
        MotionKey {
            x: self.x.lerp(&o.x, t),
            y: self.y.lerp(&o.y, t),
            scale_x: self.scale_x.lerp(&o.scale_x, t),
            scale_y: self.scale_y.lerp(&o.scale_y, t),
            rot: self.rot.lerp(&o.rot, t),
            z: self.z.lerp(&o.z, t),
            rot_x: self.rot_x.lerp(&o.rot_x, t),
            rot_y: self.rot_y.lerp(&o.rot_y, t),
            pivot_x: self.pivot_x.lerp(&o.pivot_x, t),
            pivot_y: self.pivot_y.lerp(&o.pivot_y, t),
            pivot_z: self.pivot_z.lerp(&o.pivot_z, t),
            orient_x: self.orient_x.lerp(&o.orient_x, t),
            orient_y: self.orient_y.lerp(&o.orient_y, t),
            orient_z: self.orient_z.lerp(&o.orient_z, t),
        }
    }
}

/// Parâmetros de *Sombra 2D* ou *Brilho 2D* do Movimento da Trilha (VEGAS Pro p. 412).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShadowGlowKey {
    /// Deslocamento em fração da largura/altura do quadro.
    #[serde(default)]
    pub offset_x: f32,
    #[serde(default)]
    pub offset_y: f32,
    /// Desfoque normalizado (`0.0..=1.0`).
    #[serde(default = "default_sg_blur")]
    pub blur: f32,
    /// Intensidade (`0.0..=1.0`).
    #[serde(default = "default_sg_intensity")]
    pub intensity: f32,
    /// Cor RGBA normalizada (`0.0..=1.0`).
    #[serde(default = "default_shadow_color")]
    pub color: [f32; 4],
}

fn default_sg_blur() -> f32 {
    0.25
}

fn default_sg_intensity() -> f32 {
    0.65
}

fn default_shadow_color() -> [f32; 4] {
    [0.0, 0.0, 0.0, 1.0]
}

impl ShadowGlowKey {
    pub fn default_shadow() -> Self {
        Self {
            offset_x: 0.015,
            offset_y: 0.02,
            blur: 0.25,
            intensity: 0.65,
            color: [0.0, 0.0, 0.0, 1.0],
        }
    }

    pub fn default_glow() -> Self {
        Self {
            offset_x: 0.0,
            offset_y: 0.0,
            blur: 0.35,
            intensity: 0.70,
            color: [1.0, 0.92, 0.65, 1.0],
        }
    }
}

impl Default for ShadowGlowKey {
    fn default() -> Self {
        Self::default_shadow()
    }
}

impl Lerp for ShadowGlowKey {
    fn lerp(&self, o: &Self, t: f32) -> Self {
        Self {
            offset_x: self.offset_x.lerp(&o.offset_x, t),
            offset_y: self.offset_y.lerp(&o.offset_y, t),
            blur: self.blur.lerp(&o.blur, t),
            intensity: self.intensity.lerp(&o.intensity, t),
            color: [
                self.color[0].lerp(&o.color[0], t),
                self.color[1].lerp(&o.color[1], t),
                self.color[2].lerp(&o.color[2], t),
                self.color[3].lerp(&o.color[3], t),
            ],
        }
    }
}

/// Profundidade máxima permitida na hierarquia de pastas e trilhas pai/filho (§0.5).
pub const MAX_TRACK_DEPTH: usize = 16;

/// Modo de máscara em composição Pai/Filho (VEGAS Pro p. 740).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum TrackMaskMode {
    #[default]
    None,
    /// Usa luminância × alfa da trilha como máscara sobre a composição.
    MultiplyMask,
    /// Inverte a máscara de luminância (`1 - luma * alpha`).
    InvertedMultiplyMask,
    /// Usa exclusivamente o canal alfa da trilha como máscara.
    AlphaMask,
    /// Inverte a máscara de canal alfa (`1 - alpha`).
    InvertedAlphaMask,
}

impl TrackMaskMode {
    pub const ALL: [TrackMaskMode; 5] = [
        TrackMaskMode::None,
        TrackMaskMode::MultiplyMask,
        TrackMaskMode::InvertedMultiplyMask,
        TrackMaskMode::AlphaMask,
        TrackMaskMode::InvertedAlphaMask,
    ];

    pub fn label(self) -> &'static str {
        match self {
            TrackMaskMode::None => "Normal (sem máscara)",
            TrackMaskMode::MultiplyMask => "Máscara por luminância",
            TrackMaskMode::InvertedMultiplyMask => "Máscara por luminância invertida",
            TrackMaskMode::AlphaMask => "Máscara por alfa",
            TrackMaskMode::InvertedAlphaMask => "Máscara por alfa invertido",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Track {
    pub id: Id,
    pub name: String,
    pub kind: TrackKind,
    pub events: Vec<Event>,
    #[serde(default)]
    pub mute: bool,
    #[serde(default)]
    pub solo: bool,
    #[serde(default)]
    pub locked: bool,
    #[serde(default = "default_track_height")]
    pub height: f32,
    /// Áudio: volume em dB.
    #[serde(default)]
    pub volume_db: f32,
    /// Áudio: pan -1..1 (modo estéreo).
    #[serde(default)]
    pub pan: f32,
    /// Áudio: modo de panorâmica por trilha (`None` herda `ProjectSettings::pan_mode`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pan_mode: Option<AudioPanMode>,
    /// Áudio: posição no *Surround Panner* (modo 5.1; substitui `pan`).
    #[serde(default)]
    pub surround: SurroundPan,
    /// Vídeo: nível de composição 0..1.
    #[serde(default = "one")]
    pub opacity: f32,
    #[serde(default)]
    pub blend: BlendMode,
    #[serde(default)]
    pub motion: Keyframes<MotionKey>,
    #[serde(default)]
    pub fx: Vec<FxInstance>,
    /// Curva padrão de suavização para novos pontos de envelope desta trilha (áudio e vídeo).
    #[serde(default, skip_serializing_if = "is_default_curve")]
    pub default_env_curve: Curve,
    /// Intensidade padrão de suavização (0.0..=1.0) para novos pontos de envelope desta trilha.
    #[serde(default, skip_serializing_if = "is_zero_f32_env")]
    pub default_env_smoothness: f32,
    #[serde(default)]
    pub envelopes: Vec<Envelope>,
    #[serde(default)]
    pub color: [u8; 3],
    /// Barramento auxiliar de destino (`None` = Master Bus). Apenas trilhas de áudio.
    #[serde(default)]
    pub output_bus: Option<Id>,
    /// Envios auxiliares para barramentos de áudio (`sends`).
    #[serde(default)]
    pub sends: Vec<AudioSend>,
    /// Vídeo: trilha de ajuste (*Adjustment Track*). Não desenha eventos; aplica
    /// os FX da trilha sobre a composição das trilhas abaixo dela, com a
    /// intensidade dada por opacidade × envelope de opacidade. Ignorado em áudio.
    #[serde(default)]
    pub adjustment: bool,
    /// Áudio: faixa armada para gravação ao vivo (`Rec`).
    #[serde(default)]
    pub record_armed: bool,
    /// Áudio: monitoração de entrada durante gravação/espera.
    #[serde(default)]
    pub input_monitor: bool,
    /// Pasta de trilhas (Track Group) recolhível sem eventos próprios.
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_folder: bool,
    /// Pasta recolhida na timeline (oculta visualmente as trilhas filhas).
    #[serde(default, skip_serializing_if = "is_false")]
    pub collapsed: bool,
    /// Trilha pai (pasta de grupo ou composição Pai/Filho em vídeo).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_track_id: Option<Id>,
    /// Modo de máscara da trilha na composição Pai/Filho.
    #[serde(default)]
    pub mask_mode: TrackMaskMode,
    /// Movimento 2D/3D do grupo Pai/Filho (Parent Track Motion, p. 740).
    #[serde(default)]
    pub parent_motion: Keyframes<MotionKey>,
    /// Composição *Alfa da origem 3D* do movimento da trilha (pp. 748–756):
    /// a camada vira um plano no espaço, com Z e rotação em X/Y.
    #[serde(default)]
    pub motion_3d: bool,
    /// Composição 3D para o movimento do grupo Pai/Filho (Parent Motion 3D).
    #[serde(default, skip_serializing_if = "is_false")]
    pub parent_motion_3d: bool,
    /// Sombra 2D da trilha habilitada no Movimento da Trilha.
    #[serde(default, skip_serializing_if = "is_false")]
    pub shadow_2d_enabled: bool,
    /// Quadros-chave de Sombra 2D da trilha.
    #[serde(default)]
    pub shadow_2d: Keyframes<ShadowGlowKey>,
    /// Brilho 2D da trilha habilitado no Movimento da Trilha.
    #[serde(default, skip_serializing_if = "is_false")]
    pub glow_2d_enabled: bool,
    /// Quadros-chave de Brilho 2D da trilha.
    #[serde(default = "default_glow_keyframes")]
    pub glow_2d: Keyframes<ShadowGlowKey>,
    /// Trilha marcada como multicâmera (angles em takes).
    #[serde(default, skip_serializing_if = "is_false")]
    pub multicam: bool,
    /// Modo de automação dos envelopes da faixa (Desligado / Ler / Touch / Latch, p. 1008).
    #[serde(default)]
    pub automation_mode: AutomationMode,
    /// Áudio: inverte a polaridade (fase 180°) do sinal da trilha (Console de Mixagem, p. 63).
    #[serde(default, skip_serializing_if = "is_false")]
    pub invert_phase: bool,
    /// Barramento de entrada de onde a trilha grava (`None` = a entrada do
    /// sistema sem processamento).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_bus: Option<Id>,
}

fn default_glow_keyframes() -> Keyframes<ShadowGlowKey> {
    Keyframes {
        keys: vec![Keyframe {
            t: Ticks::ZERO,
            value: ShadowGlowKey::default_glow(),
            curve: Curve::Smooth,
            ease: None,
        }],
    }
}

/// Modo de automação de envelopes por trilha ou barramento (manual VEGAS Pro 21, p. 1008).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum AutomationMode {
    /// Ignora os envelopes durante a reprodução/mixagem.
    Off,
    /// Apenas lê a curva de automação existente (padrão).
    #[default]
    Read,
    /// Grava pontos ao arrastar durante a reprodução e retorna ao liberar.
    Touch,
    /// Grava pontos e mantém o último valor enquanto a reprodução continua.
    Latch,
}

impl AutomationMode {
    pub const ALL: [AutomationMode; 4] = [
        AutomationMode::Off,
        AutomationMode::Read,
        AutomationMode::Touch,
        AutomationMode::Latch,
    ];

    pub fn label(self) -> &'static str {
        match self {
            AutomationMode::Off => "Automação desligada (Off)",
            AutomationMode::Read => "Automação: Ler (Read)",
            AutomationMode::Touch => "Automação: Touch (Gravar ao tocar)",
            AutomationMode::Latch => "Automação: Latch (Gravar e reter)",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            AutomationMode::Off => "Off",
            AutomationMode::Read => "Read",
            AutomationMode::Touch => "Touch",
            AutomationMode::Latch => "Latch",
        }
    }

    pub fn is_write(self) -> bool {
        matches!(self, AutomationMode::Touch | AutomationMode::Latch)
    }
}

/// Máximo de barramentos auxiliares de áudio (Bus A..Bus Z + Master, AGENTS.md §3.2).
pub const MAX_AUDIO_BUSES: usize = 26;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct AudioSend {
    pub bus_id: Id,
    #[serde(default)]
    pub level_db: f32,
    #[serde(default)]
    pub pre_fader: bool,
    #[serde(default)]
    pub mute: bool,
}

/// Máximo de barramentos de entrada num projeto (entrada hostil, §0.4).
pub const MAX_INPUT_BUSES: usize = 16;

/// Barramento de entrada (*Input Bus*, VEGAS Pro): a entrada de áudio do
/// sistema passa pela cadeia de efeitos, pelo volume e pela fase dele antes
/// de ser gravada nas trilhas que o usam como entrada (`Track::input_bus`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InputBus {
    pub id: Id,
    pub name: String,
    #[serde(default)]
    pub volume_db: f32,
    #[serde(default)]
    pub mute: bool,
    #[serde(default)]
    pub invert_phase: bool,
    #[serde(default)]
    pub fx: Vec<FxInstance>,
}

impl InputBus {
    pub fn new(name: &str) -> Self {
        InputBus {
            id: new_id(),
            name: name.into(),
            volume_db: 0.0,
            mute: false,
            invert_phase: false,
            fx: vec![],
        }
    }

    /// O take gravado por este barramento sai igual ao que entrou (sem
    /// efeitos, ganho, fase ou mudo): não precisa passar pelo mixer.
    pub fn is_transparent(&self) -> bool {
        !self.mute
            && !self.invert_phase
            && self.volume_db.abs() < 1e-6
            && self.fx.iter().all(|f| !f.enabled)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AudioBus {
    pub id: Id,
    pub name: String,
    #[serde(default)]
    pub mute: bool,
    #[serde(default)]
    pub solo: bool,
    #[serde(default)]
    pub volume_db: f32,
    #[serde(default)]
    pub pan: f32,
    /// Modo de panorâmica do barramento (`None` herda `ProjectSettings::pan_mode`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pan_mode: Option<AudioPanMode>,
    #[serde(default)]
    pub surround: SurroundPan,
    /// Saída do barramento (`None` = Master Bus, `Some(id)` = outro barramento acíclico).
    #[serde(default)]
    pub output_bus: Option<Id>,
    #[serde(default)]
    pub fx: Vec<FxInstance>,
    /// Curva padrão de suavização para novos pontos de envelope desta trilha (áudio e vídeo).
    #[serde(default, skip_serializing_if = "is_default_curve")]
    pub default_env_curve: Curve,
    /// Intensidade padrão de suavização (0.0..=1.0) para novos pontos de envelope desta trilha.
    #[serde(default, skip_serializing_if = "is_zero_f32_env")]
    pub default_env_smoothness: f32,
    #[serde(default)]
    pub envelopes: Vec<Envelope>,
    #[serde(default)]
    pub automation_mode: AutomationMode,
    /// Inverte a polaridade (fase 180°) do sinal do barramento (Console de Mixagem, p. 63).
    #[serde(default, skip_serializing_if = "is_false")]
    pub invert_phase: bool,
    /// Canal de FX atribuível (*Assignable FX*) em vez de barramento comum:
    /// muda o nome, o rótulo no console e o filtro; o roteamento é o mesmo.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub assignable_fx: bool,
}

impl AudioBus {
    pub fn new(name: &str) -> Self {
        AudioBus {
            id: new_id(),
            name: name.into(),
            mute: false,
            solo: false,
            volume_db: 0.0,
            pan: 0.0,
            pan_mode: None,
            surround: SurroundPan::default(),
            output_bus: None,
            fx: vec![],
            default_env_curve: Curve::Linear,
            default_env_smoothness: 0.0,
            envelopes: vec![],
            automation_mode: AutomationMode::Read,
            invert_phase: false,
            assignable_fx: false,
        }
    }

    pub fn envelope(&self, kind: EnvKind) -> Option<&Envelope> {
        self.envelopes.iter().find(|e| e.kind == kind)
    }

    pub fn active_envelope(&self, kind: EnvKind) -> Option<&Envelope> {
        (self.automation_mode != AutomationMode::Off)
            .then(|| self.envelope(kind))
            .flatten()
    }

    pub fn is_audible(&self, any_bus_solo: bool) -> bool {
        !self.mute && (!any_bus_solo || self.solo)
    }
}

fn default_track_height() -> f32 {
    72.0
}
fn one() -> f32 {
    1.0
}

/// Paleta padrão das cores de trilha (a aba Exibição pode trocar cada uma na tela).
pub const TRACK_COLORS: [[u8; 3]; 8] = [
    [86, 132, 214],
    [214, 120, 86],
    [96, 186, 120],
    [200, 170, 70],
    [170, 100, 200],
    [70, 180, 190],
    [210, 90, 140],
    [140, 150, 160],
];

impl Track {
    /// Modo de composição da camada da trilha no tempo `t`: o do evento ativo
    /// que tiver um próprio (numa transição, o que entra, de início mais
    /// tardio), senão o da trilha.
    pub fn blend_at(&self, t: Ticks) -> BlendMode {
        self.events
            .iter()
            .filter(|e| !e.mute && e.start <= t && t < e.end())
            .max_by_key(|e| e.start)
            .and_then(|e| e.blend)
            .unwrap_or(self.blend)
    }

    pub fn new(kind: TrackKind, name: &str) -> Self {
        let id = new_id();
        Track {
            id,
            name: name.into(),
            kind,
            events: vec![],
            mute: false,
            solo: false,
            locked: false,
            height: default_track_height(),
            volume_db: 0.0,
            pan: 0.0,
            pan_mode: None,
            surround: SurroundPan::default(),
            opacity: 1.0,
            blend: BlendMode::SourceAlpha,
            motion: Keyframes::default(),
            fx: vec![],
            default_env_curve: Curve::Linear,
            default_env_smoothness: 0.0,
            envelopes: vec![],
            color: TRACK_COLORS[(id as usize) % TRACK_COLORS.len()],
            output_bus: None,
            sends: vec![],
            adjustment: false,
            record_armed: false,
            input_monitor: false,
            is_folder: false,
            collapsed: false,
            parent_track_id: None,
            mask_mode: TrackMaskMode::None,
            parent_motion: Keyframes::default(),
            motion_3d: false,
            parent_motion_3d: false,
            shadow_2d_enabled: false,
            shadow_2d: Keyframes::default(),
            glow_2d_enabled: false,
            glow_2d: default_glow_keyframes(),
            multicam: false,
            automation_mode: AutomationMode::Read,
            invert_phase: false,
            input_bus: None,
        }
    }

    /// Verdadeiro para pasta/grupo de trilhas.
    pub fn is_folder_track(&self) -> bool {
        self.is_folder
    }

    /// Verdadeiro para trilha de vídeo marcada como trilha de ajuste.
    pub fn is_adjustment(&self) -> bool {
        self.kind == TrackKind::Video && self.adjustment && !self.is_folder
    }

    /// Verdadeiro se a trilha pode receber eventos do tipo `kind`. Trilhas de
    /// ajuste ou pastas não recebem eventos: o compositor os ignoraria.
    pub fn accepts(&self, kind: TrackKind) -> bool {
        self.kind == kind && !self.is_adjustment() && !self.is_folder
    }

    pub fn envelope(&self, kind: EnvKind) -> Option<&Envelope> {
        self.envelopes.iter().find(|e| e.kind == kind)
    }

    pub fn active_envelope(&self, kind: EnvKind) -> Option<&Envelope> {
        (self.automation_mode != AutomationMode::Off)
            .then(|| self.envelope(kind))
            .flatten()
    }

    pub fn env_value(&self, kind: EnvKind, t: Ticks) -> f32 {
        self.active_envelope(kind)
            .map(|e| e.eval(t))
            .unwrap_or(kind.default_value())
    }

    pub fn is_audible(&self, any_solo: bool) -> bool {
        !self.mute && (!any_solo || self.solo)
    }
}

// ---------------------------------------------------------------------------
// Eventos
// ---------------------------------------------------------------------------

/// Pan/Crop de evento de vídeo: retângulo de enquadramento sobre a imagem.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct PanCropKey {
    /// Centro do enquadramento, em fração do quadro (0.5,0.5 = centro).
    pub cx: f32,
    pub cy: f32,
    /// Tamanho do enquadramento relativo ao quadro (1 = quadro inteiro,
    /// 0.5 = zoom 2x).
    pub size: f32,
    /// Rotação em graus.
    pub rot: f32,
    /// Altura do enquadramento em relação à que teria com a proporção do
    /// quadro (1 = mesma proporção do quadro; 2 = o dobro da altura). Permite
    /// largura e altura independentes com *Travar proporção* desligado
    /// (manual do VEGAS Pro 21, p. 250).
    #[serde(default = "one")]
    pub ratio: f32,
    /// Espelhamento horizontal/vertical do enquadramento (menu de contexto
    /// da área de trabalho do Pan/Crop, p. 251).
    #[serde(default)]
    pub flip_h: bool,
    #[serde(default)]
    pub flip_v: bool,
    /// Suavidade da interpolação espacial/temporal (`0.0..=100.0`, manual VEGAS Pro 21, p. 253).
    #[serde(default)]
    pub smoothness: f32,
}

impl Default for PanCropKey {
    fn default() -> Self {
        PanCropKey {
            cx: 0.5,
            cy: 0.5,
            size: 1.0,
            rot: 0.0,
            ratio: 1.0,
            flip_h: false,
            flip_v: false,
            smoothness: 0.0,
        }
    }
}

impl PanCropKey {
    /// Proporção usável: finita e dentro de um limite que não zera a altura.
    pub fn ratio_safe(&self) -> f32 {
        if self.ratio.is_finite() {
            self.ratio.clamp(0.01, 100.0)
        } else {
            1.0
        }
    }

    pub fn smoothness_safe(&self) -> f32 {
        if self.smoothness.is_finite() {
            self.smoothness.clamp(0.0, 100.0)
        } else {
            0.0
        }
    }
}

/// Avalia `Keyframes<PanCropKey>` aplicando a suavidade (*Smoothness*) configurada
/// em cada quadro-chave (`0..100` mistura interpolação suave cúbica/Hermite sobre a curva).
pub fn eval_pan_crop_smooth(kf: &Keyframes<PanCropKey>, t: Ticks) -> PanCropKey {
    if kf.keys.is_empty() {
        return PanCropKey::default();
    }
    if kf.keys.len() == 1 || t <= kf.keys[0].t {
        return kf.keys[0].value.clone();
    }
    if let Some(last) = kf.keys.last() {
        if t >= last.t {
            return last.value.clone();
        }
    }
    let ease_keys = if kf.has_ease() {
        kf.ease_keys()
    } else {
        Vec::new()
    };
    for i in 0..kf.keys.len() - 1 {
        let a = &kf.keys[i];
        let b = &kf.keys[i + 1];
        if t >= a.t && t <= b.t {
            let lin = t.fraction_in(a.t, b.t);
            // Bézier temporal: as alças substituem a curva e a suavidade
            if a.curve != Curve::Hold {
                if let Some((out, inn)) = neoveg_common::ease::segment_sides(&ease_keys, i) {
                    let u = neoveg_common::ease::bezier_progress(out, inn, lin).clamp(0.0, 1.0);
                    return a.value.lerp(&b.value, u);
                }
            }
            let mut u = a.curve.shape(lin);
            let sm = (a.value.smoothness_safe() * 0.01).clamp(0.0, 1.0);
            if sm > 0.0 && a.curve != Curve::Hold {
                let hermite = u * u * (3.0 - 2.0 * u);
                let quintic = u * u * u * (u * (u * 6.0 - 15.0) + 10.0);
                let target = hermite * (1.0 - sm) + quintic * sm;
                u = u + (target - u) * sm;
            }
            return a.value.lerp(&b.value, u);
        }
    }
    kf.eval(t)
}

impl Lerp for PanCropKey {
    fn lerp(&self, o: &Self, t: f32) -> Self {
        // espelhamento não se interpola: vale o do quadro-chave anterior
        let (flip_h, flip_v) = if t < 1.0 {
            (self.flip_h, self.flip_v)
        } else {
            (o.flip_h, o.flip_v)
        };
        PanCropKey {
            cx: self.cx.lerp(&o.cx, t),
            cy: self.cy.lerp(&o.cy, t),
            size: self.size.lerp(&o.size, t),
            rot: self.rot.lerp(&o.rot, t),
            ratio: self.ratio.lerp(&o.ratio, t),
            flip_h,
            flip_v,
            smoothness: self.smoothness.lerp(&o.smoothness, t),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TransitionKind {
    #[default]
    Dissolve,
    FadeThroughBlack,
    WipeLeft,
    WipeRight,
    WipeUp,
    WipeDown,
    PushLeft,
    PushRight,
    SlideOver,
    IrisOpen,
    IrisClose,
    ClockWipe,
    BarnDoor,
    Zoom,
    Blinds,
    Checker,
    WarpFlow,
    StarWipe,
    DiagonalWipe,
    GradientWipe,
    SplitHorizontal,
    VenetianBlinds,
    Spiral,
    Portals,
    RandomDissolve,
    Cascade,
    PushUp,
    PushDown,
    Squeeze,
    Swap,
    FlashWhite,
    FlyIn,
    PagePeel,
    Blinds3D,
    Cascade3D,
    Shuffle3D,
    PageLoop,
    PageRoll,
    CrossEffect,
    AdditiveDissolve,
    NonAdditiveDissolve,
    FlashBlack,
    FadeThroughWhite,
    LinearWipe,
    BarnDoorVertical,
    SplitVertical,
    WhipPanLeft,
    WhipPanRight,
    ZoomBlur,
    PixelateDissolve,
}

impl TransitionKind {
    pub const ALL: [TransitionKind; 50] = [
        TransitionKind::Dissolve,
        TransitionKind::FadeThroughBlack,
        TransitionKind::WipeLeft,
        TransitionKind::WipeRight,
        TransitionKind::WipeUp,
        TransitionKind::WipeDown,
        TransitionKind::PushLeft,
        TransitionKind::PushRight,
        TransitionKind::SlideOver,
        TransitionKind::IrisOpen,
        TransitionKind::IrisClose,
        TransitionKind::ClockWipe,
        TransitionKind::BarnDoor,
        TransitionKind::Zoom,
        TransitionKind::Blinds,
        TransitionKind::Checker,
        TransitionKind::WarpFlow,
        TransitionKind::StarWipe,
        TransitionKind::DiagonalWipe,
        TransitionKind::GradientWipe,
        TransitionKind::SplitHorizontal,
        TransitionKind::VenetianBlinds,
        TransitionKind::Spiral,
        TransitionKind::Portals,
        TransitionKind::RandomDissolve,
        TransitionKind::Cascade,
        TransitionKind::PushUp,
        TransitionKind::PushDown,
        TransitionKind::Squeeze,
        TransitionKind::Swap,
        TransitionKind::FlashWhite,
        TransitionKind::FlyIn,
        TransitionKind::PagePeel,
        TransitionKind::Blinds3D,
        TransitionKind::Cascade3D,
        TransitionKind::Shuffle3D,
        TransitionKind::PageLoop,
        TransitionKind::PageRoll,
        TransitionKind::CrossEffect,
        TransitionKind::AdditiveDissolve,
        TransitionKind::NonAdditiveDissolve,
        TransitionKind::FlashBlack,
        TransitionKind::FadeThroughWhite,
        TransitionKind::LinearWipe,
        TransitionKind::BarnDoorVertical,
        TransitionKind::SplitVertical,
        TransitionKind::WhipPanLeft,
        TransitionKind::WhipPanRight,
        TransitionKind::ZoomBlur,
        TransitionKind::PixelateDissolve,
    ];
    pub fn name_in(self, lang: neoveg_common::Language) -> &'static str {
        let pt = match self {
            TransitionKind::Dissolve => "Dissolver (crossfade)",
            TransitionKind::FadeThroughBlack => "Fade pelo preto",
            TransitionKind::WipeLeft => "Wipe para a esquerda",
            TransitionKind::WipeRight => "Wipe para a direita",
            TransitionKind::WipeUp => "Wipe para cima",
            TransitionKind::WipeDown => "Wipe para baixo",
            TransitionKind::PushLeft => "Empurrar (push) esquerda",
            TransitionKind::PushRight => "Empurrar (push) direita",
            TransitionKind::SlideOver => "Deslizar por cima",
            TransitionKind::IrisOpen => "Íris abrindo",
            TransitionKind::IrisClose => "Íris fechando",
            TransitionKind::ClockWipe => "Relógio (clock wipe)",
            TransitionKind::BarnDoor => "Porta de celeiro",
            TransitionKind::Zoom => "Zoom",
            TransitionKind::Blinds => "Persianas",
            TransitionKind::Checker => "Tabuleiro",
            TransitionKind::WarpFlow => "Warp Flow (fluxo óptico)",
            TransitionKind::StarWipe => "Estrela",
            TransitionKind::DiagonalWipe => "Wipe diagonal",
            TransitionKind::GradientWipe => "Wipe por gradiente (luminância)",
            TransitionKind::SplitHorizontal => "Divisão horizontal",
            TransitionKind::VenetianBlinds => "Persianas verticais",
            TransitionKind::Spiral => "Espiral",
            TransitionKind::Portals => "Portais",
            TransitionKind::RandomDissolve => "Dissolver aleatório",
            TransitionKind::Cascade => "Cascata de blocos",
            TransitionKind::PushUp => "Empurrar (push) para cima",
            TransitionKind::PushDown => "Empurrar (push) para baixo",
            TransitionKind::Squeeze => "Espremer",
            TransitionKind::Swap => "Trocar de lugar",
            TransitionKind::FlashWhite => "Flash branco",
            TransitionKind::FlyIn => "Voo 3D (entrar e sair)",
            TransitionKind::PagePeel => "Virar página",
            TransitionKind::Blinds3D => "Persianas 3D",
            TransitionKind::Cascade3D => "Cascata 3D",
            TransitionKind::Shuffle3D => "Embaralhar 3D",
            TransitionKind::PageLoop => "Loop de página",
            TransitionKind::PageRoll => "Rolo de página",
            TransitionKind::CrossEffect => "Efeito cruzado",
            TransitionKind::AdditiveDissolve => "Dissolução aditiva",
            TransitionKind::NonAdditiveDissolve => "Dissolução não aditiva",
            TransitionKind::FlashBlack => "Flash preto",
            TransitionKind::FadeThroughWhite => "Fade pelo branco",
            TransitionKind::LinearWipe => "Varredura linear",
            TransitionKind::BarnDoorVertical => "Porta de celeiro vertical",
            TransitionKind::SplitVertical => "Divisão vertical",
            TransitionKind::WhipPanLeft => "Panorâmica rápida esquerda",
            TransitionKind::WhipPanRight => "Panorâmica rápida direita",
            TransitionKind::ZoomBlur => "Zoom com desfoque",
            TransitionKind::PixelateDissolve => "Dissolução pixelada",
        };
        neoveg_common::tr(lang, pt)
    }

    pub fn name(self) -> &'static str {
        self.name_in(neoveg_common::Language::PtBr)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TransitionSpec {
    pub kind: TransitionKind,
    /// Suavidade da borda (0..0.5).
    #[serde(default)]
    pub softness: f32,
}

/// Modo de reamostragem temporal de um evento de vídeo (VEGAS Pro: Smart / Force / Disable / Optical Flow).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VideoResampleMode {
    #[default]
    Smart,
    ForceBlend,
    Disable,
    OpticalFlow,
}

impl VideoResampleMode {
    pub const ALL: [Self; 4] = [
        Self::Smart,
        Self::ForceBlend,
        Self::Disable,
        Self::OpticalFlow,
    ];

    pub fn is_default(&self) -> bool {
        *self == Self::Smart
    }

    pub fn name_in(self, lang: neoveg_common::Language) -> &'static str {
        let pt = match self {
            Self::Smart => "Reamostragem inteligente",
            Self::ForceBlend => "Mesclar quadros (forçar)",
            Self::Disable => "Desativar reamostragem",
            Self::OpticalFlow => "Fluxo óptico (câmera lenta)",
        };
        neoveg_common::tr(lang, pt)
    }
}

/// Remapeamento de canais estéreo de um evento de áudio (manual do VEGAS Pro:
/// menu de contexto *Canais* / `AudioEvent.Channels` na Scripting API).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AudioChannelMode {
    /// Estéreo normal (ambos os canais sem alteração).
    #[default]
    Both,
    /// Somente canal esquerdo (replica L em L e R — VEGAS: Left Only / DisableRight).
    LeftOnly,
    /// Somente canal direito (replica R em L e R — VEGAS: Right Only / DisableLeft).
    RightOnly,
    /// Combina ambos os canais em mono `(L + R) / 2` (VEGAS: Combine / Mono).
    Combine,
    /// Troca esquerdo e direito (VEGAS: Swap / Flip).
    Swap,
    /// Silencia o canal esquerdo mantendo o direito (VEGAS: MuteLeft).
    MuteLeft,
    /// Silencia o canal direito mantendo o esquerdo (VEGAS: MuteRight).
    MuteRight,
}

impl AudioChannelMode {
    #[inline]
    pub fn apply(self, l: f32, r: f32) -> (f32, f32) {
        match self {
            Self::Both => (l, r),
            Self::LeftOnly => (l, l),
            Self::RightOnly => (r, r),
            Self::Combine => {
                let m = 0.5 * (l + r);
                (m, m)
            }
            Self::Swap => (r, l),
            Self::MuteLeft => (0.0, r),
            Self::MuteRight => (l, 0.0),
        }
    }

    pub fn is_default(&self) -> bool {
        *self == Self::Both
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Event {
    pub id: Id,
    pub name: String,
    pub media_id: Id,
    /// Início na timeline (em ticks).
    pub start: Ticks,
    /// Duração na timeline (em ticks).
    pub length: Ticks,
    /// Deslocamento dentro da mídia (take start offset), em ticks de mídia.
    #[serde(default)]
    pub offset: Ticks,
    /// Velocidade de reprodução racional (playback rate).
    #[serde(default)]
    pub rate: Rate,
    #[serde(default)]
    pub fade_in: Fade,
    #[serde(default)]
    pub fade_out: Fade,
    #[serde(default)]
    pub mute: bool,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub looped: bool,
    #[serde(default)]
    pub reverse: bool,
    /// Ganho do evento de áudio (dB).
    #[serde(default)]
    pub gain_db: f32,
    /// Opacidade do evento de vídeo (0.0..=1.0; padrão 1.0 = 100%).
    #[serde(default = "one", skip_serializing_if = "is_one_f32")]
    pub opacity: f32,
    /// Manter proporção da mídia (letterbox) em eventos de vídeo.
    #[serde(default = "yes")]
    pub maintain_aspect: bool,
    /// Chave *Reduzir cintilação de entrelaçamento* do evento de vídeo:
    /// suaviza linhas finas horizontais que piscam em saída entrelaçada.
    #[serde(default, skip_serializing_if = "is_false")]
    pub reduce_flicker: bool,
    /// *Esticar para preencher o quadro* no Pan/Crop (`true` = padrão; `false` mantém
    /// tamanho nativo sem esticar a origem para o quadro de saída, manual p. 251).
    #[serde(default = "yes")]
    pub pan_crop_stretch_to_fill: bool,
    #[serde(default)]
    pub pan_crop: Keyframes<PanCropKey>,
    /// Máscara Bézier embutida na linha *Máscara* do Pan/Crop (manual p. 254).
    #[serde(default, skip_serializing_if = "is_false")]
    pub pan_crop_mask_enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pan_crop_mask: Option<Box<crate::mask::BezierMaskData>>,
    #[serde(default)]
    pub fx: Vec<FxInstance>,
    /// Grupo de eventos (ex.: áudio + vídeo do mesmo arquivo).
    #[serde(default)]
    pub group: Option<Id>,
    /// Transição usada quando este evento se sobrepõe ao anterior (crossfade).
    #[serde(default)]
    pub transition: Option<TransitionSpec>,
    /// Quando `true`, a sobreposição com o evento anterior nesta trilha é tratada
    /// como corte seco (sem crossfade automático, p. ex. com Crossfades Automáticos desligado).
    #[serde(default, skip_serializing_if = "is_false")]
    pub no_crossfade_in: bool,
    /// Curva explícita de saída usada quando este evento faz crossfade com o seguinte.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crossfade_out_curve: Option<Curve>,
    /// Curva explícita de entrada usada quando este evento faz crossfade com o anterior.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crossfade_in_curve: Option<Curve>,
    /// Takes alternativos (não ativos) do evento (manual do VEGAS Pro 21,
    /// p. 346). O take ativo continua em `media_id` / `offset` /
    /// `take_name`, então render e edição não mudam.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alt_takes: Vec<Take>,
    /// Posição do take ativo na lista completa de takes (`0..=alt_takes.len()`).
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub take_index: u32,
    /// Nome do take ativo (vazio = nome da mídia).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub take_name: String,
    /// Deslocamento de tom em semitons (`-24.0..=24.0`, manual VEGAS Pro 21 p. 363).
    #[serde(default)]
    pub pitch_semitones: f32,
    /// Preserva o tom ao esticar/comprimir o evento (`Event::rate != 1`).
    #[serde(default)]
    pub lock_pitch_to_stretch: bool,
    /// ID do evento mestre para *Sync Link* unidirecional (manual VEGAS Pro 21 p. 351).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync_link_master: Option<Id>,
    /// Parâmetros 3D estereoscópicos do evento (disposição L/R, inversão e deslocamento).
    #[serde(default, skip_serializing_if = "Stereo3dClip::is_default")]
    pub stereo_3d: Stereo3dClip,
    /// Modo de composição só deste evento (painel Compositores). `None` usa o
    /// da trilha. Extensão do Neoveg: o manual do VEGAS Pro 21 (pp. 58 e
    /// 746) aplica compositores só a trilhas.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend: Option<BlendMode>,
    /// Envelopes de evento (ex.: Volume, Pan, Opacidade/Composite, FadeToColor, Velocity).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub envelopes: Vec<Envelope>,
    /// Quando `true`, este evento de vídeo atua como *Adjustment Event* (VEGAS Pro 20/2026):
    /// aplica seus efeitos (`fx`) e opacidade/fades sobre a composição acumulada abaixo dele
    /// durante `[start, end]`, sem precisar de mídia própria.
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_adjustment: bool,
    /// Remapeamento de canais estéreo de eventos de áudio (`ChannelRemapping`).
    #[serde(default, skip_serializing_if = "AudioChannelMode::is_default")]
    pub audio_channels: AudioChannelMode,
    /// Modo de reamostragem temporal em câmera lenta / alteração de taxa de quadros.
    #[serde(default, skip_serializing_if = "VideoResampleMode::is_default")]
    pub resample_mode: VideoResampleMode,
    /// Quadros-chave de fixação planar 4 pontos (*Corner Pin* por homografia).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub planar_pin: Vec<crate::engine::planar_track::PlanarTrackKey>,
}

/// Um take de um evento: a mídia, onde ela começa e o nome do take.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Take {
    pub media_id: Id,
    #[serde(default)]
    pub offset: Ticks,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

impl Event {
    pub fn new(media: &MediaItem, start: Ticks, length: Ticks) -> Self {
        Event {
            id: new_id(),
            name: media.name.clone(),
            media_id: media.id,
            start,
            length,
            offset: Ticks::ZERO,
            rate: Rate::NORMAL,
            fade_in: Fade::default(),
            fade_out: Fade::default(),
            mute: false,
            locked: false,
            looped: media.duration.is_some(),
            reverse: false,
            gain_db: 0.0,
            opacity: 1.0,
            maintain_aspect: true,
            reduce_flicker: false,
            pan_crop_stretch_to_fill: true,
            pan_crop: Keyframes::default(),
            pan_crop_mask_enabled: false,
            pan_crop_mask: None,
            fx: vec![],
            group: None,
            transition: None,
            no_crossfade_in: false,
            crossfade_out_curve: None,
            crossfade_in_curve: None,
            alt_takes: Vec::new(),
            take_index: 0,
            take_name: String::new(),
            pitch_semitones: 0.0,
            lock_pitch_to_stretch: false,
            sync_link_master: None,
            stereo_3d: Stereo3dClip::default(),
            blend: None,
            envelopes: vec![],
            is_adjustment: false,
            audio_channels: AudioChannelMode::Both,
            resample_mode: VideoResampleMode::Smart,
            planar_pin: Vec::new(),
        }
    }

    /// Cria um *Evento de Ajuste* (*Adjustment Event*, VEGAS Pro 20/2026) que aplica
    /// seus FX sobre todas as trilhas abaixo dele durante `[start, start + length]`.
    pub fn new_adjustment(name: impl Into<String>, start: Ticks, length: Ticks) -> Self {
        Event {
            id: new_id(),
            name: name.into(),
            media_id: 0,
            start,
            length: length.max(Ticks::from_millis_i64(100)),
            offset: Ticks::ZERO,
            rate: Rate::NORMAL,
            fade_in: Fade::default(),
            fade_out: Fade::default(),
            mute: false,
            locked: false,
            looped: false,
            reverse: false,
            gain_db: 0.0,
            opacity: 1.0,
            maintain_aspect: true,
            reduce_flicker: false,
            pan_crop_stretch_to_fill: true,
            pan_crop: Keyframes::default(),
            pan_crop_mask_enabled: false,
            pan_crop_mask: None,
            fx: vec![],
            group: None,
            transition: None,
            no_crossfade_in: false,
            crossfade_out_curve: None,
            crossfade_in_curve: None,
            alt_takes: Vec::new(),
            take_index: 0,
            take_name: String::new(),
            pitch_semitones: 0.0,
            lock_pitch_to_stretch: false,
            sync_link_master: None,
            stereo_3d: Stereo3dClip::default(),
            blend: None,
            envelopes: vec![],
            is_adjustment: true,
            audio_channels: AudioChannelMode::Both,
            resample_mode: VideoResampleMode::Smart,
            planar_pin: Vec::new(),
        }
    }

    pub fn velocity_envelope(&self) -> Option<&Envelope> {
        self.envelope(EnvKind::Velocity)
    }

    /// Integra o envelope de velocidade do evento (`EnvKind::Velocity`, em ticks locais `[0, local_t]`)
    /// devolvendo o deslocamento de mídia acumulado em ticks (suporta velocidade variável, `0%` freeze
    /// frame e valores negativos para reversão).
    fn integrate_velocity(env: &Envelope, local_t: Ticks) -> Ticks {
        if local_t <= Ticks::ZERO {
            return Ticks::ZERO;
        }
        // Usa os pontos do envelope dentro de [0, local_t] como nós e subdivide cada segmento
        // em subpassos uniformes para suportar curvas suaves/rápidas/lentas com precisão.
        let mut knots: Vec<Ticks> = Vec::with_capacity(env.points.len() + 2);
        knots.push(Ticks::ZERO);
        for pt in &env.points {
            if pt.t > Ticks::ZERO && pt.t < local_t {
                knots.push(pt.t);
            }
        }
        knots.push(local_t);
        knots.sort();
        knots.dedup();

        const SUBSTEPS: usize = 16;
        let mut acc_ticks: f64 = 0.0;
        for w in knots.windows(2) {
            let t0 = w[0].0;
            let t1 = w[1].0;
            let span = t1.saturating_sub(t0);
            if span <= 0 {
                continue;
            }
            let step = span as f64 / SUBSTEPS as f64;
            for s in 0..SUBSTEPS {
                let num = span as i128 * (2 * s as i128 + 1);
                let tm = t0.saturating_add((num / (2 * SUBSTEPS as i128)) as i64);
                let v = env.eval(Ticks::from_raw(tm)).clamp(-1.0, 3.0) as f64;
                acc_ticks += v * step;
            }
        }
        if !acc_ticks.is_finite() {
            return Ticks::ZERO;
        }
        let clamped = acc_ticks.round().clamp(
            -crate::time::MAX_TICKS as f64,
            crate::time::MAX_TICKS as f64,
        ) as i64;
        Ticks::from_raw(clamped)
    }

    pub fn envelope(&self, kind: EnvKind) -> Option<&Envelope> {
        self.envelopes.iter().find(|e| e.kind == kind)
    }

    pub fn envelope_mut(&mut self, kind: EnvKind) -> Option<&mut Envelope> {
        self.envelopes.iter_mut().find(|e| e.kind == kind)
    }

    /// Fator efetivo de altura tonal do áudio (`1.0` = tom original), considerando
    /// `pitch_semitones` e `lock_pitch_to_stretch`.
    pub fn effective_pitch_factor(&self) -> f64 {
        let rate = self.rate.as_f64();
        if rate <= 0.0 || !rate.is_finite() {
            return 1.0;
        }
        let semi = if self.pitch_semitones.is_finite() {
            f64::from(self.pitch_semitones.clamp(-24.0, 24.0))
        } else {
            0.0
        };
        let p = 2.0_f64.powf(semi / 12.0);
        if self.lock_pitch_to_stretch {
            p
        } else {
            p * rate
        }
    }

    /// Desloca a mídia de **todos** os takes por `delta` (ticks de mídia).
    /// Usado quando o início do evento anda junto com a mídia (dividir,
    /// aparar à esquerda): os takes continuam sincronizados entre si.
    pub fn shift_offsets(&mut self, delta: Ticks) {
        self.offset += delta;
        for t in &mut self.alt_takes {
            t.offset = (t.offset + delta).max(Ticks::ZERO);
        }
    }

    pub fn end(&self) -> Ticks {
        self.start + self.length
    }

    pub fn contains(&self, t: Ticks) -> bool {
        t >= self.start && t < self.end()
    }

    /// Converte tempo da timeline em tempo da mídia (em ticks exatos),
    /// considerando offset, velocidade racional, envelope de velocidade, loop e reversão.
    pub fn media_time(&self, t: Ticks, media_dur: Option<Ticks>) -> Option<Ticks> {
        let raw_local = t - self.start;
        let local = if let Some(venv) = self.velocity_envelope() {
            let integrated = Self::integrate_velocity(venv, raw_local);
            self.rate.scale_ticks(integrated)
        } else {
            self.rate.scale_ticks(raw_local)
        };
        let mut mt = if self.reverse {
            let total = if let Some(venv) = self.velocity_envelope() {
                self.rate
                    .scale_ticks(Self::integrate_velocity(venv, self.length))
            } else {
                self.rate.scale_ticks(self.length)
            };
            self.offset + (total - local)
        } else {
            self.offset + local
        };
        if let Some(d) = media_dur {
            if d <= Ticks::ZERO {
                return None;
            }
            let eps = Ticks::from_raw(TICKS_PER_SEC / 10_000);
            if mt >= d && mt < d + eps {
                mt = (d - Ticks::from_raw(1)).max(Ticks::ZERO);
            }
            if self.looped {
                mt = mt.rem_euclid(d);
            } else if mt < Ticks::ZERO || mt >= d {
                return None;
            }
        }
        Some(mt.max(Ticks::ZERO))
    }

    /// Calcula os marcadores de início, fim e repetição (loop) da mídia subjacente
    /// no evento, no estilo dos triângulos invertidos do VEGAS Pro:
    /// - `at_start`: borda inicial do evento coincide com o início físico (`0`) da mídia;
    /// - `at_end`: borda final do evento coincide com o fim físico (`media_dur`) da mídia;
    /// - `interior`: instantes internos `(start < t < end)` onde a mídia reinicia/termina
    ///   (limitado a 128 entradas contra entradas hostis, §0.5).
    pub fn media_boundary_ticks(&self, media_dur: Option<Ticks>) -> (bool, bool, Vec<Ticks>) {
        let Some(d) = media_dur else {
            return (false, false, Vec::new());
        };
        if d <= Ticks::ZERO || self.length <= Ticks::ZERO {
            return (false, false, Vec::new());
        }
        let tol = Ticks::from_millis_i64(2);
        let scaled_len = self.rate.scale_ticks(self.length);
        if scaled_len <= Ticks::ZERO {
            return (false, false, Vec::new());
        }
        let start_mt = self.offset;
        let end_mt = Ticks::from_raw(start_mt.0.saturating_add(scaled_len.0));
        let at_start = start_mt.abs_diff(Ticks::ZERO) <= tol;
        let at_end = end_mt.abs_diff(d) <= tol;

        let mut interior = Vec::new();
        let first_k = (start_mt.0 / d.0).saturating_add(1).max(1);
        const MAX_NOTCHES: usize = 128;
        let mut k = first_k;
        while interior.len() < MAX_NOTCHES {
            let Some(boundary_mt) = d.0.checked_mul(k) else {
                break;
            };
            let boundary = Ticks::from_raw(boundary_mt);
            if boundary >= end_mt - tol {
                break;
            }
            if boundary > start_mt + tol {
                let delta_mt = boundary - start_mt;
                if let Some(delta_tl) = self.rate.unscale_ticks(delta_mt) {
                    let t_notch = if self.reverse {
                        self.end() - delta_tl
                    } else {
                        self.start + delta_tl
                    };
                    if t_notch > self.start + tol && t_notch < self.end() - tol {
                        interior.push(t_notch);
                    }
                }
            }
            let Some(next_k) = k.checked_add(1) else {
                break;
            };
            k = next_k;
        }
        if self.reverse {
            interior.sort();
            (at_end, at_start, interior)
        } else {
            (at_start, at_end, interior)
        }
    }

    /// Ganho dos fades de entrada/saída (0..1) no tempo `t`.
    pub fn fade_gain(&self, t: Ticks) -> f32 {
        let local = t - self.start;
        let mut g = 1.0f32;
        if self.fade_in.len > Ticks::ZERO && local < self.fade_in.len {
            g *= self
                .fade_in
                .curve
                .shape(local.fraction_in(Ticks::ZERO, self.fade_in.len));
        }
        let rem = self.end() - t;
        if self.fade_out.len > Ticks::ZERO && rem < self.fade_out.len {
            g *= self
                .fade_out
                .curve
                .shape(rem.fraction_in(Ticks::ZERO, self.fade_out.len));
        }
        g
    }
}

// ---------------------------------------------------------------------------
// Efeitos
// ---------------------------------------------------------------------------

/// Categoria de um efeito de vídeo na janela Efeitos de Vídeo (manual do
/// VEGAS Pro 21, p. 54: os efeitos ficam organizados em categorias). As
/// categorias e os nomes são do Neoveg.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FxCategory {
    Color,
    Light,
    BlurSharpen,
    Stylize,
    Transform,
    Key,
    Distort,
    Composite,
}

impl FxCategory {
    pub const ALL: [FxCategory; 8] = [
        FxCategory::Color,
        FxCategory::Light,
        FxCategory::BlurSharpen,
        FxCategory::Stylize,
        FxCategory::Transform,
        FxCategory::Key,
        FxCategory::Distort,
        FxCategory::Composite,
    ];

    pub fn name_in(self, lang: neoveg_common::Language) -> &'static str {
        let pt = match self {
            FxCategory::Color => "Cor",
            FxCategory::Light => "Luz",
            FxCategory::BlurSharpen => "Desfoque e nitidez",
            FxCategory::Stylize => "Estilizar",
            FxCategory::Transform => "Estabilização",
            FxCategory::Key => "Recorte",
            FxCategory::Distort => "Distorcer",
            FxCategory::Composite => "Composição e bordas",
        };
        neoveg_common::tr(lang, pt)
    }

    pub fn name(self) -> &'static str {
        self.name_in(neoveg_common::Language::PtBr)
    }
}

// Efeitos externos (OFX para vídeo, VST3 para áudio) rodam no host isolado
// `neoveg --plugin-host` (fronteira FFI §0.3); ver `plugin_host`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub enum FxKind {
    // vídeo
    BrightnessContrast,
    HslAdjust,
    ColorCorrector,
    Levels,
    BlackWhite,
    Sepia,
    Invert,
    GaussianBlur,
    Sharpen,
    Vignette,
    ChromaKeyer,
    Pixelate,
    Mirror,
    Glow,
    FilmGrain,
    Emboss,
    Posterize,
    Colorize,
    Stabilization,
    BezierMasking,
    WhiteBalance,
    ColorBalance,
    SaturationAdjust,
    ChannelBlend,
    GradientMap,
    Threshold,
    UnsharpMask,
    LinearBlur,
    RadialBlur,
    Median,
    MinMax,
    Wave,
    Swirl,
    Spherize,
    PinchPunch,
    OffsetWrap,
    LensFlare,
    LightRays,
    AddNoise,
    TvSimulator,
    FilmEffects,
    Newsprint,
    Border,
    BlackBarFill,
    PictureInPicture,
    CookieCutter,
    /// Recorte da área do quadro com alças na prévia (VEGAS Pro: Crop OFX).
    Crop,
    ColorCorrectorSecondary,
    LensCorrection,
    BumpMap,
    ConvolutionKernel,
    Deform,
    Denoise,
    QuickBlur,
    RadialPixelate,
    MaskGenerator,
    MotionBlur,
    TinyPlanet,
    AutoLooks,
    /// Sobreposição de código de tempo SMPTE (`HH:MM:SS:FF` / Drop-Frame).
    Timecode,
    BlackRestore,
    BroadcastColors,
    ColorCurves,
    LabAdjust,
    SoftContrast,
    /// Desfoque de croma (*Chroma Blur*): suaviza só a cor, sem perder nitidez.
    ChromaBlur,
    Starburst,
    Glint,
    Defocus,
    DirectionalBlur,
    ChromaticAberration,
    Glitch,
    Halftone,
    // áudio
    Gain,
    ParametricEq,
    HighPass,
    LowPass,
    Compressor,
    NoiseGate,
    Delay,
    Reverb,
    Chorus,
    Distortion,
    /// Removedor de zumbido da rede elétrica (50/60 Hz e harmônicos).
    DeHummer,
    Limiter,
    /// Efeito de vídeo OpenFX de terceiros (ver `FxInstance::ofx`), processado
    /// no host isolado `neoveg --plugin-host`.
    Ofx,
    /// Efeito de áudio VST3 de terceiros (ver `FxInstance::vst3`), processado
    /// no host isolado `neoveg --plugin-host serve-vst3`.
    Vst3,
}

/// Valor de um parâmetro de plug-in OFX, pelo nome do parâmetro. Sem
/// keyframes vale `values`; com eles, o valor no tempo local do efeito.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct OfxParamValue {
    pub name: String,
    #[serde(default)]
    pub values: Vec<f64>,
    /// Keyframes (tempo local do efeito, valores), em ordem de tempo.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<(Ticks, Vec<f64>)>,
    /// Entre keyframes segura o valor anterior (Boolean, Choice) em vez de
    /// interpolar.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hold: bool,
    /// Interpola e arredonda para inteiro (parâmetros Integer).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub integer: bool,
}

/// Máximo de keyframes por parâmetro OFX (entrada hostil, §0.4).
pub(crate) const MAX_OFX_KEYS: usize = 4096;

impl OfxParamValue {
    /// Valores no tempo local `t`: antes do primeiro keyframe vale o
    /// primeiro, depois do último vale o último; entre dois, interpolação
    /// linear (ou o anterior, com `hold`).
    pub fn values_at(&self, t: Ticks) -> Vec<f64> {
        let (Some(first), Some(last)) = (self.keys.first(), self.keys.last()) else {
            return self.values.clone();
        };
        if t <= first.0 {
            return first.1.clone();
        }
        if t >= last.0 {
            return last.1.clone();
        }
        for w in self.keys.windows(2) {
            let (a, b) = (&w[0], &w[1]);
            if t >= a.0 && t < b.0 {
                if self.hold {
                    return a.1.clone();
                }
                let x = f64::from(Ticks::lerp_factor(t, a.0, b.0));
                return a
                    .1
                    .iter()
                    .enumerate()
                    .map(|(i, va)| {
                        let vb = b.1.get(i).copied().unwrap_or(*va);
                        let v = va + (vb - va) * x;
                        if self.integer {
                            v.round()
                        } else {
                            v
                        }
                    })
                    .collect();
            }
        }
        last.1.clone()
    }

    /// Grava `v` como keyframe em `t` (substitui um keyframe a até `tol`).
    pub fn set_key(&mut self, t: Ticks, v: Vec<f64>, tol: Ticks) {
        if let Some(k) = self.keys.iter_mut().find(|k| k.0.abs_diff(t) <= tol) {
            k.1 = v;
        } else if self.keys.len() < MAX_OFX_KEYS {
            self.keys.push((t, v));
            self.keys.sort_by_key(|k| k.0);
        }
    }
}

/// Referência a um efeito OFX: binário, identificador e valores dos parâmetros.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OfxFxRef {
    pub binary: String,
    pub plugin_id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub params: Vec<OfxParamValue>,
}

const MAX_OFX_REF_TEXT: usize = 4096;
const MAX_OFX_REF_PARAMS: usize = 1024;

impl OfxFxRef {
    /// Valores de todos os parâmetros no tempo local `t` (keyframes
    /// avaliados), prontos para o host.
    pub fn params_at(&self, t: Ticks) -> Vec<OfxParamValue> {
        self.params
            .iter()
            .map(|p| OfxParamValue {
                name: p.name.clone(),
                values: p.values_at(t),
                ..Default::default()
            })
            .collect()
    }

    /// Saneia textos, contagens e valores vindos de arquivo (§0.4).
    pub fn sanitize(&mut self) {
        let cut = |s: &mut String| {
            if s.len() > MAX_OFX_REF_TEXT {
                let mut end = MAX_OFX_REF_TEXT;
                while !s.is_char_boundary(end) {
                    end -= 1;
                }
                s.truncate(end);
            }
        };
        cut(&mut self.binary);
        cut(&mut self.plugin_id);
        cut(&mut self.label);
        self.params.truncate(MAX_OFX_REF_PARAMS);
        let clean = |vals: &mut Vec<f64>| {
            vals.truncate(4);
            for v in vals.iter_mut() {
                if !v.is_finite() {
                    *v = 0.0;
                }
            }
        };
        for p in &mut self.params {
            cut(&mut p.name);
            clean(&mut p.values);
            p.keys.truncate(MAX_OFX_KEYS);
            p.keys.retain(|k| k.0 >= Ticks::ZERO);
            for k in &mut p.keys {
                clean(&mut k.1);
            }
            p.keys.sort_by_key(|k| k.0);
            p.keys.dedup_by_key(|k| k.0);
        }
    }
}

/// Máximo de keyframes de automação por parâmetro VST3 (§0.4).
pub const MAX_VST3_KEYS: usize = 4096;

/// Valor normalizado (0..1) de um parâmetro VST3, pelo `ParamID` do plug-in,
/// com suporte opcional a automação por keyframes em tempo exato.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Vst3ParamValue {
    pub id: u32,
    pub value: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<(Ticks, f64)>,
}

impl Vst3ParamValue {
    /// Avalia o parâmetro no instante `t` (interpolação linear entre keyframes).
    pub fn value_at(&self, t: Ticks) -> f64 {
        let clamp01 = |v: f64| {
            if v.is_finite() {
                v.clamp(0.0, 1.0)
            } else {
                0.0
            }
        };
        let (Some(first), Some(last)) = (self.keys.first(), self.keys.last()) else {
            return clamp01(self.value);
        };
        if t <= first.0 {
            return clamp01(first.1);
        }
        if t >= last.0 {
            return clamp01(last.1);
        }
        for w in self.keys.windows(2) {
            let (a, b) = (w[0], w[1]);
            if t >= a.0 && t <= b.0 {
                let dt = (b.0 - a.0).0;
                if dt <= 0 {
                    return clamp01(a.1);
                }
                let x = ((t - a.0).0 as f64 / dt as f64).clamp(0.0, 1.0);
                return clamp01(a.1 + (b.1 - a.1) * x);
            }
        }
        clamp01(last.1)
    }

    /// Insere ou substitui um keyframe próximo de `t` (dentro de `tol`).
    pub fn set_key(&mut self, t: Ticks, value: f64, tol: Ticks) {
        let t = t.max(Ticks::ZERO);
        let v = if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if let Some(k) = self.keys.iter_mut().find(|k| k.0.abs_diff(t) <= tol) {
            k.1 = v;
        } else if self.keys.len() < MAX_VST3_KEYS {
            self.keys.push((t, v));
            self.keys.sort_by_key(|k| k.0);
        }
    }
}

/// Tamanho máximo em bytes do estado binário serializado de um componente VST3.
pub const MAX_VST3_STATE_BYTES: usize = 1024 * 1024;
const MAX_VST3_STATE_HEX: usize = MAX_VST3_STATE_BYTES * 2;

/// Codifica bytes arbitrários em string hexadecimal minúscula (limitada a [`MAX_VST3_STATE_BYTES`]).
pub fn encode_hex_bytes(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let capped = &bytes[..bytes.len().min(MAX_VST3_STATE_BYTES)];
    let mut out = String::with_capacity(capped.len().saturating_mul(2));
    for &b in capped {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// Decodifica string hexadecimal (par, apenas dígitos ASCII hex e limitada a
/// [`MAX_VST3_STATE_BYTES`]). Retorna `None` para entrada malformada ou excessiva.
pub fn decode_hex_bytes(hex: &str) -> Option<Vec<u8>> {
    let trimmed = hex.trim();
    if trimmed.len() > MAX_VST3_STATE_HEX || !trimmed.len().is_multiple_of(2) {
        return None;
    }
    let (pairs, _) = trimmed.as_bytes().as_chunks::<2>();
    let mut out = Vec::with_capacity(pairs.len());
    for pair in pairs {
        let hi = char::from(pair[0]).to_digit(16)?;
        let lo = char::from(pair[1]).to_digit(16)?;
        out.push(((hi << 4) | lo) as u8);
    }
    Some(out)
}

/// Referência a um efeito VST3: binário do módulo, classe (`TUID` em
/// hexadecimal), valores normalizados dos parâmetros e estado opaco do
/// componente (`IComponent::getState` em hexadecimal).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Vst3FxRef {
    pub binary: String,
    pub class_id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub params: Vec<Vst3ParamValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// Verdadeiro quando a classe VST3 é um instrumento (`Instrument` / `Synth`)
    /// alimentado por eventos MIDI da timeline.
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_instrument: bool,
}

const MAX_VST3_REF_PARAMS: usize = 16384;

impl Vst3FxRef {
    /// Saneia textos, contagens, valores e estado binário vindos de arquivo (§0.4).
    pub fn sanitize(&mut self) {
        let cut = |s: &mut String| {
            if s.len() > MAX_OFX_REF_TEXT {
                let mut end = MAX_OFX_REF_TEXT;
                while !s.is_char_boundary(end) {
                    end -= 1;
                }
                s.truncate(end);
            }
        };
        cut(&mut self.binary);
        cut(&mut self.class_id);
        cut(&mut self.label);
        self.params.truncate(MAX_VST3_REF_PARAMS);
        let mut seen = std::collections::HashSet::new();
        self.params.retain(|p| seen.insert(p.id));
        for p in &mut self.params {
            p.value = if p.value.is_finite() {
                p.value.clamp(0.0, 1.0)
            } else {
                0.0
            };
            p.keys.truncate(MAX_VST3_KEYS);
            p.keys.retain(|k| k.0 >= Ticks::ZERO);
            for k in &mut p.keys {
                k.1 = if k.1.is_finite() {
                    k.1.clamp(0.0, 1.0)
                } else {
                    0.0
                };
            }
            p.keys.sort_by_key(|k| k.0);
            p.keys.dedup_by_key(|k| k.0);
        }
        self.state = self
            .state
            .as_deref()
            .and_then(decode_hex_bytes)
            .filter(|b| !b.is_empty())
            .map(|b| encode_hex_bytes(&b));
    }

    /// Grava o valor normalizado de um parâmetro (substitui o anterior).
    pub fn set_param(&mut self, id: u32, value: f64) {
        let value = if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            0.0
        };
        match self.params.iter_mut().find(|p| p.id == id) {
            Some(p) => p.value = value,
            None => self.params.push(Vst3ParamValue {
                id,
                value,
                keys: Vec::new(),
            }),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ParamSpec {
    pub name: &'static str,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    /// true = parâmetro liga/desliga (0/1).
    pub toggle: bool,
}

impl ParamSpec {
    pub fn name_in(self, lang: neoveg_common::Language) -> &'static str {
        neoveg_common::tr(lang, self.name)
    }
}

const fn p(name: &'static str, min: f32, max: f32, default: f32) -> ParamSpec {
    ParamSpec {
        name,
        min,
        max,
        default,
        toggle: false,
    }
}
const fn tg(name: &'static str, default: f32) -> ParamSpec {
    ParamSpec {
        name,
        min: 0.0,
        max: 1.0,
        default,
        toggle: true,
    }
}

impl FxKind {
    /// Categoria na janela Efeitos de Vídeo (`None` para áudio e plug-ins
    /// externos, que ficam em Terceiros).
    pub fn category(self) -> Option<FxCategory> {
        match self {
            FxKind::BrightnessContrast
            | FxKind::HslAdjust
            | FxKind::ColorCorrector
            | FxKind::Levels
            | FxKind::BlackWhite
            | FxKind::Sepia
            | FxKind::Invert
            | FxKind::Posterize
            | FxKind::Colorize => Some(FxCategory::Color),
            FxKind::Glow | FxKind::Vignette => Some(FxCategory::Light),
            FxKind::GaussianBlur | FxKind::Sharpen => Some(FxCategory::BlurSharpen),
            FxKind::Pixelate | FxKind::Mirror | FxKind::FilmGrain | FxKind::Emboss => {
                Some(FxCategory::Stylize)
            }
            FxKind::Stabilization => Some(FxCategory::Transform),
            FxKind::ChromaKeyer | FxKind::BezierMasking => Some(FxCategory::Key),
            FxKind::WhiteBalance
            | FxKind::ColorBalance
            | FxKind::SaturationAdjust
            | FxKind::ChannelBlend
            | FxKind::GradientMap
            | FxKind::Threshold
            | FxKind::ColorCorrectorSecondary
            | FxKind::AutoLooks
            | FxKind::BlackRestore
            | FxKind::BroadcastColors
            | FxKind::ColorCurves
            | FxKind::LabAdjust
            | FxKind::SoftContrast
            | FxKind::ChromaBlur => Some(FxCategory::Color),
            FxKind::UnsharpMask
            | FxKind::LinearBlur
            | FxKind::RadialBlur
            | FxKind::Median
            | FxKind::MinMax
            | FxKind::Denoise
            | FxKind::QuickBlur
            | FxKind::MotionBlur
            | FxKind::ConvolutionKernel
            | FxKind::Defocus
            | FxKind::DirectionalBlur => Some(FxCategory::BlurSharpen),
            FxKind::Wave
            | FxKind::Swirl
            | FxKind::Spherize
            | FxKind::PinchPunch
            | FxKind::OffsetWrap
            | FxKind::LensCorrection
            | FxKind::Deform
            | FxKind::TinyPlanet
            | FxKind::ChromaticAberration => Some(FxCategory::Distort),
            FxKind::LensFlare
            | FxKind::LightRays
            | FxKind::BumpMap
            | FxKind::Starburst
            | FxKind::Glint => Some(FxCategory::Light),
            FxKind::AddNoise
            | FxKind::TvSimulator
            | FxKind::FilmEffects
            | FxKind::Newsprint
            | FxKind::RadialPixelate
            | FxKind::Glitch
            | FxKind::Halftone => Some(FxCategory::Stylize),
            FxKind::Border
            | FxKind::BlackBarFill
            | FxKind::PictureInPicture
            | FxKind::CookieCutter
            | FxKind::Crop
            | FxKind::Timecode => Some(FxCategory::Composite),
            FxKind::MaskGenerator => Some(FxCategory::Key),
            FxKind::Gain
            | FxKind::ParametricEq
            | FxKind::HighPass
            | FxKind::LowPass
            | FxKind::Compressor
            | FxKind::NoiseGate
            | FxKind::Delay
            | FxKind::Reverb
            | FxKind::Chorus
            | FxKind::Distortion
            | FxKind::DeHummer
            | FxKind::Limiter
            | FxKind::Ofx
            | FxKind::Vst3 => None,
        }
    }

    pub const VIDEO: [FxKind; 73] = [
        FxKind::BrightnessContrast,
        FxKind::HslAdjust,
        FxKind::ColorCorrector,
        FxKind::Levels,
        FxKind::BlackWhite,
        FxKind::Sepia,
        FxKind::Invert,
        FxKind::GaussianBlur,
        FxKind::Sharpen,
        FxKind::Vignette,
        FxKind::ChromaKeyer,
        FxKind::Pixelate,
        FxKind::Mirror,
        FxKind::Glow,
        FxKind::FilmGrain,
        FxKind::Emboss,
        FxKind::Posterize,
        FxKind::Colorize,
        FxKind::Stabilization,
        FxKind::BezierMasking,
        FxKind::WhiteBalance,
        FxKind::ColorBalance,
        FxKind::SaturationAdjust,
        FxKind::ChannelBlend,
        FxKind::GradientMap,
        FxKind::Threshold,
        FxKind::UnsharpMask,
        FxKind::LinearBlur,
        FxKind::RadialBlur,
        FxKind::Median,
        FxKind::MinMax,
        FxKind::Wave,
        FxKind::Swirl,
        FxKind::Spherize,
        FxKind::PinchPunch,
        FxKind::OffsetWrap,
        FxKind::LensFlare,
        FxKind::LightRays,
        FxKind::AddNoise,
        FxKind::TvSimulator,
        FxKind::FilmEffects,
        FxKind::Newsprint,
        FxKind::Border,
        FxKind::BlackBarFill,
        FxKind::PictureInPicture,
        FxKind::CookieCutter,
        FxKind::Crop,
        FxKind::ColorCorrectorSecondary,
        FxKind::LensCorrection,
        FxKind::BumpMap,
        FxKind::ConvolutionKernel,
        FxKind::Deform,
        FxKind::Denoise,
        FxKind::QuickBlur,
        FxKind::RadialPixelate,
        FxKind::MaskGenerator,
        FxKind::MotionBlur,
        FxKind::TinyPlanet,
        FxKind::AutoLooks,
        FxKind::Timecode,
        FxKind::BlackRestore,
        FxKind::BroadcastColors,
        FxKind::ColorCurves,
        FxKind::LabAdjust,
        FxKind::SoftContrast,
        FxKind::ChromaBlur,
        FxKind::Starburst,
        FxKind::Glint,
        FxKind::Defocus,
        FxKind::DirectionalBlur,
        FxKind::ChromaticAberration,
        FxKind::Glitch,
        FxKind::Halftone,
    ];
    /// Efeitos complementares implementados em `engine::vfx_extra`.
    pub const VIDEO_EXTRA: [FxKind; 53] = [
        FxKind::WhiteBalance,
        FxKind::ColorBalance,
        FxKind::SaturationAdjust,
        FxKind::ChannelBlend,
        FxKind::GradientMap,
        FxKind::Threshold,
        FxKind::UnsharpMask,
        FxKind::LinearBlur,
        FxKind::RadialBlur,
        FxKind::Median,
        FxKind::MinMax,
        FxKind::Wave,
        FxKind::Swirl,
        FxKind::Spherize,
        FxKind::PinchPunch,
        FxKind::OffsetWrap,
        FxKind::LensFlare,
        FxKind::LightRays,
        FxKind::AddNoise,
        FxKind::TvSimulator,
        FxKind::FilmEffects,
        FxKind::Newsprint,
        FxKind::Border,
        FxKind::BlackBarFill,
        FxKind::PictureInPicture,
        FxKind::CookieCutter,
        FxKind::Crop,
        FxKind::ColorCorrectorSecondary,
        FxKind::LensCorrection,
        FxKind::BumpMap,
        FxKind::ConvolutionKernel,
        FxKind::Deform,
        FxKind::Denoise,
        FxKind::QuickBlur,
        FxKind::RadialPixelate,
        FxKind::MaskGenerator,
        FxKind::MotionBlur,
        FxKind::TinyPlanet,
        FxKind::AutoLooks,
        FxKind::Timecode,
        FxKind::BlackRestore,
        FxKind::BroadcastColors,
        FxKind::ColorCurves,
        FxKind::LabAdjust,
        FxKind::SoftContrast,
        FxKind::ChromaBlur,
        FxKind::Starburst,
        FxKind::Glint,
        FxKind::Defocus,
        FxKind::DirectionalBlur,
        FxKind::ChromaticAberration,
        FxKind::Glitch,
        FxKind::Halftone,
    ];
    pub const AUDIO: [FxKind; 12] = [
        FxKind::Gain,
        FxKind::ParametricEq,
        FxKind::HighPass,
        FxKind::LowPass,
        FxKind::Compressor,
        FxKind::Limiter,
        FxKind::NoiseGate,
        FxKind::Delay,
        FxKind::Reverb,
        FxKind::Chorus,
        FxKind::Distortion,
        FxKind::DeHummer,
    ];

    pub fn is_audio(self) -> bool {
        self == FxKind::Vst3 || Self::AUDIO.contains(&self)
    }

    pub fn id(self) -> &'static str {
        match self {
            FxKind::BrightnessContrast => "BrightnessContrast",
            FxKind::HslAdjust => "HslAdjust",
            FxKind::ColorCorrector => "ColorCorrector",
            FxKind::Levels => "Levels",
            FxKind::BlackWhite => "BlackWhite",
            FxKind::Sepia => "Sepia",
            FxKind::Invert => "Invert",
            FxKind::GaussianBlur => "GaussianBlur",
            FxKind::Sharpen => "Sharpen",
            FxKind::Vignette => "Vignette",
            FxKind::ChromaKeyer => "ChromaKeyer",
            FxKind::Pixelate => "Pixelate",
            FxKind::Mirror => "Mirror",
            FxKind::Glow => "Glow",
            FxKind::FilmGrain => "FilmGrain",
            FxKind::Emboss => "Emboss",
            FxKind::Posterize => "Posterize",
            FxKind::Colorize => "Colorize",
            FxKind::Stabilization => "Stabilization",
            FxKind::BezierMasking => "BezierMasking",
            FxKind::WhiteBalance => "WhiteBalance",
            FxKind::ColorBalance => "ColorBalance",
            FxKind::SaturationAdjust => "SaturationAdjust",
            FxKind::ChannelBlend => "ChannelBlend",
            FxKind::GradientMap => "GradientMap",
            FxKind::Threshold => "Threshold",
            FxKind::UnsharpMask => "UnsharpMask",
            FxKind::LinearBlur => "LinearBlur",
            FxKind::RadialBlur => "RadialBlur",
            FxKind::Median => "Median",
            FxKind::MinMax => "MinMax",
            FxKind::Wave => "Wave",
            FxKind::Swirl => "Swirl",
            FxKind::Spherize => "Spherize",
            FxKind::PinchPunch => "PinchPunch",
            FxKind::OffsetWrap => "OffsetWrap",
            FxKind::LensFlare => "LensFlare",
            FxKind::LightRays => "LightRays",
            FxKind::AddNoise => "AddNoise",
            FxKind::TvSimulator => "TvSimulator",
            FxKind::FilmEffects => "FilmEffects",
            FxKind::Newsprint => "Newsprint",
            FxKind::Border => "Border",
            FxKind::BlackBarFill => "BlackBarFill",
            FxKind::PictureInPicture => "PictureInPicture",
            FxKind::CookieCutter => "CookieCutter",
            FxKind::Crop => "Crop",
            FxKind::ColorCorrectorSecondary => "ColorCorrectorSecondary",
            FxKind::LensCorrection => "LensCorrection",
            FxKind::BumpMap => "BumpMap",
            FxKind::ConvolutionKernel => "ConvolutionKernel",
            FxKind::Deform => "Deform",
            FxKind::Denoise => "Denoise",
            FxKind::QuickBlur => "QuickBlur",
            FxKind::RadialPixelate => "RadialPixelate",
            FxKind::MaskGenerator => "MaskGenerator",
            FxKind::MotionBlur => "MotionBlur",
            FxKind::TinyPlanet => "TinyPlanet",
            FxKind::AutoLooks => "AutoLooks",
            FxKind::Timecode => "Timecode",
            FxKind::BlackRestore => "BlackRestore",
            FxKind::BroadcastColors => "BroadcastColors",
            FxKind::ColorCurves => "ColorCurves",
            FxKind::LabAdjust => "LabAdjust",
            FxKind::SoftContrast => "SoftContrast",
            FxKind::ChromaBlur => "ChromaBlur",
            FxKind::Starburst => "Starburst",
            FxKind::Glint => "Glint",
            FxKind::Defocus => "Defocus",
            FxKind::DirectionalBlur => "DirectionalBlur",
            FxKind::ChromaticAberration => "ChromaticAberration",
            FxKind::Glitch => "Glitch",
            FxKind::Halftone => "Halftone",
            FxKind::Gain => "Gain",
            FxKind::ParametricEq => "ParametricEq",
            FxKind::HighPass => "HighPass",
            FxKind::LowPass => "LowPass",
            FxKind::Compressor => "Compressor",
            FxKind::NoiseGate => "NoiseGate",
            FxKind::Delay => "Delay",
            FxKind::Reverb => "Reverb",
            FxKind::Chorus => "Chorus",
            FxKind::Distortion => "Distortion",
            FxKind::DeHummer => "DeHummer",
            FxKind::Limiter => "Limiter",
            FxKind::Ofx => "Ofx",
            FxKind::Vst3 => "Vst3",
        }
    }

    pub fn from_id(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        Self::VIDEO
            .into_iter()
            .chain(Self::AUDIO)
            .find(|&k| k.id() == trimmed)
    }

    pub fn name_in(self, lang: neoveg_common::Language) -> &'static str {
        let pt = match self {
            FxKind::BrightnessContrast => "Brilho e Contraste",
            FxKind::HslAdjust => "Ajuste HSL",
            FxKind::ColorCorrector => "Corretor de Cor",
            FxKind::Levels => "Níveis",
            FxKind::BlackWhite => "Preto e Branco",
            FxKind::Sepia => "Sépia",
            FxKind::Invert => "Inverter",
            FxKind::GaussianBlur => "Desfoque Gaussiano",
            FxKind::Sharpen => "Nitidez",
            FxKind::Vignette => "Vinheta",
            FxKind::ChromaKeyer => "Chroma Key",
            FxKind::Pixelate => "Pixelizar",
            FxKind::Mirror => "Espelhar",
            FxKind::Glow => "Brilho (Glow)",
            FxKind::FilmGrain => "Granulação de Filme",
            FxKind::Emboss => "Relevo",
            FxKind::Posterize => "Posterizar",
            FxKind::Colorize => "Colorir (Tint)",
            FxKind::Stabilization => "Estabilizador de Vídeo",
            FxKind::BezierMasking => "Máscara Bézier",
            FxKind::WhiteBalance => "Balanço de Branco",
            FxKind::ColorBalance => "Balanço de Cor",
            FxKind::SaturationAdjust => "Ajuste de Saturação",
            FxKind::ChannelBlend => "Mistura de Canais",
            FxKind::GradientMap => "Mapa de Gradiente",
            FxKind::Threshold => "Limiar",
            FxKind::UnsharpMask => "Máscara de Nitidez",
            FxKind::LinearBlur => "Desfoque Linear",
            FxKind::RadialBlur => "Desfoque Radial",
            FxKind::Median => "Mediana",
            FxKind::MinMax => "Mínimo e Máximo",
            FxKind::Wave => "Onda",
            FxKind::Swirl => "Redemoinho",
            FxKind::Spherize => "Esferizar",
            FxKind::PinchPunch => "Beliscar e Inchar",
            FxKind::OffsetWrap => "Deslocar e Repetir",
            FxKind::LensFlare => "Reflexo de Lente",
            FxKind::LightRays => "Raios de Luz",
            FxKind::AddNoise => "Adicionar Ruído",
            FxKind::TvSimulator => "Simulador de TV",
            FxKind::FilmEffects => "Efeitos de Filme Antigo",
            FxKind::Newsprint => "Retícula de Jornal",
            FxKind::Border => "Borda",
            FxKind::BlackBarFill => "Preencher Barras Pretas",
            FxKind::PictureInPicture => "Imagem na Imagem",
            FxKind::CookieCutter => "Recorte em Forma",
            FxKind::Crop => "Crop",
            FxKind::ColorCorrectorSecondary => "Corretor de Cor Secundário",
            FxKind::LensCorrection => "Correção de Lente",
            FxKind::BumpMap => "Mapa de Relevo",
            FxKind::ConvolutionKernel => "Núcleo de Convolução",
            FxKind::Deform => "Deformar",
            FxKind::Denoise => "Redução de Ruído",
            FxKind::QuickBlur => "Desfoque Rápido",
            FxKind::RadialPixelate => "Pixelização Radial",
            FxKind::MaskGenerator => "Gerador de Máscara",
            FxKind::MotionBlur => "Desfoque de Movimento",
            FxKind::TinyPlanet => "Pequeno Planeta 360°",
            FxKind::AutoLooks => "Looks Automáticos",
            FxKind::Timecode => "Timecode",
            FxKind::BlackRestore => "Restaurar preto",
            FxKind::BroadcastColors => "Cores de transmissão",
            FxKind::ColorCurves => "Curvas de cor",
            FxKind::LabAdjust => "Ajuste Lab",
            FxKind::SoftContrast => "Contraste suave",
            FxKind::ChromaBlur => "Desfoque de croma",
            FxKind::Starburst => "Explosão de estrelas",
            FxKind::Glint => "Cintilação",
            FxKind::Defocus => "Desfoque de lente",
            FxKind::DirectionalBlur => "Desfoque direcional",
            FxKind::ChromaticAberration => "Aberração cromática",
            FxKind::Glitch => "Glitch",
            FxKind::Halftone => "Meio-tom",
            FxKind::Gain => "Ganho",
            FxKind::ParametricEq => "EQ Paramétrico",
            FxKind::HighPass => "Passa-Altas",
            FxKind::LowPass => "Passa-Baixas",
            FxKind::Compressor => "Compressor",
            FxKind::NoiseGate => "Noise Gate",
            FxKind::Delay => "Delay",
            FxKind::Reverb => "Reverb",
            FxKind::Chorus => "Chorus",
            FxKind::Distortion => "Distorção",
            FxKind::DeHummer => "Removedor de zumbido",
            FxKind::Limiter => "Limiter",
            FxKind::Ofx => "Plug-in OFX",
            FxKind::Vst3 => "Plug-in VST3",
        };
        neoveg_common::tr(lang, pt)
    }

    pub fn name(self) -> &'static str {
        self.name_in(neoveg_common::Language::PtBr)
    }

    pub fn params(self) -> &'static [ParamSpec] {
        match self {
            // os parâmetros de um plug-in OFX/VST3 vêm dele, em
            // `FxInstance::ofx` / `FxInstance::vst3`
            FxKind::Ofx | FxKind::Vst3 => &[],
            FxKind::BrightnessContrast => {
                const { &[p("Brilho", -1.0, 1.0, 0.0), p("Contraste", -1.0, 1.0, 0.0)] }
            }
            FxKind::HslAdjust => {
                const {
                    &[
                        p("Matiz (graus)", -180.0, 180.0, 0.0),
                        p("Saturação", 0.0, 3.0, 1.0),
                        p("Luminância", -1.0, 1.0, 0.0),
                    ]
                }
            }
            FxKind::ColorCorrector => {
                const {
                    &[
                        p("Lift (sombras)", -0.5, 0.5, 0.0),
                        p("Gamma", 0.2, 5.0, 1.0),
                        p("Gain (realces)", 0.0, 3.0, 1.0),
                        p("Temperatura", -1.0, 1.0, 0.0),
                        p("Tonalidade", -1.0, 1.0, 0.0),
                        p("Saturação", 0.0, 3.0, 1.0),
                    ]
                }
            }
            FxKind::Levels => {
                const {
                    &[
                        p("Entrada mín.", 0.0, 1.0, 0.0),
                        p("Entrada máx.", 0.0, 1.0, 1.0),
                        p("Gamma", 0.1, 10.0, 1.0),
                        p("Saída mín.", 0.0, 1.0, 0.0),
                        p("Saída máx.", 0.0, 1.0, 1.0),
                    ]
                }
            }
            FxKind::BlackWhite => const { &[p("Intensidade", 0.0, 1.0, 1.0)] },
            FxKind::Sepia => const { &[p("Intensidade", 0.0, 1.0, 1.0)] },
            FxKind::Invert => const { &[p("Intensidade", 0.0, 1.0, 1.0)] },
            FxKind::GaussianBlur => {
                const {
                    &[
                        p("Raio horizontal (%)", 0.0, 10.0, 1.0),
                        p("Raio vertical (%)", 0.0, 10.0, 1.0),
                    ]
                }
            }
            FxKind::Sharpen => const { &[p("Intensidade", 0.0, 3.0, 1.0)] },
            FxKind::Vignette => {
                const {
                    &[
                        p("Intensidade", 0.0, 1.0, 0.6),
                        p("Raio", 0.1, 1.5, 0.8),
                        p("Suavidade", 0.01, 1.0, 0.5),
                    ]
                }
            }
            FxKind::ChromaKeyer => {
                const {
                    &[
                        p("Cor R", 0.0, 1.0, 0.0),
                        p("Cor G", 0.0, 1.0, 1.0),
                        p("Cor B", 0.0, 1.0, 0.0),
                        p("Tolerância", 0.0, 1.0, 0.3),
                        p("Suavidade", 0.0, 1.0, 0.1),
                        p("Supressão de spill", 0.0, 1.0, 0.5),
                    ]
                }
            }
            FxKind::Pixelate => const { &[p("Tamanho do bloco (%)", 0.1, 10.0, 2.0)] },
            FxKind::Mirror => const { &[tg("Horizontal", 1.0), tg("Vertical", 0.0)] },
            FxKind::Glow => {
                const {
                    &[
                        p("Limiar", 0.0, 1.0, 0.7),
                        p("Intensidade", 0.0, 3.0, 1.0),
                        p("Raio (%)", 0.0, 10.0, 2.0),
                    ]
                }
            }
            FxKind::FilmGrain => {
                const { &[p("Quantidade", 0.0, 1.0, 0.15), tg("Monocromático", 1.0)] }
            }
            FxKind::Emboss => const { &[p("Intensidade", 0.0, 1.0, 1.0)] },
            FxKind::Posterize => const { &[p("Níveis", 2.0, 32.0, 6.0)] },
            FxKind::Colorize => {
                const {
                    &[
                        p("Cor R", 0.0, 1.0, 1.0),
                        p("Cor G", 0.0, 1.0, 0.6),
                        p("Cor B", 0.0, 1.0, 0.2),
                        p("Intensidade", 0.0, 1.0, 0.5),
                    ]
                }
            }
            FxKind::Stabilization => {
                const {
                    &[
                        p("Suavização (%)", 0.0, 100.0, 65.0),
                        p("Zoom de borda", 1.0, 1.5, 1.12),
                        p("Compensar rotação", 0.0, 1.0, 0.35),
                    ]
                }
            }
            FxKind::BezierMasking => {
                const {
                    &[
                        p("Modo (0:Add, 1:Sub, 2:Mul, 3:Inv)", 0.0, 3.0, 0.0),
                        p("Suavização (Feather)", 0.0, 100.0, 0.0),
                        p("Opacidade", 0.0, 1.0, 1.0),
                        p("Expansão", -100.0, 100.0, 0.0),
                        p("Inverter (0:Não, 1:Sim)", 0.0, 1.0, 0.0),
                    ]
                }
            }
            FxKind::WhiteBalance => {
                const {
                    &[
                        p("Neutro R", 0.05, 1.0, 1.0),
                        p("Neutro G", 0.05, 1.0, 1.0),
                        p("Neutro B", 0.05, 1.0, 1.0),
                        p("Intensidade", 0.0, 1.0, 1.0),
                    ]
                }
            }
            FxKind::ColorBalance => {
                const {
                    &[
                        p("Ciano / Vermelho", -1.0, 1.0, 0.0),
                        p("Magenta / Verde", -1.0, 1.0, 0.0),
                        p("Amarelo / Azul", -1.0, 1.0, 0.0),
                        tg("Preservar luminância", 1.0),
                    ]
                }
            }
            FxKind::SaturationAdjust => {
                const {
                    &[
                        p("Saturação", 0.0, 3.0, 1.0),
                        p("Saturação nas sombras", 0.0, 3.0, 1.0),
                        p("Saturação nos realces", 0.0, 3.0, 1.0),
                    ]
                }
            }
            FxKind::ChannelBlend => {
                const {
                    &[
                        p("R ← R", -2.0, 2.0, 1.0),
                        p("R ← G", -2.0, 2.0, 0.0),
                        p("R ← B", -2.0, 2.0, 0.0),
                        p("G ← R", -2.0, 2.0, 0.0),
                        p("G ← G", -2.0, 2.0, 1.0),
                        p("G ← B", -2.0, 2.0, 0.0),
                        p("B ← R", -2.0, 2.0, 0.0),
                        p("B ← G", -2.0, 2.0, 0.0),
                        p("B ← B", -2.0, 2.0, 1.0),
                    ]
                }
            }
            FxKind::GradientMap => {
                const {
                    &[
                        p("Escuro R", 0.0, 1.0, 0.0),
                        p("Escuro G", 0.0, 1.0, 0.0),
                        p("Escuro B", 0.0, 1.0, 0.3),
                        p("Claro R", 0.0, 1.0, 1.0),
                        p("Claro G", 0.0, 1.0, 0.9),
                        p("Claro B", 0.0, 1.0, 0.6),
                        p("Intensidade", 0.0, 1.0, 1.0),
                    ]
                }
            }
            FxKind::Threshold => {
                const { &[p("Limiar", 0.0, 1.0, 0.5), p("Suavidade", 0.0, 0.5, 0.02)] }
            }
            FxKind::UnsharpMask => {
                const {
                    &[
                        p("Quantidade", 0.0, 5.0, 1.0),
                        p("Raio (%)", 0.05, 5.0, 0.5),
                        p("Limiar", 0.0, 1.0, 0.0),
                    ]
                }
            }
            FxKind::LinearBlur => {
                const {
                    &[
                        p("Distância (%)", 0.0, 10.0, 2.0),
                        p("Ângulo (graus)", -180.0, 180.0, 0.0),
                    ]
                }
            }
            FxKind::RadialBlur => {
                const {
                    &[
                        p("Quantidade", 0.0, 1.0, 0.2),
                        p("Centro X", 0.0, 1.0, 0.5),
                        p("Centro Y", 0.0, 1.0, 0.5),
                    ]
                }
            }
            FxKind::Median => const { &[p("Raio (px)", 1.0, 5.0, 1.0)] },
            FxKind::MinMax => const { &[tg("Máximo", 0.0), p("Raio (px)", 1.0, 10.0, 2.0)] },
            FxKind::Wave => {
                const {
                    &[
                        p("Amplitude (%)", 0.0, 10.0, 2.0),
                        p("Comprimento (%)", 1.0, 100.0, 20.0),
                        p("Fase (graus)", 0.0, 360.0, 0.0),
                        tg("Horizontal", 1.0),
                    ]
                }
            }
            FxKind::Swirl => {
                const {
                    &[
                        p("Ângulo (graus)", -720.0, 720.0, 180.0),
                        p("Raio", 0.05, 1.5, 0.5),
                    ]
                }
            }
            FxKind::Spherize => {
                const { &[p("Quantidade", -1.0, 1.0, 0.5), p("Raio", 0.05, 1.5, 0.5)] }
            }
            FxKind::PinchPunch => {
                const { &[p("Quantidade", -1.0, 1.0, 0.5), p("Raio", 0.05, 1.5, 0.5)] }
            }
            FxKind::OffsetWrap => {
                const {
                    &[
                        p("Deslocamento X (%)", -100.0, 100.0, 0.0),
                        p("Deslocamento Y (%)", -100.0, 100.0, 0.0),
                        tg("Repetir", 1.0),
                    ]
                }
            }
            FxKind::LensFlare => {
                const {
                    &[
                        p("Posição X", 0.0, 1.0, 0.3),
                        p("Posição Y", 0.0, 1.0, 0.3),
                        p("Intensidade", 0.0, 2.0, 1.0),
                        p("Tamanho", 0.01, 1.0, 0.2),
                    ]
                }
            }
            FxKind::LightRays => {
                const {
                    &[
                        p("Centro X", 0.0, 1.0, 0.5),
                        p("Centro Y", 0.0, 1.0, 0.5),
                        p("Comprimento", 0.0, 1.0, 0.4),
                        p("Intensidade", 0.0, 2.0, 0.8),
                        p("Limiar", 0.0, 1.0, 0.6),
                    ]
                }
            }
            FxKind::AddNoise => {
                const {
                    &[
                        p("Quantidade", 0.0, 1.0, 0.2),
                        tg("Monocromático", 0.0),
                        tg("Animado", 1.0),
                    ]
                }
            }
            FxKind::TvSimulator => {
                const {
                    &[
                        p("Linhas de varredura", 0.0, 1.0, 0.5),
                        p("Ruído", 0.0, 1.0, 0.1),
                        p("Separação RGB (%)", 0.0, 2.0, 0.2),
                        p("Vinheta", 0.0, 1.0, 0.3),
                    ]
                }
            }
            FxKind::FilmEffects => {
                const {
                    &[
                        p("Envelhecimento", 0.0, 1.0, 0.5),
                        p("Arranhões", 0.0, 1.0, 0.3),
                        p("Tremulação", 0.0, 1.0, 0.2),
                        p("Poeira", 0.0, 1.0, 0.2),
                    ]
                }
            }
            FxKind::Newsprint => {
                const {
                    &[
                        p("Tamanho do ponto (%)", 0.2, 5.0, 1.0),
                        p("Ângulo (graus)", -90.0, 90.0, 45.0),
                        tg("Colorido", 0.0),
                    ]
                }
            }
            FxKind::Border => {
                const {
                    &[
                        p("Espessura (%)", 0.0, 25.0, 3.0),
                        p("Cor R", 0.0, 1.0, 1.0),
                        p("Cor G", 0.0, 1.0, 1.0),
                        p("Cor B", 0.0, 1.0, 1.0),
                        p("Suavidade (%)", 0.0, 10.0, 0.0),
                    ]
                }
            }
            FxKind::BlackBarFill => {
                const {
                    &[
                        p("Desfoque (%)", 0.0, 10.0, 3.0),
                        p("Brilho do fundo", 0.0, 1.0, 0.8),
                        p("Limiar de preto", 0.0, 0.2, 0.03),
                    ]
                }
            }
            FxKind::PictureInPicture => {
                const {
                    &[
                        p("Posição X", 0.0, 1.0, 0.75),
                        p("Posição Y", 0.0, 1.0, 0.75),
                        p("Escala", 0.05, 1.0, 0.35),
                        p("Rotação (graus)", -180.0, 180.0, 0.0),
                        p("Borda (%)", 0.0, 5.0, 0.5),
                        // novos parâmetros vão no fim: projetos antigos recebem o padrão
                        p("Opacidade (%)", 0.0, 100.0, 100.0),
                        p("Largura (%)", 10.0, 400.0, 100.0),
                        p("Altura (%)", 10.0, 400.0, 100.0),
                        // modos do VEGAS Pro: forma fixa, paralelogramo (cisalhamento)
                        // e livre (cada canto deslocado da caixa, em fração do quadro)
                        p(
                            "Modo (0 forma fixa, 1 paralelogramo, 2 livre)",
                            0.0,
                            2.0,
                            0.0,
                        ),
                        p("Cisalhamento", -1.0, 1.0, 0.0),
                        p("Canto superior esquerdo X", -1.0, 1.0, 0.0),
                        p("Canto superior esquerdo Y", -1.0, 1.0, 0.0),
                        p("Canto superior direito X", -1.0, 1.0, 0.0),
                        p("Canto superior direito Y", -1.0, 1.0, 0.0),
                        p("Canto inferior direito X", -1.0, 1.0, 0.0),
                        p("Canto inferior direito Y", -1.0, 1.0, 0.0),
                        p("Canto inferior esquerdo X", -1.0, 1.0, 0.0),
                        p("Canto inferior esquerdo Y", -1.0, 1.0, 0.0),
                    ]
                }
            }
            FxKind::Crop => {
                const {
                    &[
                        // quanto sai de cada lado: arrastar uma alça mantém a
                        // oposta fixa (a âncora do VEGAS Pro)
                        p("Esquerda (%)", 0.0, 100.0, 0.0),
                        p("Topo (%)", 0.0, 100.0, 0.0),
                        p("Direita (%)", 0.0, 100.0, 0.0),
                        p("Base (%)", 0.0, 100.0, 0.0),
                        p("Deslocamento X", -1.0, 1.0, 0.0),
                        p("Deslocamento Y", -1.0, 1.0, 0.0),
                        p("Ângulo (graus)", -180.0, 180.0, 0.0),
                        p("Opacidade (%)", 0.0, 100.0, 100.0),
                    ]
                }
            }
            FxKind::CookieCutter => {
                const {
                    &[
                        p(
                            "Forma (0:Círculo, 1:Quadrado, 2:Losango, 3:Estrela)",
                            0.0,
                            3.0,
                            0.0,
                        ),
                        p("Tamanho", 0.0, 2.0, 0.5),
                        p("Centro X", 0.0, 1.0, 0.5),
                        p("Centro Y", 0.0, 1.0, 0.5),
                        p("Suavidade", 0.0, 0.3, 0.01),
                        tg("Inverter", 0.0),
                    ]
                }
            }
            FxKind::ColorCorrectorSecondary => {
                const {
                    &[
                        p("Matiz alvo (graus)", 0.0, 360.0, 0.0),
                        p("Largura do matiz", 5.0, 180.0, 45.0),
                        p("Rotação de matiz", -180.0, 180.0, 0.0),
                        p("Saturação", 0.0, 3.0, 1.0),
                        p("Ganho", 0.0, 2.0, 1.0),
                        tg("Inverter máscara", 0.0),
                    ]
                }
            }
            FxKind::LensCorrection => {
                const {
                    &[
                        p("Distorção K1", -1.0, 1.0, 0.0),
                        p("Distorção K2", -1.0, 1.0, 0.0),
                        p("Zoom", 0.5, 2.0, 1.0),
                        p("Centro X", 0.0, 1.0, 0.5),
                        p("Centro Y", 0.0, 1.0, 0.5),
                    ]
                }
            }
            FxKind::BumpMap => {
                const {
                    &[
                        p("Altura do relevo", 0.0, 5.0, 1.5),
                        p("Ângulo da luz (graus)", -180.0, 180.0, 45.0),
                        p("Ambiente", 0.0, 1.0, 0.5),
                        p("Mistura", 0.0, 1.0, 0.6),
                    ]
                }
            }
            FxKind::ConvolutionKernel => {
                const {
                    &[
                        p(
                            "Kernel (0:Nitidez, 1:Bordas, 2:Relevo, 3:Laplaciano, 4:Caixa)",
                            0.0,
                            4.0,
                            0.0,
                        ),
                        p("Intensidade", 0.0, 2.0, 1.0),
                        p("Mistura", 0.0, 1.0, 1.0),
                    ]
                }
            }
            FxKind::Deform => {
                const {
                    &[
                        p("Curvatura X", -1.0, 1.0, 0.0),
                        p("Curvatura Y", -1.0, 1.0, 0.0),
                        p("Cisalhamento X", -1.0, 1.0, 0.0),
                        p("Cisalhamento Y", -1.0, 1.0, 0.0),
                        p("Comprimir X", -0.8, 0.8, 0.0),
                        p("Comprimir Y", -0.8, 0.8, 0.0),
                    ]
                }
            }
            FxKind::Denoise => {
                const {
                    &[
                        p("Intensidade", 0.0, 1.0, 0.4),
                        p("Raio (px)", 1.0, 5.0, 2.0),
                        p("Preservar bordas", 0.02, 0.5, 0.12),
                    ]
                }
            }
            FxKind::QuickBlur => {
                const {
                    &[
                        p("Raio H (%)", 0.0, 10.0, 1.5),
                        p("Raio V (%)", 0.0, 10.0, 1.5),
                    ]
                }
            }
            FxKind::RadialPixelate => {
                const {
                    &[
                        p("Setores angulares", 4.0, 128.0, 24.0),
                        p("Anéis radiais", 4.0, 128.0, 16.0),
                        p("Centro X", 0.0, 1.0, 0.5),
                        p("Centro Y", 0.0, 1.0, 0.5),
                    ]
                }
            }
            FxKind::MaskGenerator => {
                const {
                    &[
                        p(
                            "Canal (0:Luminância, 1:Vermelho, 2:Verde, 3:Azul)",
                            0.0,
                            3.0,
                            0.0,
                        ),
                        p("Limiar mínimo", 0.0, 1.0, 0.2),
                        p("Limiar máximo", 0.0, 1.0, 0.8),
                        tg("Inverter", 0.0),
                    ]
                }
            }
            FxKind::MotionBlur => {
                const {
                    &[
                        p("Ângulo (graus)", -180.0, 180.0, 0.0),
                        p("Comprimento (%)", 0.0, 15.0, 2.5),
                        p("Amostras", 3.0, 21.0, 9.0),
                    ]
                }
            }
            FxKind::TinyPlanet => {
                const {
                    &[
                        p("Zoom", 0.2, 4.0, 1.0),
                        p("Rotação (graus)", -180.0, 180.0, 0.0),
                        p("Inclinação", -1.0, 1.0, 0.0),
                        tg("Inverter polo", 0.0),
                    ]
                }
            }
            FxKind::AutoLooks => {
                const {
                    &[
                        p(
                            "Estilo (0:Cinema, 1:Teal/Orange, 2:Vintage, 3:Noir, 4:Bleach, 5:Pôr do Sol)",
                            0.0,
                            5.0,
                            0.0,
                        ),
                        p("Intensidade", 0.0, 1.0, 0.75),
                    ]
                }
            }
            FxKind::Timecode => {
                const {
                    &[
                        p("Posição X (%)", 0.0, 100.0, 50.0),
                        p("Posição Y (%)", 0.0, 100.0, 88.0),
                        p("Escala (%)", 25.0, 400.0, 100.0),
                        p("Fundo (%)", 0.0, 100.0, 70.0),
                        tg("Drop-Frame", 0.0),
                    ]
                }
            }
            FxKind::BlackRestore => {
                const { &[p("Limiar", 0.0, 0.5, 0.08), p("Suavidade", 0.01, 0.5, 0.08)] }
            }
            FxKind::BroadcastColors => {
                const {
                    &[
                        p("Luma mín.", 0.0, 0.25, 0.0627),
                        p("Luma máx.", 0.75, 1.0, 0.9216),
                        p("Chroma máx.", 0.5, 1.2, 1.0),
                    ]
                }
            }
            FxKind::ColorCurves => {
                const {
                    &[
                        p("Sombras", -0.5, 0.5, 0.0),
                        p("Meios-tons", -0.5, 0.5, 0.0),
                        p("Realces", -0.5, 0.5, 0.0),
                        p("Contraste", -1.0, 1.0, 0.0),
                    ]
                }
            }
            FxKind::LabAdjust => {
                const {
                    &[
                        p("Luminosidade", -0.5, 0.5, 0.0),
                        p("Eixo a (Verde-Magenta)", -0.5, 0.5, 0.0),
                        p("Eixo b (Azul-Amarelo)", -0.5, 0.5, 0.0),
                    ]
                }
            }
            FxKind::SoftContrast => {
                const {
                    &[
                        p("Contraste", 0.0, 1.0, 0.45),
                        p("Brilho", -0.5, 0.5, 0.0),
                        p("Vinheta", 0.0, 1.0, 0.25),
                    ]
                }
            }
            FxKind::ChromaBlur => const { &[p("Raio", 0.0, 20.0, 4.0)] },
            FxKind::Starburst => {
                const {
                    &[
                        p("Limiar", 0.2, 0.99, 0.78),
                        p("Intensidade", 0.0, 2.0, 0.8),
                        p("Pontas", 2.0, 8.0, 4.0),
                        p("Ângulo (°)", 0.0, 180.0, 30.0),
                    ]
                }
            }
            FxKind::Glint => {
                const {
                    &[
                        p("Limiar", 0.2, 0.99, 0.8),
                        p("Intensidade", 0.0, 2.0, 0.7),
                        p("Espalhamento", 2.0, 40.0, 14.0),
                    ]
                }
            }
            FxKind::Defocus => {
                const {
                    &[
                        p("Raio", 0.0, 20.0, 5.0),
                        p("Brilho de bokeh", 0.0, 2.0, 0.5),
                    ]
                }
            }
            FxKind::DirectionalBlur => {
                const {
                    &[
                        p("Intensidade", 0.0, 40.0, 10.0),
                        p("Ângulo (°)", 0.0, 360.0, 0.0),
                    ]
                }
            }
            FxKind::ChromaticAberration => {
                const {
                    &[
                        p("Intensidade", 0.0, 1.0, 0.4),
                        p("Deslocamento R", -20.0, 20.0, 4.0),
                        p("Deslocamento B", -20.0, 20.0, -4.0),
                    ]
                }
            }
            FxKind::Glitch => {
                const {
                    &[
                        p("Intensidade", 0.0, 1.0, 0.45),
                        p("Blocos", 2.0, 48.0, 14.0),
                        p("Separação RGB", 0.0, 30.0, 6.0),
                        p("Semente", 0.0, 1000.0, 1.0),
                    ]
                }
            }
            FxKind::Halftone => {
                const {
                    &[
                        p("Tamanho do ponto", 2.0, 24.0, 6.0),
                        p("Ângulo (°)", 0.0, 90.0, 45.0),
                        p("Mistura", 0.0, 1.0, 1.0),
                    ]
                }
            }
            FxKind::Gain => const { &[p("Ganho (dB)", -60.0, 24.0, 0.0)] },
            FxKind::ParametricEq => {
                const {
                    &[
                        p("Graves freq. (Hz)", 20.0, 1000.0, 100.0),
                        p("Graves ganho (dB)", -24.0, 24.0, 0.0),
                        p("Médios freq. (Hz)", 200.0, 8000.0, 1000.0),
                        p("Médios ganho (dB)", -24.0, 24.0, 0.0),
                        p("Médios Q", 0.1, 10.0, 1.0),
                        p("Agudos freq. (Hz)", 1000.0, 20000.0, 8000.0),
                        p("Agudos ganho (dB)", -24.0, 24.0, 0.0),
                    ]
                }
            }
            FxKind::HighPass => {
                const {
                    &[
                        p("Frequência (Hz)", 20.0, 5000.0, 80.0),
                        p("Q", 0.3, 5.0, 0.707),
                    ]
                }
            }
            FxKind::LowPass => {
                const {
                    &[
                        p("Frequência (Hz)", 200.0, 20000.0, 8000.0),
                        p("Q", 0.3, 5.0, 0.707),
                    ]
                }
            }
            FxKind::Compressor => {
                const {
                    &[
                        p("Limiar (dB)", -60.0, 0.0, -18.0),
                        p("Razão", 1.0, 20.0, 4.0),
                        p("Ataque (ms)", 0.1, 200.0, 10.0),
                        p("Liberação (ms)", 5.0, 2000.0, 150.0),
                        p("Ganho de saída (dB)", 0.0, 24.0, 0.0),
                    ]
                }
            }
            FxKind::NoiseGate => {
                const {
                    &[
                        p("Limiar (dB)", -90.0, 0.0, -50.0),
                        p("Ataque (ms)", 0.1, 100.0, 2.0),
                        p("Liberação (ms)", 5.0, 2000.0, 100.0),
                    ]
                }
            }
            FxKind::Delay => {
                const {
                    &[
                        p("Tempo (ms)", 1.0, 2000.0, 350.0),
                        p("Realimentação", 0.0, 0.95, 0.35),
                        p("Mix", 0.0, 1.0, 0.3),
                    ]
                }
            }
            FxKind::Reverb => {
                const {
                    &[
                        p("Tamanho da sala", 0.0, 1.0, 0.6),
                        p("Amortecimento", 0.0, 1.0, 0.5),
                        p("Largura", 0.0, 1.0, 1.0),
                        p("Mix", 0.0, 1.0, 0.25),
                    ]
                }
            }
            FxKind::Chorus => {
                const {
                    &[
                        p("Taxa (Hz)", 0.05, 5.0, 0.8),
                        p("Profundidade (ms)", 0.0, 20.0, 5.0),
                        p("Mix", 0.0, 1.0, 0.4),
                    ]
                }
            }
            FxKind::Distortion => const { &[p("Drive", 1.0, 50.0, 5.0), p("Mix", 0.0, 1.0, 1.0)] },
            FxKind::DeHummer => {
                const {
                    &[
                        p("Frequência da rede (Hz)", 40.0, 70.0, 60.0),
                        p("Harmônicos", 1.0, 8.0, 4.0),
                        p("Q", 5.0, 60.0, 30.0),
                    ]
                }
            }
            FxKind::Limiter => {
                const {
                    &[
                        p("Ataque (ms)", 0.5, 50.0, 5.0),
                        p("Liberação (ms)", 10.0, 1000.0, 100.0),
                        p("Drive (dB)", -12.0, 24.0, 0.0),
                        p("Teto (dB)", -24.0, 0.0, -0.3),
                    ]
                }
            }
        }
    }
}

/// Parâmetro de efeito animável por keyframes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnimParam {
    pub value: f32,
    /// (tempo local em ticks, valor). Vazio = valor constante.
    #[serde(default)]
    pub keys: Vec<(Ticks, f32)>,
    /// Curvas de interpolação por quadro-chave até o próximo.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub curves: Vec<Curve>,
    /// Interpolação temporal Bézier por quadro-chave (paralelo a `keys`;
    /// vazio ou `None` = só a curva do VEGAS).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub eases: Vec<Option<KeyEase>>,
    /// Animação desativada sem apagar os quadros-chave (botão da linha na faixa):
    /// o parâmetro usa o valor do primeiro quadro-chave, como o VEGAS ("automation ignored").
    #[serde(default, skip_serializing_if = "is_false")]
    pub bypassed: bool,
}

impl AnimParam {
    pub fn eval(&self, t: Ticks) -> f32 {
        if self.keys.is_empty() {
            return self.value;
        }
        if self.bypassed {
            return self.value;
        }
        let k = &self.keys;
        if t <= k[0].0 {
            return k[0].1;
        }
        let eased = self.has_ease();
        for (i, w) in k.windows(2).enumerate() {
            if t >= w[0].0 && t < w[1].0 {
                let x = Ticks::lerp_factor(t, w[0].0, w[1].0);
                let curve = self.curves.get(i).copied().unwrap_or(Curve::Linear);
                let shaped_x = if eased {
                    neoveg_common::ease::segment_progress(&self.ease_keys(), i, curve, x)
                        .clamp(-1.0, 2.0)
                } else {
                    curve.shape(x)
                };
                return w[0].1 + (w[1].1 - w[0].1) * shaped_x;
            }
        }
        k.last().map(|x| x.1).unwrap_or(self.value)
    }

    /// Algum quadro-chave usa interpolação temporal Bézier.
    pub fn has_ease(&self) -> bool {
        self.eases.iter().take(self.keys.len()).any(Option::is_some)
    }

    /// Visão dos quadros-chave para o resolvedor de alças Bézier.
    pub fn ease_keys(&self) -> Vec<neoveg_common::ease::EaseKey> {
        self.keys
            .iter()
            .enumerate()
            .map(|(i, k)| neoveg_common::ease::EaseKey {
                t: k.0,
                scalar: Some(k.1),
                ease: self.eases.get(i).copied().flatten(),
            })
            .collect()
    }

    /// Bézier do quadro-chave de índice `i`.
    pub fn ease_index(&self, i: usize) -> Option<KeyEase> {
        self.eases.get(i).copied().flatten()
    }

    /// Grava o Bézier do quadro-chave de índice `i` (`None` volta à curva
    /// do VEGAS). No Bézier contínuo, `edited_out` diz qual alça foi mexida.
    /// Índice inválido: `false`.
    pub fn set_ease_index(&mut self, i: usize, ease: Option<KeyEase>, edited_out: bool) -> bool {
        if i >= self.keys.len() {
            return false;
        }
        let keys = self.ease_keys();
        self.eases.resize(self.keys.len(), None);
        if let Some(slot) = self.eases.get_mut(i) {
            *slot = ease.map(|e| neoveg_common::ease::enforce_continuous(&keys, i, e, edited_out));
        }
        if ease.is_some() && self.curves.get(i) == Some(&Curve::Hold) {
            if let Some(c) = self.curves.get_mut(i) {
                *c = Curve::Linear;
            }
        }
        if self.eases.iter().all(Option::is_none) {
            self.eases.clear();
        }
        true
    }

    /// Bézier do quadro-chave perto de `t`.
    pub fn ease_at(&self, t: Ticks, tol: Ticks) -> Option<KeyEase> {
        let i = self.keys.iter().position(|k| k.0.abs_diff(t) <= tol)?;
        self.ease_index(i)
    }

    /// Grava o Bézier do quadro-chave perto de `t`.
    pub fn set_ease(&mut self, t: Ticks, ease: Option<KeyEase>, tol: Ticks) -> bool {
        let Some(i) = self.keys.iter().position(|k| k.0.abs_diff(t) <= tol) else {
            return false;
        };
        self.set_ease_index(i, ease, false)
    }

    /// Remove todos os quadros-chave (e as curvas e alças deles).
    pub fn clear_keys(&mut self) {
        self.keys.clear();
        self.curves.clear();
        self.eases.clear();
    }

    /// Valor editado pelo usuário no tempo `t`. Com a animação ligada, grava o quadro-chave
    /// nesse tempo. Sem quadros-chave, ou com a animação desativada, muda o valor fixo e não
    /// toca nos quadros-chave (eles ficam como estavam para quando a animação voltar).
    pub fn edit_at(&mut self, t: Ticks, v: f32, tol: Ticks) {
        if self.keys.is_empty() || self.bypassed {
            self.value = v;
        } else {
            self.set_key(t, v, tol);
        }
    }

    /// Liga ou desliga a desativação da animação. Ao desativar, o valor fixo começa no do
    /// primeiro quadro-chave.
    pub fn set_bypassed(&mut self, on: bool) {
        if on && !self.bypassed {
            if let Some(k) = self.keys.first() {
                self.value = k.1;
            }
        }
        self.bypassed = on;
    }

    pub fn set_key(&mut self, t: Ticks, v: f32, tol: Ticks) {
        if let Some(k) = self.keys.iter_mut().find(|k| k.0.abs_diff(t) <= tol) {
            k.1 = v;
        } else {
            let at = self.keys.partition_point(|k| k.0 < t);
            self.keys.insert(at, (t, v));
            if !self.curves.is_empty() {
                let insert_at = at.min(self.curves.len());
                self.curves.insert(insert_at, Curve::Linear);
            }
            if !self.eases.is_empty() {
                let insert_at = at.min(self.eases.len());
                self.eases.insert(insert_at, None);
            }
        }
    }

    pub fn curve_at(&self, t: Ticks, tol: Ticks) -> Option<Curve> {
        let i = self.keys.iter().position(|k| k.0.abs_diff(t) <= tol)?;
        Some(self.curves.get(i).copied().unwrap_or(Curve::Linear))
    }

    pub fn set_curve(&mut self, t: Ticks, curve: Curve, tol: Ticks) -> bool {
        let Some(i) = self.keys.iter().position(|k| k.0.abs_diff(t) <= tol) else {
            return false;
        };
        while self.curves.len() < self.keys.len() {
            self.curves.push(Curve::Linear);
        }
        if let Some(c) = self.curves.get_mut(i) {
            *c = curve;
        }
        if self.curves.iter().all(|&c| c == Curve::Linear) {
            self.curves.clear();
        }
        // escolher uma curva do VEGAS desliga o Bézier desse quadro-chave
        if let Some(e) = self.eases.get_mut(i) {
            *e = None;
        }
        if self.eases.iter().all(Option::is_none) {
            self.eases.clear();
        }
        true
    }

    pub fn remove_key_near(&mut self, t: Ticks, tol: Ticks) -> Option<f32> {
        let mut last = None;
        let mut i = 0;
        while i < self.keys.len() {
            if self.keys.get(i).is_some_and(|k| k.0.abs_diff(t) <= tol) {
                last = Some(self.keys.remove(i).1);
                if i < self.curves.len() {
                    self.curves.remove(i);
                }
                if i < self.eases.len() {
                    self.eases.remove(i);
                }
            } else {
                i += 1;
            }
        }
        if self.curves.iter().all(|&c| c == Curve::Linear) {
            self.curves.clear();
        }
        if self.eases.iter().all(Option::is_none) {
            self.eases.clear();
        }
        last
    }

    pub fn retime(&mut self, anchor: Ticks, target: Ticks, tol: Ticks) {
        let mut pairs: Vec<((Ticks, f32), Curve, Option<KeyEase>)> = self
            .keys
            .iter()
            .enumerate()
            .map(|(i, &k)| {
                let c = self.curves.get(i).copied().unwrap_or(Curve::Linear);
                let t = if k.0.abs_diff(anchor) <= tol {
                    target
                } else {
                    k.0
                };
                ((t, k.1), c, self.eases.get(i).copied().flatten())
            })
            .collect();
        pairs.sort_by_key(|p| (p.0).0);
        self.keys = pairs.iter().map(|p| p.0).collect();
        self.eases = if pairs.iter().any(|p| p.2.is_some()) {
            pairs.iter().map(|p| p.2).collect()
        } else {
            Vec::new()
        };
        if self.curves.is_empty() && pairs.iter().all(|p| p.1 == Curve::Linear) {
            // mantém vazio
        } else {
            self.curves = pairs.iter().map(|p| p.1).collect();
            if self.curves.iter().all(|&c| c == Curve::Linear) {
                self.curves.clear();
            }
        }
    }
}

/// Curvas RGB, bandas HSL, LUT (.cube ou predefinida), Rodas RL e Utilitários
/// para Color Grading (VEGAS Pro 21/2026).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorGradeCurves {
    /// Caminho para arquivo `.cube` externo ou `"builtin:<nome>"` (`"builtin:rec709"`, etc.).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lut_path: Option<String>,
    /// Intensidade de mistura da LUT (`0.0..=1.0`).
    pub lut_strength: f32,
    /// Curva Master (luminância), pontos `(x, y)` em `[0..1]`. Vazio = identidade.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub master: Vec<[f32; 2]>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub red: Vec<[f32; 2]>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub green: Vec<[f32; 2]>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub blue: Vec<[f32; 2]>,
    /// 6 setores HSL (Vermelho, Amarelo, Verde, Ciano, Azul, Magenta): `[matiz (-0.5..0.5), sat (-1..1), lum (-1..1)]`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hsl_bands: Vec<[f32; 3]>,
    /// Curva Luminância × Saturação: `x` é o brilho do pixel, `y` a saturação
    /// (`0.5` = sem mudança, `0` = cinza, `1` = o dobro). Vazio = desligada.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub luma_sat: Vec<[f32; 2]>,
    /// Rodas de Cor com Limite de Faixa (RL Color Wheels — VEGAS 2026): `[r, g, b, lum]` em `-1..1`.
    #[serde(default)]
    pub rl_shadows: [f32; 4],
    #[serde(default)]
    pub rl_midtones: [f32; 4],
    #[serde(default)]
    pub rl_highlights: [f32; 4],
    #[serde(default)]
    pub rl_offset: [f32; 4],
    /// Limiar de sombras das Rodas RL (`0.05..=0.60`, padrão `0.33`).
    #[serde(default = "default_rl_shadow_thresh")]
    pub rl_shadow_thresh: f32,
    /// Limiar de realces das Rodas RL (`0.40..=0.95`, padrão `0.67`).
    #[serde(default = "default_rl_highlight_thresh")]
    pub rl_highlight_thresh: f32,
    /// Seção *Utilitários* do painel Color Grading 2026.
    #[serde(default)]
    pub exposure: f32,
    #[serde(default)]
    pub contrast: f32,
    #[serde(default)]
    pub saturation: f32,
    #[serde(default)]
    pub temperature: f32,
    #[serde(default)]
    pub tint: f32,
}

fn default_rl_shadow_thresh() -> f32 {
    0.33
}

fn default_rl_highlight_thresh() -> f32 {
    0.67
}

impl Default for ColorGradeCurves {
    fn default() -> Self {
        Self {
            lut_path: None,
            lut_strength: 1.0,
            master: Vec::new(),
            red: Vec::new(),
            green: Vec::new(),
            blue: Vec::new(),
            hsl_bands: Vec::new(),
            luma_sat: Vec::new(),
            rl_shadows: [0.0; 4],
            rl_midtones: [0.0; 4],
            rl_highlights: [0.0; 4],
            rl_offset: [0.0; 4],
            rl_shadow_thresh: default_rl_shadow_thresh(),
            rl_highlight_thresh: default_rl_highlight_thresh(),
            exposure: 0.0,
            contrast: 0.0,
            saturation: 0.0,
            temperature: 0.0,
            tint: 0.0,
        }
    }
}

impl ColorGradeCurves {
    pub const BUILTIN_LUTS: [(&'static str, &'static str); 4] = [
        ("builtin:rec709", "Câmera: Log -> Rec.709"),
        ("builtin:teal_orange", "Look: Cinema Teal & Orange"),
        ("builtin:film_cool", "Look: Película Fria"),
        ("builtin:mono_film", "Look: P&B Contraste Fílmico"),
    ];

    pub const HSL_BAND_NAMES: [&'static str; 6] =
        ["Vermelho", "Amarelo", "Verde", "Ciano", "Azul", "Magenta"];

    pub fn default_curve() -> Vec<[f32; 2]> {
        vec![[0.0, 0.0], [0.5, 0.5], [1.0, 1.0]]
    }

    /// Curva Luminância × Saturação neutra: reta em `0.5`.
    pub fn default_luma_sat() -> Vec<[f32; 2]> {
        vec![[0.0, 0.5], [0.5, 0.5], [1.0, 0.5]]
    }

    pub fn default_hsl_bands() -> Vec<[f32; 3]> {
        vec![[0.0, 0.0, 0.0]; 6]
    }

    pub fn sanitize(&mut self) {
        let fin = |v: f32, d: f32| if v.is_finite() { v } else { d };
        self.lut_strength = fin(self.lut_strength, 1.0).clamp(0.0, 1.0);
        if self
            .lut_path
            .as_ref()
            .is_some_and(|p| p.trim().is_empty() || p.len() > 1024 || p.contains('\0'))
        {
            self.lut_path = None;
        }
        let clean_curve = |pts: &mut Vec<[f32; 2]>| {
            pts.truncate(32);
            for pt in pts.iter_mut() {
                pt[0] = fin(pt[0], 0.0).clamp(0.0, 1.0);
                pt[1] = fin(pt[1], 0.0).clamp(0.0, 1.0);
            }
            pts.sort_by(|a, b| a[0].total_cmp(&b[0]));
        };
        clean_curve(&mut self.master);
        clean_curve(&mut self.red);
        clean_curve(&mut self.green);
        clean_curve(&mut self.blue);
        clean_curve(&mut self.luma_sat);
        self.hsl_bands.truncate(6);
        for b in &mut self.hsl_bands {
            b[0] = fin(b[0], 0.0).clamp(-0.5, 0.5);
            b[1] = fin(b[1], 0.0).clamp(-1.0, 1.0);
            b[2] = fin(b[2], 0.0).clamp(-1.0, 1.0);
        }
        for w in [
            &mut self.rl_shadows,
            &mut self.rl_midtones,
            &mut self.rl_highlights,
            &mut self.rl_offset,
        ] {
            for x in w.iter_mut() {
                *x = fin(*x, 0.0).clamp(-1.0, 1.0);
            }
        }
        self.rl_shadow_thresh = fin(self.rl_shadow_thresh, 0.33).clamp(0.05, 0.60);
        self.rl_highlight_thresh = fin(self.rl_highlight_thresh, 0.67).clamp(0.40, 0.95);
        if self.rl_highlight_thresh < self.rl_shadow_thresh + 0.05 {
            self.rl_highlight_thresh = (self.rl_shadow_thresh + 0.05).min(0.95);
        }
        self.exposure = fin(self.exposure, 0.0).clamp(-3.0, 3.0);
        self.contrast = fin(self.contrast, 0.0).clamp(-1.0, 1.0);
        self.saturation = fin(self.saturation, 0.0).clamp(-1.0, 1.0);
        self.temperature = fin(self.temperature, 0.0).clamp(-1.0, 1.0);
        self.tint = fin(self.tint, 0.0).clamp(-1.0, 1.0);
    }

    pub fn has_rl_edits(&self) -> bool {
        [
            self.rl_shadows,
            self.rl_midtones,
            self.rl_highlights,
            self.rl_offset,
        ]
        .iter()
        .any(|w| w.iter().any(|v| v.abs() > 1e-4))
    }

    pub fn has_utility_edits(&self) -> bool {
        self.exposure.abs() > 1e-4
            || self.contrast.abs() > 1e-4
            || self.saturation.abs() > 1e-4
            || self.temperature.abs() > 1e-4
            || self.tint.abs() > 1e-4
    }

    /// Avalia uma curva linear por partes em `x in [0..1]`; curva vazia devolve `x`.
    pub fn eval_curve(pts: &[[f32; 2]], x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        if pts.is_empty() {
            return x;
        }
        if pts.len() == 1 {
            return pts[0][1].clamp(0.0, 1.0);
        }
        if x <= pts[0][0] {
            return pts[0][1].clamp(0.0, 1.0);
        }
        for w in pts.windows(2) {
            if x <= w[1][0] {
                let span = (w[1][0] - w[0][0]).max(1e-5);
                let t = ((x - w[0][0]) / span).clamp(0.0, 1.0);
                return (w[0][1] + (w[1][1] - w[0][1]) * t).clamp(0.0, 1.0);
            }
        }
        pts.last().map(|p| p[1].clamp(0.0, 1.0)).unwrap_or(x)
    }

    pub fn is_identity(&self) -> bool {
        self.lut_path.is_none()
            && self.master.is_empty()
            && self.red.is_empty()
            && self.green.is_empty()
            && self.blue.is_empty()
            && self.luma_sat.is_empty()
            && self
                .hsl_bands
                .iter()
                .all(|b| b[0].abs() < 1e-4 && b[1].abs() < 1e-4 && b[2].abs() < 1e-4)
            && !self.has_rl_edits()
            && !self.has_utility_edits()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FxInstance {
    pub id: Id,
    pub kind: FxKind,
    #[serde(default = "yes")]
    pub enabled: bool,
    pub params: Vec<AnimParam>,
    /// Só em `FxKind::Ofx`: o plug-in OFX e os valores dos parâmetros dele.
    #[serde(default)]
    pub ofx: Option<OfxFxRef>,
    /// Só em `FxKind::Vst3`: o plug-in VST3 e os valores dos parâmetros dele.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vst3: Option<Vst3FxRef>,
    /// Curvas RGB/HSL e LUT (.cube) para `FxKind::ColorCorrector`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_grade: Option<Box<ColorGradeCurves>>,
    /// Dados e quadros-chave para `FxKind::BezierMasking`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bezier_mask: Option<Box<crate::mask::BezierMaskData>>,
}

impl FxInstance {
    pub fn new(kind: FxKind) -> Self {
        let bezier_mask = if kind == FxKind::BezierMasking {
            Some(Box::new(crate::mask::BezierMaskData::default()))
        } else {
            None
        };
        FxInstance {
            id: new_id(),
            kind,
            enabled: true,
            params: kind
                .params()
                .iter()
                .map(|s| AnimParam {
                    value: s.default,
                    keys: vec![],
                    curves: vec![],
                    eases: vec![],
                    bypassed: false,
                })
                .collect(),
            ofx: None,
            vst3: None,
            color_grade: None,
            bezier_mask,
        }
    }

    /// Efeito OFX de terceiros (`binary` + `plugin_id`), com os parâmetros padrão.
    pub fn new_ofx(binary: &str, plugin_id: &str, label: &str) -> Self {
        let mut f = FxInstance::new(FxKind::Ofx);
        f.ofx = Some(OfxFxRef {
            binary: binary.into(),
            plugin_id: plugin_id.into(),
            label: label.into(),
            params: vec![],
        });
        f
    }

    /// Efeito de áudio VST3 de terceiros (`binary` + classe), com os
    /// parâmetros no padrão do plug-in.
    pub fn new_vst3(binary: &str, class_id: &str, label: &str) -> Self {
        Self::new_vst3_with_kind(binary, class_id, label, false)
    }

    pub fn new_vst3_with_kind(
        binary: &str,
        class_id: &str,
        label: &str,
        is_instrument: bool,
    ) -> Self {
        let mut f = FxInstance::new(FxKind::Vst3);
        f.vst3 = Some(Vst3FxRef {
            binary: binary.into(),
            class_id: class_id.into(),
            label: label.into(),
            params: vec![],
            state: None,
            is_instrument,
        });
        f
    }

    /// Nome para exibição (rótulo do plug-in externo ou nome nativo).
    pub fn display_name(&self) -> String {
        match (&self.ofx, &self.vst3, self.kind) {
            (Some(o), _, FxKind::Ofx) if !o.label.is_empty() => o.label.clone(),
            (Some(o), _, FxKind::Ofx) => o.plugin_id.clone(),
            (_, Some(v), FxKind::Vst3) if !v.label.is_empty() => v.label.clone(),
            (_, Some(v), FxKind::Vst3) => v.class_id.clone(),
            _ => self.kind.name().to_string(),
        }
    }
    /// Valores de todos os parâmetros no tempo local `t`, sempre dentro da
    /// faixa declarada (valores vindos de arquivo são hostis: §0.4).
    pub fn values(&self, t: Ticks) -> Vec<f32> {
        self.kind
            .params()
            .iter()
            .enumerate()
            .map(|(i, spec)| {
                let v = self
                    .params
                    .get(i)
                    .map(|p| p.eval(t))
                    .unwrap_or(spec.default);
                if v.is_finite() {
                    crate::util::clampf(v, spec.min, spec.max)
                } else {
                    spec.default
                }
            })
            .collect()
    }
    /// Copia com novo id (para colar/duplicar).
    pub fn duplicate(&self) -> Self {
        let mut f = self.clone();
        f.id = new_id();
        f
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct MasterBus {
    #[serde(default)]
    pub volume_db: f32,
    #[serde(default)]
    pub mute: bool,
    #[serde(default)]
    pub fx: Vec<FxInstance>,
    /// Efeitos de saída de vídeo (Video Output FX).
    #[serde(default)]
    pub video_fx: Vec<FxInstance>,
    /// Envelopes da *Trilha do Barramento de Vídeo* (*Video Bus Track*, `Ctrl+Shift+B`):
    /// `EnvKind::Opacity`, `EnvKind::FadeToColor` e `EnvKind::MotionBlur`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub video_envelopes: Vec<Envelope>,
}

impl MasterBus {
    pub fn video_envelope(&self, kind: EnvKind) -> Option<&Envelope> {
        self.video_envelopes.iter().find(|e| e.kind == kind)
    }

    pub fn video_env_value(&self, kind: EnvKind, t: Ticks) -> f32 {
        self.video_envelope(kind)
            .map(|e| e.eval(t))
            .unwrap_or_else(|| kind.default_value())
    }
}

/// Tipo de marcador na timeline (padrão, faixa/índice de CD ou comando, pp. 131, 495, 725).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum MarkerKind {
    #[default]
    Standard,
    CdTrack,
    CdIndex,
    Command,
}

impl MarkerKind {
    pub const ALL: [MarkerKind; 4] = [
        MarkerKind::Standard,
        MarkerKind::CdTrack,
        MarkerKind::CdIndex,
        MarkerKind::Command,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MarkerKind::Standard => "Marcador padrão",
            MarkerKind::CdTrack => "Faixa de CD de áudio",
            MarkerKind::CdIndex => "Índice de CD de áudio",
            MarkerKind::Command => "Marcador de comando",
        }
    }

    pub fn short_prefix(self) -> &'static str {
        match self {
            MarkerKind::Standard => "",
            MarkerKind::CdTrack => "CD",
            MarkerKind::CdIndex => "IDX",
            MarkerKind::Command => "CMD",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Marker {
    pub id: Id,
    pub t: Ticks,
    pub label: String,
    pub kind: MarkerKind,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub command_type: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub command_arg: String,
}

impl Marker {
    pub fn new(t: Ticks, kind: MarkerKind, label: impl Into<String>) -> Self {
        Self {
            id: new_id(),
            t,
            label: label.into(),
            kind,
            command_type: String::new(),
            command_arg: String::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Region {
    pub id: Id,
    pub start: Ticks,
    pub end: Ticks,
    pub label: String,
}

// ---------------------------------------------------------------------------
// Utilidades
// ---------------------------------------------------------------------------

pub fn db_to_lin(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

pub fn lin_to_db(v: f32) -> f32 {
    if v <= 1e-9 {
        -120.0
    } else {
        20.0 * v.log10()
    }
}

#[cfg(test)]
mod env_points_tests {
    use super::*;

    fn pt(s: i64, v: f32) -> EnvPoint {
        EnvPoint {
            t: Ticks::from_secs_i64(s),
            v,
            curve: Curve::Linear,
            smoothness: 0.0,
        }
    }

    /// Pontos selecionados andam juntos; o tempo para antes do vizinho não
    /// selecionado e de zero; o valor fica na faixa do envelope.
    #[test]
    fn move_env_points_respeita_vizinhos_e_limites() {
        let secs = Ticks::from_secs_i64;
        let mut pts = vec![pt(0, 0.0), pt(2, 0.0), pt(3, 0.5), pt(6, 0.0)];
        let sel = [1, 2];
        let orig = [(secs(2), 0.0), (secs(3), 0.5)];
        let gap = Ticks::from_raw(1);
        move_env_points(&mut pts, EnvKind::Pan, &sel, &orig, secs(1), 0.25, gap);
        assert_eq!((pts[1].t, pts[2].t), (secs(3), secs(4)));
        assert!((pts[1].v - 0.5).abs() < 1e-5 && (pts[2].v - 1.0).abs() < 1e-5);
        // para encostado no vizinho da direita (6 s), sem passar
        move_env_points(&mut pts, EnvKind::Pan, &sel, &orig, secs(10), 0.0, gap);
        assert_eq!(pts[2].t, secs(6) - gap);
        assert_eq!(pts[2].t - pts[1].t, secs(1), "a distância entre eles fica");
        // e no da esquerda (0 s)
        move_env_points(&mut pts, EnvKind::Pan, &sel, &orig, secs(-10), -5.0, gap);
        assert_eq!(pts[1].t, gap);
        assert_eq!((pts[1].v, pts[2].v), (-1.0, -1.0), "o valor fica na faixa");
        // seleção vazia ou desencontrada não mexe
        let before: Vec<_> = pts.iter().map(|p| p.t).collect();
        move_env_points(&mut pts, EnvKind::Pan, &[1], &[], secs(1), 0.0, gap);
        assert_eq!(pts.iter().map(|p| p.t).collect::<Vec<_>>(), before);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing_a_bypassed_parameter_changes_its_fixed_value_not_its_keyframes() {
        let mut p = AnimParam {
            value: 0.0,
            keys: vec![(Ticks::ZERO, 0.75), (Ticks::from_raw(100), 0.30)],
            curves: vec![],
            eases: vec![],
            bypassed: false,
        };
        p.set_bypassed(true);
        assert!(
            (p.eval(Ticks::from_raw(100)) - 0.75).abs() < 1e-6,
            "starts at the first key"
        );
        p.edit_at(Ticks::from_raw(100), 0.50, Ticks::ZERO);
        assert!(
            (p.eval(Ticks::from_raw(100)) - 0.50).abs() < 1e-6,
            "the edit shows"
        );
        assert_eq!(
            p.keys,
            vec![(Ticks::ZERO, 0.75), (Ticks::from_raw(100), 0.30)],
            "the keyframes are untouched"
        );
        p.set_bypassed(false);
        assert!(
            (p.eval(Ticks::from_raw(100)) - 0.30).abs() < 1e-6,
            "the animation comes back"
        );
    }

    fn media_teste() -> MediaItem {
        MediaItem {
            id: new_id(),
            name: "m".into(),
            source: MediaSource::File {
                path: "m.avi".into(),
            },
            duration: Some(Ticks::from_secs_i64(60)),
            has_video: true,
            has_audio: false,
            width: 64,
            height: 36,
            fps: None,
            info: String::new(),
            proxy_path: None,
        }
    }

    #[test]
    fn proxy_recusa_imagem_estatica_audio_e_midia_gerada() {
        let video = media_teste();
        assert!(video.can_build_proxy());

        let mut still = media_teste();
        still.name = "foto.png".into();
        still.source = MediaSource::File {
            path: "foto.png".into(),
        };
        still.duration = None;
        assert!(!still.can_build_proxy());

        let mut gen = media_teste();
        gen.source = MediaSource::Generated(GenSpec::ColorBars);
        assert!(!gen.can_build_proxy());

        let mut audio = media_teste();
        audio.has_video = false;
        audio.has_audio = true;
        assert!(!audio.can_build_proxy());

        let mut seq = media_teste();
        seq.source = MediaSource::ImageSequence {
            paths: vec!["001.png".into(), "002.png".into()],
            fps: FrameRate::FPS_24,
        };
        assert!(seq.can_build_proxy());
    }

    /// Compositor por evento (extensão do Neoveg; o VEGAS só tem na trilha):
    /// vale o do evento ativo; sem ele, o da trilha; na transição, o do
    /// evento que entra; evento mudo não conta; arquivos antigos abrem sem o
    /// campo e o campo vazio nem é gravado.
    #[test]
    fn compositor_do_evento_vale_so_no_trecho_dele() {
        let s = Ticks::from_secs_i64;
        let m = media_teste();
        let mut t = Track::new(TrackKind::Video, "V");
        t.blend = BlendMode::Screen;
        let a = Event::new(&m, s(0), s(4));
        let mut b = Event::new(&m, s(3), s(4));
        b.blend = Some(BlendMode::Multiply);
        t.events = vec![a, b];
        assert_eq!(
            t.blend_at(s(1)),
            BlendMode::Screen,
            "evento sem modo próprio"
        );
        assert_eq!(
            t.blend_at(s(3)),
            BlendMode::Multiply,
            "transição: o que entra"
        );
        assert_eq!(t.blend_at(s(5)), BlendMode::Multiply);
        assert_eq!(t.blend_at(s(9)), BlendMode::Screen, "fora dos eventos");
        t.events[1].mute = true;
        assert_eq!(t.blend_at(s(5)), BlendMode::Screen, "evento mudo não conta");

        let json = serde_json::to_string(&t.events[0]).expect("json");
        assert!(!json.contains("\"blend\""), "None não é gravado");
        let json = serde_json::to_string(&t.events[1]).expect("json");
        let volta: Event = serde_json::from_str(&json).expect("volta");
        assert_eq!(volta.blend, Some(BlendMode::Multiply));
    }

    /// Keyframes de parâmetros OFX: interpolação linear, `hold` para Boolean
    /// e Choice, arredondamento para Integer, e saneamento de entrada hostil.
    #[test]
    fn ofx_param_keyframes_interpolate_and_sanitize() {
        let s = Ticks::from_secs_i64;
        let mut p = OfxParamValue {
            name: "amount".into(),
            values: vec![9.0],
            ..Default::default()
        };
        assert_eq!(p.values_at(s(3)), vec![9.0], "sem keyframes vale `values`");
        let tol = Ticks::ZERO;
        p.set_key(s(2), vec![10.0, 0.0], tol);
        p.set_key(s(0), vec![0.0, 4.0], tol);
        assert_eq!(p.values_at(Ticks(-5)), vec![0.0, 4.0]);
        assert_eq!(p.values_at(s(1)), vec![5.0, 2.0]);
        assert_eq!(p.values_at(s(7)), vec![10.0, 0.0]);
        p.integer = true;
        assert_eq!(p.values_at(Ticks::from_millis_i64(250)), vec![1.0, 4.0]);
        p.hold = true;
        assert_eq!(p.values_at(Ticks::from_millis_i64(1999)), vec![0.0, 4.0]);
        // substituir dentro da tolerância não duplica
        p.set_key(s(2), vec![1.0, 1.0], Ticks::from_millis_i64(1));
        assert_eq!(p.keys.len(), 2);

        // vindo de arquivo: fora de ordem, tempo negativo, NaN, duplicado
        let mut r = OfxFxRef {
            binary: "b".into(),
            plugin_id: "p".into(),
            label: String::new(),
            params: vec![OfxParamValue {
                name: "x".into(),
                values: vec![1.0],
                keys: vec![
                    (s(4), vec![f64::NAN; 9]),
                    (Ticks(-1), vec![1.0]),
                    (s(1), vec![2.0]),
                    (s(4), vec![3.0]),
                ],
                ..Default::default()
            }],
        };
        r.sanitize();
        let k = &r.params[0].keys;
        assert_eq!(k.len(), 2);
        assert_eq!(k[0], (s(1), vec![2.0]));
        assert_eq!(k[1].0, s(4));
        assert_eq!(k[1].1, vec![0.0; 4]);
        // `params_at` entrega só valores estáticos ao host
        let at = r.params_at(Ticks::from_millis_i64(2500));
        // entre 2.0 e 0.0: metade; componentes ausentes ficam para o host (zero)
        assert_eq!(at[0].values, vec![1.0]);
        assert!(at[0].keys.is_empty());
        // parâmetro sem keyframes não grava os campos novos (formato antigo)
        let json = serde_json::to_value(OfxParamValue {
            name: "y".into(),
            values: vec![0.5],
            ..Default::default()
        })
        .expect("grava");
        assert_eq!(json, serde_json::json!({"name": "y", "values": [0.5]}));
    }

    /// Referência VST3 vinda de arquivo é hostil (§0.4): valores fora de
    /// 0..1, NaN, ids repetidos e textos enormes são saneados; um FX VST3 sem
    /// referência fica desligado; e projetos antigos carregam sem o campo.
    #[test]
    fn vst3_fx_ref_is_sanitized_and_optional() {
        let mut p = Project::new_default();
        let mut fx = FxInstance::new_vst3("x.vst3", &"A".repeat(32), &"é".repeat(5000));
        if let Some(r) = fx.vst3.as_mut() {
            r.params = vec![
                Vst3ParamValue {
                    id: 1,
                    value: 2.5,
                    keys: vec![],
                },
                Vst3ParamValue {
                    id: 2,
                    value: -3.0,
                    keys: vec![],
                },
                Vst3ParamValue {
                    id: 1,
                    value: 0.5,
                    keys: vec![],
                },
            ];
        }
        let mut orphan = FxInstance::new(FxKind::Vst3);
        orphan.vst3 = None;
        let mut native = FxInstance::new(FxKind::Gain);
        native.vst3 = Some(Vst3FxRef {
            binary: "y".into(),
            class_id: "z".into(),
            label: String::new(),
            params: vec![],
            state: Some("00FF".into()),
            is_instrument: false,
        });
        p.master.fx = vec![fx, orphan, native];
        let json = serde_json::to_string(&p).expect("serializa");
        let mut back: Project = serde_json::from_str(&json).expect("lê de volta");
        // NaN não sobrevive ao JSON; injeta direto, como um script faria
        if let Some(r) = back.master.fx[0].vst3.as_mut() {
            r.params.push(Vst3ParamValue {
                id: 3,
                value: f64::NAN,
                keys: vec![],
            });
            r.state = Some("AABB".into());
        }
        let _ = back.sanitize();
        let r = back.master.fx[0].vst3.as_ref().expect("referência mantida");
        assert_eq!(
            r.params,
            vec![
                Vst3ParamValue {
                    id: 1,
                    value: 1.0,
                    keys: vec![],
                },
                Vst3ParamValue {
                    id: 2,
                    value: 0.0,
                    keys: vec![],
                },
                Vst3ParamValue {
                    id: 3,
                    value: 0.0,
                    keys: vec![],
                },
            ]
        );
        assert_eq!(r.state.as_deref(), Some("aabb"));
        assert!(r.label.len() <= 4096 && r.label.is_char_boundary(r.label.len()));
        assert!(!back.master.fx[1].enabled, "FX VST3 sem referência desliga");
        assert!(
            back.master.fx[2].vst3.is_none(),
            "FX nativo não guarda VST3"
        );
        assert!(FxKind::Vst3.is_audio());

        // estado VST3 hostil ou malformado é descartado na sanitização (§0.4)
        let mut hostile = Vst3FxRef {
            binary: "b".into(),
            class_id: "c".into(),
            label: "l".into(),
            params: vec![],
            state: Some("abc".into()), // ímpar
            is_instrument: false,
        };
        hostile.sanitize();
        assert_eq!(hostile.state, None);
        hostile.state = Some("zzzz".into());
        hostile.sanitize();
        assert_eq!(hostile.state, None);
        hostile.state = Some("a".repeat(MAX_VST3_STATE_BYTES * 2 + 2));
        hostile.sanitize();
        assert_eq!(hostile.state, None);
        assert_eq!(
            decode_hex_bytes(&encode_hex_bytes(b"\x01\xfe")),
            Some(vec![0x01, 0xfe])
        );

        // projeto salvo antes do host VST3: sem os campos `vst3`/`state`
        let old = serde_json::json!({
            "id": 5, "kind": "Gain", "enabled": true, "params": [{"value": 0.0, "keys": []}]
        });
        let f: FxInstance = serde_json::from_value(old).expect("formato antigo");
        assert!(f.vst3.is_none());
        let no_state: Vst3FxRef = serde_json::from_value(serde_json::json!({
            "binary": "a.vst3",
            "class_id": "00",
        }))
        .expect("vst3 sem campo state");
        assert_eq!(no_state.state, None);
        // e um FX sem VST3 não grava o campo
        let out = serde_json::to_value(FxInstance::new(FxKind::Gain)).expect("grava");
        assert!(out.get("vst3").is_none());
    }

    #[test]
    fn time_roundtrip() {
        let t = Ticks::from_millis_i64(3_723_500);
        let s = format_ticks(t, FrameRate::FPS_30, 48000, TimeFormat::SmpteNonDrop);
        assert_eq!(s, "01:02:03:15");
        assert_eq!(
            parse_time(&s, FrameRate::FPS_30, 48000, TimeFormat::SmpteNonDrop).unwrap(),
            t
        );
        assert_eq!(
            parse_time("90f", FrameRate::FPS_30, 48000, TimeFormat::SmpteNonDrop).unwrap(),
            Ticks::from_secs_i64(3)
        );
    }

    #[test]
    fn envelope_eval() {
        let mut e = Envelope::new(EnvKind::Opacity);
        e.points.push(EnvPoint {
            t: Ticks::from_secs_i64(2),
            v: 0.0,
            curve: Curve::Linear,
            smoothness: 0.0,
        });
        assert!((e.eval(Ticks::from_secs_i64(1)) - 0.5).abs() < 1e-6);
        assert_eq!(e.eval(Ticks::from_secs_i64(5)), 0.0);
    }

    #[test]
    fn envelope_smoothness_and_segment_lookup() {
        let mut e = Envelope::new(EnvKind::Volume);
        e.points = vec![
            EnvPoint {
                t: Ticks::ZERO,
                v: 0.0,
                curve: Curve::Smooth,
                smoothness: 0.0,
            },
            EnvPoint {
                t: Ticks::from_secs_i64(2),
                v: 1.0,
                curve: Curve::Linear,
                smoothness: 1.0,
            },
            EnvPoint {
                t: Ticks::from_secs_i64(4),
                v: 0.2,
                curve: Curve::Linear,
                smoothness: 0.0,
            },
        ];
        assert_eq!(e.segment_index_at(Ticks::from_secs_i64(1)), Some(0));
        assert_eq!(e.segment_index_at(Ticks::from_secs_i64(3)), Some(1));
        let v_mid = e.eval(Ticks::from_secs_i64(3));
        assert!(v_mid.is_finite() && (0.0..=2.0).contains(&v_mid));
        e.set_all_curves(Curve::Smooth, Some(0.5));
        assert!(e
            .points
            .iter()
            .all(|p| p.curve == Curve::Smooth && (p.smoothness - 0.5).abs() < 1e-6));
    }

    #[test]
    fn event_opacity_and_media_boundary_notches() {
        let m = MediaItem {
            id: new_id(),
            name: "solid".into(),
            source: MediaSource::Generated(GenSpec::SolidColor {
                color: [1.0, 0.0, 0.0, 1.0],
            }),
            duration: Some(Ticks::from_secs_i64(4)),
            has_video: true,
            has_audio: false,
            width: 16,
            height: 16,
            fps: Some(FrameRate::FPS_30),
            info: String::new(),
            proxy_path: None,
        };
        let mut e = Event::new(&m, Ticks::from_secs_i64(2), Ticks::from_secs_i64(4));
        assert!((e.opacity - 1.0).abs() < 1e-6);
        // Exatamente início e fim da mídia (4s): sem notches internos
        let (st, en, notches) = e.media_boundary_ticks(m.duration);
        assert!(st && en && notches.is_empty());
        // Esticado para 10s (2,5 ciclos de 4s): notches internos em 2+4=6s e 2+8=10s
        e.length = Ticks::from_secs_i64(10);
        let (st2, en2, notches2) = e.media_boundary_ticks(m.duration);
        assert!(st2 && !en2);
        assert_eq!(
            notches2,
            vec![Ticks::from_secs_i64(6), Ticks::from_secs_i64(10)]
        );
        // Entradas hostis (duração nula / negativa) não entram em pânico
        assert_eq!(
            e.media_boundary_ticks(Some(Ticks::ZERO)),
            (false, false, vec![])
        );
        assert_eq!(
            e.media_boundary_ticks(Some(Ticks::from_secs_i64(-3))),
            (false, false, vec![])
        );
    }

    #[test]
    fn media_time_loop_reverse() {
        let m = MediaItem {
            id: 1,
            name: "x".into(),
            source: MediaSource::File { path: "x".into() },
            duration: Some(Ticks::from_secs_i64(4)),
            has_video: true,
            has_audio: false,
            width: 0,
            height: 0,
            fps: Some(FrameRate::FPS_30),
            info: String::new(),
            proxy_path: None,
        };
        let dur = Some(Ticks::from_secs_i64(4));
        let mut e = Event::new(&m, Ticks::from_secs_i64(10), Ticks::from_secs_i64(6));
        assert_eq!(
            e.media_time(Ticks::from_secs_i64(15), dur),
            Some(Ticks::from_secs_i64(1))
        );
        e.looped = false;
        assert!(e.media_time(Ticks::from_secs_i64(15), dur).is_none());
        e.reverse = true;
        e.length = Ticks::from_secs_i64(4);
        assert_eq!(
            e.media_time(Ticks::from_secs_i64(11), dur),
            Some(Ticks::from_secs_i64(3))
        );
    }

    #[test]
    fn audio_buses_limite_26_e_saneamento_de_ciclos() {
        let mut p = Project::new_default();
        for _ in 0..30 {
            let _ = p.add_audio_bus(None);
        }
        assert_eq!(p.audio_buses.len(), MAX_AUDIO_BUSES);
        assert_eq!(p.audio_buses[0].name, "Bus A");
        assert_eq!(p.audio_buses[25].name, "Bus Z");

        let a = p.audio_buses[0].id;
        let b = p.audio_buses[1].id;
        // Roteamento válido A -> B -> Master
        assert!(p.validate_bus_route(a, Some(b)));
        p.audio_buses[0].output_bus = Some(b);
        // Ciclo B -> A precisa ser rejeitado na validação e quebrado por sanitize()
        assert!(!p.validate_bus_route(b, Some(a)));
        assert!(!p.validate_bus_route(a, Some(a)));

        p.audio_buses[1].output_bus = Some(a);
        let fixes = p.sanitize();
        assert!(!fixes.is_empty());
        assert!(p.validate_bus_route(a, p.audio_buses[0].output_bus));
        assert!(p.validate_bus_route(b, p.audio_buses[1].output_bus));

        let order = p.topological_bus_order();
        assert_eq!(order.len(), MAX_AUDIO_BUSES);
    }

    #[test]
    fn rotacao_de_backups_do_projeto_ao_salvar() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let tmp_dir = std::env::temp_dir().join(format!("neoveg_test_bak_{nanos}"));
        let _ = std::fs::create_dir_all(&tmp_dir);
        let path = tmp_dir.join("meu_projeto.neoveg");

        let mut p = Project::new_default();
        p.notes = "v1".to_string();
        p.save_file_with_backup(&path, true, 3).expect("salva v1");
        assert!(path.exists());
        assert!(!backup_path_for(&path, 0).exists());

        // Salva v2: v1 vai para .bak
        p.notes = "v2".to_string();
        p.save_file_with_backup(&path, true, 3).expect("salva v2");
        assert!(path.exists());
        assert!(backup_path_for(&path, 0).exists());
        let (bak0, _) = Project::load_file(&backup_path_for(&path, 0)).expect("abre bak0");
        assert_eq!(bak0.notes, "v1");
        let (cur, _) = Project::load_file(&path).expect("abre cur");
        assert_eq!(cur.notes, "v2");

        // Salva v3: v2 vai para .bak, v1 para .bak1
        p.notes = "v3".to_string();
        p.save_file_with_backup(&path, true, 3).expect("salva v3");
        assert!(backup_path_for(&path, 1).exists());
        let (bak0, _) = Project::load_file(&backup_path_for(&path, 0)).expect("abre bak0");
        assert_eq!(bak0.notes, "v2");
        let (bak1, _) = Project::load_file(&backup_path_for(&path, 1)).expect("abre bak1");
        assert_eq!(bak1.notes, "v1");

        // Salva v4: v3 -> .bak, v2 -> .bak1, v1 -> .bak2
        p.notes = "v4".to_string();
        p.save_file_with_backup(&path, true, 3).expect("salva v4");
        assert!(backup_path_for(&path, 2).exists());
        let (bak2, _) = Project::load_file(&backup_path_for(&path, 2)).expect("abre bak2");
        assert_eq!(bak2.notes, "v1");

        // Salva v5: rotação mantém no máximo 3 cópias (.bak, .bak1, .bak2)
        p.notes = "v5".to_string();
        p.save_file_with_backup(&path, true, 3).expect("salva v5");
        assert!(!backup_path_for(&path, 3).exists());
        let (bak0, _) = Project::load_file(&backup_path_for(&path, 0)).expect("abre bak0");
        assert_eq!(bak0.notes, "v4");
        let (bak2, _) = Project::load_file(&backup_path_for(&path, 2)).expect("abre bak2");
        assert_eq!(bak2.notes, "v2");

        // Salva sem backup ativado
        p.notes = "v6".to_string();
        p.save_file_with_backup(&path, false, 3)
            .expect("salva v6 sem backup");
        let (bak0_unchanged, _) =
            Project::load_file(&backup_path_for(&path, 0)).expect("abre bak0");
        assert_eq!(bak0_unchanged.notes, "v4"); // mantido
        let (cur, _) = Project::load_file(&path).expect("abre cur");
        assert_eq!(cur.notes, "v6");

        // Entrada hostil de caminho não entra em pânico
        let hostile = std::path::Path::new("");
        assert!(p.save_file_with_backup(hostile, true, 3).is_err());

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn sequencias_multiplas_e_gerenciamento() {
        let mut p = Project::new_default();
        assert_eq!(p.sequences.len(), 0);
        assert_eq!(p.sequence_tab_info().len(), 1);
        assert!(p.active_sequence_id.is_some());
        let seq1_id = p.active_sequence_id.unwrap();
        assert_eq!(
            p.active_sequence_name.as_deref(),
            Some(DEFAULT_SEQUENCE_NAME)
        );

        // Cria nova sequência
        let seq2_id = p.create_sequence(Some("Corte Diretor"));
        assert_eq!(p.sequences.len(), 1);
        assert_eq!(p.sequence_tab_info().len(), 2);
        assert_eq!(p.active_sequence_id, Some(seq2_id));
        assert_eq!(p.active_sequence_name.as_deref(), Some("Corte Diretor"));

        // Altera nome da sequência 2
        assert!(p.rename_sequence(seq2_id, "Corte Final"));
        assert_eq!(p.active_sequence_name.as_deref(), Some("Corte Final"));

        // Duplica sequência 2
        let seq3_id = p.duplicate_sequence(seq2_id).expect("duplica sequencia");
        assert_eq!(p.sequences.len(), 2);
        assert_eq!(p.sequence_tab_info().len(), 3);
        assert_eq!(
            p.sequence_name(seq3_id).as_deref(),
            Some("Corte Final (Cópia)")
        );

        // Alterna de volta para sequência 1
        assert!(p.switch_sequence(seq1_id));
        assert_eq!(p.active_sequence_id, Some(seq1_id));

        // Tenta alternar para ID inexistente
        assert!(!p.switch_sequence(999999));

        // Exclui sequência 3
        assert!(p.delete_sequence(seq3_id));
        assert_eq!(p.sequences.len(), 1);
        assert_eq!(p.sequence_tab_info().len(), 2);

        // Exclui sequência ativa (seq1): ativa deve mudar para a primeira restante
        assert!(p.delete_sequence(seq1_id));
        assert_eq!(p.sequences.len(), 0);
        assert_eq!(p.sequence_tab_info().len(), 1);
        assert_eq!(p.active_sequence_id, Some(seq2_id));

        // Tenta excluir última sequência: deve recusar para nunca deixar projeto sem sequência
        assert!(!p.delete_sequence(seq2_id));
        assert_eq!(p.sequences.len(), 0);
        assert_eq!(p.sequence_tab_info().len(), 1);
    }

    #[test]
    fn teste_item13_duplicar_sem_ids_compartilhados() {
        let mut p = Project::new_default();
        let m = media_teste();
        p.media.push(m);

        // Configura trilha pai e filha com eventos, fx, takes, sync links, marcadores e regiões
        let t1_id = p.tracks[0].id;
        p.tracks[0].is_folder = true;
        let t2_id = p.tracks[1].id;
        p.tracks[1].parent_track_id = Some(t1_id);

        let ev1 = Event::new(&p.media[0], Ticks::ZERO, Ticks::from_secs_i64(5));
        let ev1_id = ev1.id;
        let mut ev2 = Event::new(
            &p.media[0],
            Ticks::from_secs_i64(5),
            Ticks::from_secs_i64(5),
        );
        ev2.sync_link_master = Some(ev1_id);
        p.tracks[1].events.push(ev1);
        p.tracks[1].events.push(ev2);

        let m_id = new_id();
        p.markers.push(Marker {
            id: m_id,
            t: Ticks::from_secs_i64(2),
            label: "M1".into(),
            kind: MarkerKind::Standard,
            command_type: String::new(),
            command_arg: String::new(),
        });
        let r_id = new_id();
        p.regions.push(Region {
            id: r_id,
            start: Ticks::from_secs_i64(1),
            end: Ticks::from_secs_i64(4),
            label: "R1".into(),
        });

        let orig_id = p.active_sequence_id.unwrap();
        let dup_id = p.duplicate_sequence(orig_id).expect("duplica sequência");

        // Coleta todos os IDs da sequência original
        let mut orig_ids = std::collections::HashSet::new();
        orig_ids.insert(orig_id);
        orig_ids.insert(t1_id);
        orig_ids.insert(t2_id);
        orig_ids.insert(m_id);
        orig_ids.insert(r_id);
        for t in &p.tracks {
            for e in &t.events {
                orig_ids.insert(e.id);
            }
        }

        // Verifica na cópia que nenhum ID foi compartilhado
        let dup_seq = p
            .sequences
            .iter()
            .find(|s| s.id == dup_id)
            .expect("sequência duplicada");
        assert!(!orig_ids.contains(&dup_seq.id));
        for t in &dup_seq.tracks {
            assert!(
                !orig_ids.contains(&t.id),
                "ID de trilha compartilhado: {}",
                t.id
            );
            for e in &t.events {
                assert!(
                    !orig_ids.contains(&e.id),
                    "ID de evento compartilhado: {}",
                    e.id
                );
            }
        }
        for m in &dup_seq.markers {
            assert!(
                !orig_ids.contains(&m.id),
                "ID de marcador compartilhado: {}",
                m.id
            );
        }
        for r in &dup_seq.regions {
            assert!(
                !orig_ids.contains(&r.id),
                "ID de região compartilhada: {}",
                r.id
            );
        }

        // Verifica que o vínculo pai/filho foi remapeado internamente dentro da cópia
        let dup_t1 = dup_seq
            .tracks
            .iter()
            .find(|t| t.is_folder)
            .expect("pasta na cópia");
        let dup_t2 = dup_seq
            .tracks
            .iter()
            .find(|t| !t.is_folder)
            .expect("filha na cópia");
        assert_eq!(
            dup_t2.parent_track_id,
            Some(dup_t1.id),
            "parent_track_id não foi remapeado para a nova trilha pai"
        );

        // Verifica que o Sync Link foi remapeado internamente dentro da cópia
        let dup_ev1 = &dup_t2.events[0];
        let dup_ev2 = &dup_t2.events[1];
        assert_eq!(
            dup_ev2.sync_link_master,
            Some(dup_ev1.id),
            "sync_link_master não foi remapeado para o novo evento mestre"
        );
    }

    #[test]
    fn teste_item13_load_hostil_sequencias() {
        // Zero sequências
        let mut p = Project {
            active_sequence_id: None,
            active_sequence_name: None,
            sequences: Vec::new(),
            ..Default::default()
        };
        let _ = p.sanitize();
        assert!(p.active_sequence_id.is_some());
        assert_eq!(
            p.active_sequence_name.as_deref(),
            Some(DEFAULT_SEQUENCE_NAME)
        );

        // Mais de 64 sequências
        for i in 0..100 {
            let s = Sequence::new(new_id(), &format!("Seq {i}"));
            p.sequences.push(s);
        }
        let fixes = p.sanitize();
        assert_eq!(p.sequences.len(), MAX_SEQUENCES);
        assert!(fixes
            .iter()
            .any(|f| f.contains("sequências limitadas ao máximo de 64")));

        // IDs duplicados de sequência
        let dup_id = new_id();
        p.active_sequence_id = Some(dup_id);
        p.sequences[0].id = dup_id;
        p.sequences[1].id = dup_id;
        let _ = p.sanitize();
        assert_ne!(p.sequences[0].id, dup_id);
        assert_ne!(p.sequences[1].id, p.sequences[0].id);

        // Hierarquia cíclica de trilhas dentro de sequência inativa
        let t1_id = new_id();
        let t2_id = new_id();
        let mut t1 = Track::new(TrackKind::Video, "T1");
        t1.id = t1_id;
        t1.parent_track_id = Some(t2_id);
        let mut t2 = Track::new(TrackKind::Video, "T2");
        t2.id = t2_id;
        t2.parent_track_id = Some(t1_id);
        p.sequences[0].tracks = vec![t1, t2];
        let fixes = p.sanitize();
        assert!(fixes
            .iter()
            .any(|f| f.contains("vínculo pai/filho inválido ou cíclico removido")));
        assert!(
            p.sequences[0].tracks[0].parent_track_id.is_none()
                || p.sequences[0].tracks[1].parent_track_id.is_none()
        );
    }

    #[test]
    fn teste_item13_ida_e_volta_json() {
        let mut p = Project::new_default();
        let json_single = serde_json::to_string(&p).expect("serializa projeto de 1 sequencia");
        assert!(
            !json_single.contains("\"sequences\""),
            "campo sequences deve ser omitido quando vazio"
        );
        assert_eq!(p.format_version, 1);

        // Com múltiplas sequências
        let seq2_id = p.create_sequence(Some("Segunda Sequência"));
        assert_eq!(p.format_version, 2);
        let json_multi = serde_json::to_string(&p).expect("serializa projeto multi-sequencias");
        assert!(
            json_multi.contains("\"sequences\""),
            "campo sequences deve estar presente"
        );
        assert!(json_multi.contains("\"format_version\":2"));

        // Ida e volta
        let mut roundtrip: Project =
            serde_json::from_str(&json_multi).expect("deserializa multi-sequencias");
        roundtrip.sanitize();
        assert_eq!(roundtrip.format_version, 2);
        assert_eq!(roundtrip.active_sequence_id, Some(seq2_id));
        assert_eq!(
            roundtrip.active_sequence_name.as_deref(),
            Some("Segunda Sequência")
        );
        assert_eq!(roundtrip.sequences.len(), 1);
        assert_eq!(roundtrip.sequences[0].name, DEFAULT_SEQUENCE_NAME);
    }

    #[test]
    fn teste_item14_pastas_trabalho_sanitizacao_e_rotas() {
        let mut wf = WorkFolders {
            captured_media: "  C:\\Projetos\\Capturas\0maliciosa  ".into(),
            audio_recordings: "a".repeat(2000),
            prerendered_files: "  D:\\Cache\\Prerender  ".into(),
            proxies: String::new(),
            render_exports: String::new(),
        };
        wf.sanitize();

        assert!(!wf.captured_media.contains('\0'));
        assert_eq!(wf.captured_media, "C:\\Projetos\\Capturasmaliciosa");
        assert_eq!(wf.audio_recordings.len(), 1024);
        assert_eq!(wf.prerendered_files, "D:\\Cache\\Prerender");

        // Resolução inteligente
        let dummy_proj = std::path::Path::new("C:/MeuProjeto/teste.neoveg");
        assert_eq!(
            wf.effective_captured_media(Some(dummy_proj)),
            std::path::PathBuf::from("C:\\Projetos\\Capturasmaliciosa")
        );
        assert_eq!(
            wf.effective_proxies(Some(dummy_proj)),
            std::path::PathBuf::from("C:/MeuProjeto/proxies")
        );
        assert_eq!(
            wf.effective_render_exports(Some(dummy_proj)),
            std::path::PathBuf::from("C:/MeuProjeto/renders")
        );

        // Sem projeto salvo
        assert_eq!(
            WorkFolders::default().effective_proxies(None),
            neoveg_common::util::base_dir().join("proxies")
        );
    }

    #[test]
    fn teste_item14_pastas_trabalho_ida_e_volta_json() {
        let mut p = Project::new_default();
        let json_default = serde_json::to_string(&p).expect("serializa");
        assert!(
            !json_default.contains("\"work_folders\""),
            "work_folders vazia deve ser omitida do json"
        );

        p.work_folders.captured_media = "C:\\Capturas".into();
        p.work_folders.render_exports = "D:\\Exports".into();
        let json_custom = serde_json::to_string(&p).expect("serializa custom");
        assert!(json_custom.contains("\"work_folders\""));

        let mut roundtrip: Project = serde_json::from_str(&json_custom).expect("deserializa");
        roundtrip.sanitize();
        assert_eq!(roundtrip.work_folders.captured_media, "C:\\Capturas");
        assert_eq!(roundtrip.work_folders.render_exports, "D:\\Exports");
    }
}
