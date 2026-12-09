//! Janelas de diálogo: propriedades do projeto e do evento, Pan/Crop, Track
//! Motion, cadeias de efeitos, editor de mídia gerada, Renderizar Como,
//! atalhos e "sobre".

use super::{
    apply_pref_defaults, App, EditLayoutPrefs, FxTarget, LayoutType, PlaybackScrollMode,
    Preferences, PreviewQuality, RenderJob, TimelineMouseScroll,
};
use crate::icons::{self, Icon};
use crate::model::*;
use crate::render::{RateControl, RenderFormat, RenderSettings, WavBits};
use crate::theme::ThemeId;
use eframe::egui;
use egui::{pos2, vec2, Color32, Key, Rect, Sense, Stroke, StrokeKind};
use neoveg_common::{recommended_worker_threads, tr, tr_args, Language};
use neoveg_engine::commands::{resolved_shortcut, Shortcut, ShortcutKey, COMMANDS};
use neoveg_engine::session::EditorSession;
use std::path::{Path, PathBuf};

pub struct RenderDialogState {
    pub format: RenderFormat,
    pub template_id: String,
    pub filter: String,
    pub only_favorites: bool,
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub quality: u8,
    pub include_audio: bool,
    pub wav_bits: WavBits,
    pub video_bitrate_kbps: u32,
    pub audio_bitrate_kbps: u32,
    pub rate_control: RateControl,
    pub video_max_bitrate_kbps: u32,
    pub video_quality: u8,
    /// Opções de renderização do VEGAS (manual 21, *Rendering projects*).
    pub stretch_to_fill: bool,
    pub use_output_rotation: bool,
    pub loudness_log: bool,
    /// Taxa de quadros da saída; `None` usa a do projeto.
    pub fps: Option<FrameRate>,
    /// Filtro *Match project settings*: só modelos iguais ao projeto.
    pub match_project: bool,
    /// Nome e notas para salvar o modelo personalizado.
    pub template_name: String,
    pub template_notes: String,
    /// Exibe os controles de personalização do modelo selecionado (*Personalizar modelo...*).
    pub customizing: bool,
    /// Exibe modelos de todos os formatos simultaneamente (*Mostrar todos os formatos*).
    pub show_all_formats: bool,
}

/// Um modelo na lista do Renderizar como: de fábrica ou do usuário.
#[derive(Clone)]
struct TemplateView {
    id: String,
    title: String,
    summary: String,
    format: RenderFormat,
    resolution: Option<(u32, u32)>,
    half_project: bool,
    fps: Option<FrameRate>,
    quality: u8,
    include_audio: bool,
    wav_bits: WavBits,
    video_bitrate_kbps: u32,
    audio_bitrate_kbps: u32,
    rate_control: RateControl,
    video_max_bitrate_kbps: u32,
    video_quality: u8,
    /// Do usuário (pode ser excluído).
    custom: bool,
    notes: String,
    /// Mesmo tamanho e taxa de quadros do projeto (o "=" do VEGAS).
    matches: bool,
}

impl TemplateView {
    fn builtin(
        t: &RenderTemplate,
        lang: neoveg_common::Language,
        proj: (u32, u32, FrameRate),
    ) -> Self {
        Self {
            id: t.id.to_string(),
            title: tr(lang, t.title).to_string(),
            summary: tr(lang, t.summary).to_string(),
            format: t.format,
            resolution: t.resolution,
            half_project: t.half_project,
            fps: None,
            quality: t.quality,
            include_audio: t.include_audio,
            wav_bits: t.wav_bits,
            video_bitrate_kbps: t.video_bitrate_kbps,
            audio_bitrate_kbps: t.audio_bitrate_kbps,
            rate_control: t.rate_control,
            video_max_bitrate_kbps: t.video_max_bitrate_kbps,
            video_quality: t.video_quality,
            custom: false,
            notes: String::new(),
            matches: crate::render_templates::matches_project(
                t.resolution,
                t.half_project,
                None,
                proj,
            ),
        }
    }

    fn custom(
        c: &crate::render_templates::CustomRenderTemplate,
        proj: (u32, u32, FrameRate),
    ) -> Self {
        let res = Some((c.width, c.height));
        Self {
            id: c.id(),
            title: c.name.clone(),
            summary: c.notes.clone(),
            format: c.format,
            resolution: res,
            half_project: false,
            fps: c.fps,
            quality: c.quality,
            include_audio: c.include_audio,
            wav_bits: c.wav_bits,
            video_bitrate_kbps: c.video_bitrate_kbps,
            audio_bitrate_kbps: c.audio_bitrate_kbps,
            rate_control: c.rate_control,
            video_max_bitrate_kbps: c.video_max_bitrate_kbps,
            video_quality: c.video_quality,
            custom: true,
            notes: c.notes.clone(),
            matches: crate::render_templates::matches_project(res, false, c.fps, proj),
        }
    }
}

/// Taxas de quadros oferecidas no Personalizar modelo (além da do projeto).
const RENDER_FPS_CHOICES: [FrameRate; 8] = [
    FrameRate::FPS_23_976,
    FrameRate::FPS_24,
    FrameRate::FPS_25,
    FrameRate::FPS_29_97,
    FrameRate::FPS_30,
    FrameRate::FPS_50,
    FrameRate::FPS_59_94,
    FrameRate::FPS_60,
];

#[derive(Clone, Copy)]
struct RenderTemplate {
    id: &'static str,
    format: RenderFormat,
    title: &'static str,
    summary: &'static str,
    /// `None` mantém a resolução do projeto (ou `true` na tupla indica 1/2 do projeto).
    resolution: Option<(u32, u32)>,
    half_project: bool,
    quality: u8,
    include_audio: bool,
    wav_bits: WavBits,
    video_bitrate_kbps: u32,
    audio_bitrate_kbps: u32,
    rate_control: RateControl,
    /// Teto da taxa variável (kbps).
    video_max_bitrate_kbps: u32,
    /// Qualidade do modo por qualidade (1–100).
    video_quality: u8,
}

const RENDER_TEMPLATES: &[RenderTemplate] = &[
    RenderTemplate {
        id: "mp4.1080p",
        format: RenderFormat::Mp4H264,
        title: "MP4 H.264 1080p Web (12 Mbps + AAC)",
        summary: "H.264 Main + AAC 192 kbps (Windows Media Foundation)",
        resolution: Some((1920, 1080)),
        half_project: false,
        quality: 90,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 12_000,
        audio_bitrate_kbps: 192,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "mp4.1080p.vbr",
        format: RenderFormat::Mp4H264,
        title: "MP4 H.264 1080p Internet (taxa variável 6–12 Mbps + AAC)",
        summary: "Taxa variável: média 6 Mbps, máxima 12 Mbps; cerca de metade do tamanho do 12 Mbps constante",
        resolution: Some((1920, 1080)),
        half_project: false,
        quality: 90,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 6_000,
        audio_bitrate_kbps: 192,
        rate_control: RateControl::Variable,
        video_max_bitrate_kbps: 12_000,
        video_quality: 0,
    },
    RenderTemplate {
        id: "mp4.720p.vbr",
        format: RenderFormat::Mp4H264,
        title: "MP4 H.264 720p Internet (taxa variável 3–6 Mbps + AAC)",
        summary: "Taxa variável: média 3 Mbps, máxima 6 Mbps",
        resolution: Some((1280, 720)),
        half_project: false,
        quality: 90,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 3_000,
        audio_bitrate_kbps: 160,
        rate_control: RateControl::Variable,
        video_max_bitrate_kbps: 6_000,
        video_quality: 0,
    },
    RenderTemplate {
        id: "mp4.tela.qualidade",
        format: RenderFormat::Mp4H264,
        title: "MP4 H.264 gravação de tela (qualidade constante, arquivo menor)",
        summary: "O tamanho acompanha o conteúdo: telas paradas e reuniões ficam muito menores",
        resolution: None,
        half_project: false,
        quality: 90,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 4_000,
        audio_bitrate_kbps: 128,
        rate_control: RateControl::Quality,
        video_max_bitrate_kbps: 0,
        video_quality: 60,
    },
    RenderTemplate {
        id: "mp4.project",
        format: RenderFormat::Mp4H264,
        title: "MP4 H.264 igual ao projeto (+ AAC)",
        summary: "H.264 na resolução da timeline via Media Foundation",
        resolution: None,
        half_project: false,
        quality: 90,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 15_000,
        audio_bitrate_kbps: 192,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "hevc.4k",
        format: RenderFormat::Mp4Hevc,
        title: "MP4 HEVC / H.265 4K UHD (20 Mbps)",
        summary: "HEVC de alta eficiência para 4K/UHD + AAC 256 kbps",
        resolution: Some((3840, 2160)),
        half_project: false,
        quality: 92,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 20_000,
        audio_bitrate_kbps: 256,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "mov.project",
        format: RenderFormat::MovH264,
        title: "QuickTime MOV H.264 igual ao projeto",
        summary: "Contêiner .mov com H.264 + áudio AAC",
        resolution: None,
        half_project: false,
        quality: 92,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 18_000,
        audio_bitrate_kbps: 192,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "3gp.mobile",
        format: RenderFormat::ThreeGp,
        title: "3GPP 360p (Dispositivos móveis)",
        summary: "Contêiner 3GP compacto 640×360 H.264 + AAC",
        resolution: Some((640, 360)),
        half_project: false,
        quality: 85,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 1_500,
        audio_bitrate_kbps: 128,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "wmv.1080p",
        format: RenderFormat::Wmv,
        title: "WMV Windows Media 1080p (+ WMA)",
        summary: "Windows Media Video WMV3 + áudio WMA",
        resolution: Some((1920, 1080)),
        half_project: false,
        quality: 90,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 10_000,
        audio_bitrate_kbps: 192,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "avi.project",
        format: RenderFormat::AviMjpeg,
        title: "Igual ao projeto (Full)",
        summary: "AVI Motion-JPEG 90% + PCM 16 bits na resolução da timeline",
        resolution: None,
        half_project: false,
        quality: 90,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 12_000,
        audio_bitrate_kbps: 192,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "avi.1080p",
        format: RenderFormat::AviMjpeg,
        title: "Full HD 1080p (1920×1080)",
        summary: "AVI Motion-JPEG 92% • ideal para entrega Full HD em Rust puro",
        resolution: Some((1920, 1080)),
        half_project: false,
        quality: 92,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 12_000,
        audio_bitrate_kbps: 192,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "avi.720p",
        format: RenderFormat::AviMjpeg,
        title: "HD 720p (1280×720)",
        summary: "AVI Motion-JPEG 88% • arquivos menores e prévia rápida",
        resolution: Some((1280, 720)),
        half_project: false,
        quality: 88,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 8_000,
        audio_bitrate_kbps: 192,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "avi.4k",
        format: RenderFormat::AviMjpeg,
        title: "4K UHD (3840×2160)",
        summary: "AVI Motion-JPEG 94% • saída de alta resolução",
        resolution: Some((3840, 2160)),
        half_project: false,
        quality: 94,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 24_000,
        audio_bitrate_kbps: 192,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "avi.vertical",
        format: RenderFormat::AviMjpeg,
        title: "Vertical 9:16 (1080×1920)",
        summary: "AVI Motion-JPEG 90% para vídeos verticais",
        resolution: Some((1080, 1920)),
        half_project: false,
        quality: 90,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 12_000,
        audio_bitrate_kbps: 192,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "avi.draft",
        format: RenderFormat::AviMjpeg,
        title: "Rascunho leve (1/2 projeto, JPEG 75%)",
        summary: "Metade da resolução do projeto para revisão rápida",
        resolution: None,
        half_project: true,
        quality: 75,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 6_000,
        audio_bitrate_kbps: 128,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "avi.raw",
        format: RenderFormat::AviUncompressed,
        title: "AVI sem compactação RGB24 (Full)",
        summary: "Quadros DIB RGB24 puros sem perdas + PCM 16 bits",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 192,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "gif.half",
        format: RenderFormat::AnimatedGif,
        title: "GIF animado Web (1/2 projeto)",
        summary: "Loop infinito em GIF quantizado em metade da resolução",
        resolution: None,
        half_project: true,
        quality: 90,
        include_audio: false,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "png.project",
        format: RenderFormat::PngSequence,
        title: "Sequência PNG sem perdas (Full)",
        summary: "Quadros PNG RGB8 + áudio WAV ao lado na resolução do projeto",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Pcm24,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "jpg.seq",
        format: RenderFormat::JpegSequence,
        title: "Sequência JPEG 90% (Full)",
        summary: "Quadros JPEG enumerados + áudio WAV ao lado",
        resolution: None,
        half_project: false,
        quality: 90,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "tiff.seq",
        format: RenderFormat::TiffSequence,
        title: "Sequência TIFF sem perdas (Full)",
        summary: "Arquivos TIFF RGB8 + WAV para gráfica e pós-produção",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Pcm24,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "tga.seq",
        format: RenderFormat::TgaSequence,
        title: "Sequência Targa TGA com canal Alfa",
        summary: "Quadros TGA RGBA32 + WAV para composição VFX",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Pcm24,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "bmp.seq",
        format: RenderFormat::BmpSequence,
        title: "Sequência BMP Windows (Full)",
        summary: "Bitmap RGB8 puro em sequência",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: false,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "webp.seq",
        format: RenderFormat::WebpSequence,
        title: "Sequência WebP sem perdas (Alfa)",
        summary: "Quadros WebP RGBA sem perdas",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: false,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "ppm.seq",
        format: RenderFormat::PnmSequence,
        title: "Sequência PNM / PPM P6",
        summary: "Portable Pixmap RGB bruto interoperável",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: false,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "qoi.seq",
        format: RenderFormat::QoiSequence,
        title: "Sequência QOI sem perdas (Alfa)",
        summary: "Quite OK Image ultrarrápida em RGBA",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: false,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "dpx.seq",
        format: RenderFormat::DpxSequence,
        title: "Sequência DPX SMPTE 268M (Cinema)",
        summary: "Quadros DPX SDPX v2.0 para cinema e color grading",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Pcm24,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "exr.seq",
        format: RenderFormat::ExrSequence,
        title: "Sequência OpenEXR HDR (VFX)",
        summary: "Quadros OpenEXR com canal alfa para pipelines HDR/VFX",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Float32,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "y4m.master",
        format: RenderFormat::Y4m,
        title: "YUV4MPEG2 Master não comprimido",
        summary: "Fluxo Y4M bruto interoperável com pipelines externos + WAV",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Pcm24,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "wav.16",
        format: RenderFormat::Wav,
        title: "WAV PCM 16 bits (Estéreo)",
        summary: "Mixagem Master sem compressão padrão CD",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "wav.24",
        format: RenderFormat::Wav,
        title: "WAV PCM 24 bits (Estúdio)",
        summary: "Maior faixa dinâmica para masterização de áudio",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Pcm24,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "wav.32f",
        format: RenderFormat::Wav,
        title: "WAV IEEE Float 32 bits",
        summary: "Precisão de ponto flutuante sem ceifamento acima de 0 dB",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Float32,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "bwf.24",
        format: RenderFormat::Bwf,
        title: "Broadcast Wave BWF 24 bits (EBU bext)",
        summary: "WAV profissional de radiodifusão com metadados EBU Tech 3285",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Pcm24,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "rf64.32f",
        format: RenderFormat::Rf64,
        title: "EBU RF64 Float 32 bits (Sem limite 4 GB)",
        summary: "Extensão RIFF 64 bits EBU Tech 3306 para longas metragens",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Float32,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "w64.24",
        format: RenderFormat::Wave64,
        title: "Sony Wave64 PCM 24 bits",
        summary: "Contêiner WAVE de 64 bits tradicional do ecossistema VEGAS",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Pcm24,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "aiff.24",
        format: RenderFormat::Aiff,
        title: "Apple AIFF PCM 24 bits",
        summary: "Intercâmbio sem perdas big-endian para DAWs e macOS",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Pcm24,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "au.16",
        format: RenderFormat::Au,
        title: "Sun / NeXT AU PCM 16 bits",
        summary: "Áudio clássico Unix/NeXT big-endian",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "caf.32f",
        format: RenderFormat::Caf,
        title: "Apple Core Audio Format (.caf)",
        summary: "Contêiner 64 bits Core Audio Format sem limite de tamanho",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Float32,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "qoa.192",
        format: RenderFormat::Qoa,
        title: "QOA (Quite OK Audio)",
        summary: "Compressão temporal de áudio aberta a 3,2 bits por amostra",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "m4a.aac",
        format: RenderFormat::AacM4a,
        title: "AAC Estéreo (.m4a, 256 kbps)",
        summary: "Áudio AAC comprimido via Media Foundation",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 256,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "wma.192",
        format: RenderFormat::Wma,
        title: "Windows Media Audio (.wma, 192 kbps)",
        summary: "Áudio WMA via Media Foundation",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 192,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "mp3.192",
        format: RenderFormat::Mp3,
        title: "MP3 Estéreo (Media Foundation)",
        summary: "Áudio MP3 via Media Foundation (quando disponível no SO)",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 192,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "flac.24",
        format: RenderFormat::Flac,
        title: "FLAC Sem Perdas (.flac)",
        summary: "Áudio comprimido sem perdas RFC 9639 em até 24 bits e 5.1",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Pcm24,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "aac.adts",
        format: RenderFormat::AacAdts,
        title: "AAC ADTS bruto (.aac)",
        summary: "Stream AAC ADTS para broadcast e dispositivos móveis",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 192,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "dpx10.seq",
        format: RenderFormat::Dpx10Sequence,
        title: "Sequência DPX 10-bit SMPTE 268M",
        summary: "Quadros DPX 10 bits (Method A) + áudio WAV 24-bit auxiliar",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Pcm24,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "cin.seq",
        format: RenderFormat::CineonSequence,
        title: "Sequência Kodak Cineon 10-bit (.cin)",
        summary: "Quadros Kodak Cineon v4.5 + WAV 24-bit auxiliar",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Pcm24,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "avi.bgra",
        format: RenderFormat::AviUncompressedBgra,
        title: "AVI sem compactação BGRA 32-bit",
        summary: "Quadros BI_RGB 32 bits em Rust puro + PCM 16 bits",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "avi.uyvy",
        format: RenderFormat::AviUncompressedYuv422,
        title: "AVI sem compactação YUV 4:2:2 UYVY",
        summary: "Fluxo bruto BT.601 YUV 4:2:2 + PCM 16 bits",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "avi.r210",
        format: RenderFormat::AviUncompressedRgb10,
        title: "AVI sem compactação 10-bit r210",
        summary: "Quadros RGB 10 bits não comprimidos + PCM 16 bits",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "mov.bgra",
        format: RenderFormat::MovUncompressedRgb,
        title: "QuickTime MOV BGRA sem perdas (+ PCM)",
        summary: "Contêiner QuickTime puro BGRA 32-bit com transparência",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "mov.2vuy",
        format: RenderFormat::MovUncompressedYuv422,
        title: "QuickTime MOV YUV 4:2:2 2vuy (+ PCM)",
        summary: "Contêiner QuickTime puro YUV 4:2:2 não comprimido",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "mov.jpeg",
        format: RenderFormat::MovMjpeg,
        title: "QuickTime MOV Photo-JPEG (+ PCM)",
        summary: "Contêiner QuickTime Photo-JPEG quadro a quadro",
        resolution: None,
        half_project: false,
        quality: 92,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "mov.png",
        format: RenderFormat::MovPng,
        title: "QuickTime MOV PNG com Alfa (+ PCM)",
        summary: "Contêiner QuickTime PNG sem perdas com canal alfa",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "mov.hevc",
        format: RenderFormat::MovHevc,
        title: "QuickTime MOV HEVC / H.265 (+ AAC)",
        summary: "MOV HEVC via Media Foundation + áudio AAC",
        resolution: None,
        half_project: false,
        quality: 92,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 24_000,
        audio_bitrate_kbps: 256,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "mp4.av1",
        format: RenderFormat::Mp4Av1,
        title: "MP4 AV1 (+ AAC)",
        summary: "MP4 com codificador AV1 via Media Foundation",
        resolution: None,
        half_project: false,
        quality: 90,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 10_000,
        audio_bitrate_kbps: 192,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "mov.av1",
        format: RenderFormat::MovAv1,
        title: "QuickTime MOV AV1 (+ AAC)",
        summary: "MOV com codificador AV1 via Media Foundation",
        resolution: None,
        half_project: false,
        quality: 90,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 14_000,
        audio_bitrate_kbps: 256,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "mov.mpeg4",
        format: RenderFormat::MovMpeg4,
        title: "QuickTime MOV MPEG-4 Part 2 (+ AAC)",
        summary: "MOV MPEG-4 legado via Media Foundation",
        resolution: None,
        half_project: false,
        quality: 88,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 8_000,
        audio_bitrate_kbps: 192,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "mkv.ffv1",
        format: RenderFormat::MkvFfv1,
        title: "Matroska MKV FFV1 Sem Perdas (+ PCM)",
        summary: "Master de preservação sem perdas FFV1 v3 em MKV",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "mkv.mjpeg",
        format: RenderFormat::MkvMjpeg,
        title: "Matroska MKV Motion-JPEG (+ PCM)",
        summary: "Contêiner MKV MJPEG em Rust puro",
        resolution: None,
        half_project: false,
        quality: 92,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "mkv.png",
        format: RenderFormat::MkvPng,
        title: "Matroska MKV PNG Sem Perdas (+ PCM)",
        summary: "Contêiner MKV PNG com transparência",
        resolution: None,
        half_project: false,
        quality: 100,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 0,
        audio_bitrate_kbps: 0,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "mkv.h264",
        format: RenderFormat::MkvH264,
        title: "Matroska MKV H.264 / AVC (+ AAC)",
        summary: "MKV H.264 + AAC com remux nativo via Media Foundation",
        resolution: None,
        half_project: false,
        quality: 90,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 16_000,
        audio_bitrate_kbps: 192,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "mkv.hevc",
        format: RenderFormat::MkvHevc,
        title: "Matroska MKV HEVC / H.265 (+ AAC)",
        summary: "MKV HEVC + AAC via Media Foundation",
        resolution: None,
        half_project: false,
        quality: 92,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 20_000,
        audio_bitrate_kbps: 256,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "mkv.av1",
        format: RenderFormat::MkvAv1,
        title: "Matroska MKV AV1 (+ AAC)",
        summary: "MKV AV1 + AAC via Media Foundation",
        resolution: None,
        half_project: false,
        quality: 90,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 10_000,
        audio_bitrate_kbps: 192,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
    RenderTemplate {
        id: "mkv.vp9",
        format: RenderFormat::MkvVp9,
        title: "Matroska MKV VP9 (+ AAC)",
        summary: "MKV VP9 + AAC via Media Foundation",
        resolution: None,
        half_project: false,
        quality: 90,
        include_audio: true,
        wav_bits: WavBits::Pcm16,
        video_bitrate_kbps: 12_000,
        audio_bitrate_kbps: 192,
        rate_control: RateControl::Constant,
        video_max_bitrate_kbps: 0,
        video_quality: 0,
    },
];

/// Categorias exibidas na lista lateral de `Preferências...`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum PrefsCategory {
    #[default]
    General,
    Appearance,
    Editing,
    VideoPreview,
    PreviewDevice,
    Audio,
    AudioDevice,
    MidiSyncControl,
    FileIo,
    Memory,
    AutoSave,
    Shortcuts,
    Integrations,
}

impl PrefsCategory {
    pub const ALL: [PrefsCategory; 13] = [
        PrefsCategory::General,
        PrefsCategory::Appearance,
        PrefsCategory::Editing,
        PrefsCategory::VideoPreview,
        PrefsCategory::PreviewDevice,
        PrefsCategory::Audio,
        PrefsCategory::AudioDevice,
        PrefsCategory::MidiSyncControl,
        PrefsCategory::FileIo,
        PrefsCategory::Memory,
        PrefsCategory::AutoSave,
        PrefsCategory::Shortcuts,
        PrefsCategory::Integrations,
    ];

    pub fn label_in(self, lang: Language) -> &'static str {
        let pt = match self {
            PrefsCategory::General => "Geral",
            PrefsCategory::Appearance => "Aparência e Layout",
            PrefsCategory::Editing => "Edição e Timeline",
            PrefsCategory::VideoPreview => "Vídeo e Prévia",
            PrefsCategory::PreviewDevice => "Dispositivo de Prévia",
            PrefsCategory::Audio => "Áudio",
            PrefsCategory::AudioDevice => "Dispositivo de Áudio",
            PrefsCategory::MidiSyncControl => "MIDI / Sync / Controle",
            PrefsCategory::FileIo => "E/S de Arquivos (File I/O)",
            PrefsCategory::Memory => "Memória e Desempenho",
            PrefsCategory::AutoSave => "Salvamento Automático",
            PrefsCategory::Shortcuts => "Atalhos e Controles",
            PrefsCategory::Integrations => "Aplicativos externos",
        };
        tr(lang, pt)
    }

    pub fn label(self) -> &'static str {
        self.label_in(Language::PtBr)
    }
}

struct SceneDetectJob {
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    rx: std::sync::mpsc::Receiver<Vec<Ticks>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum FxChooserItem {
    Native(FxKind),
    SavedChain(usize),
    Ofx {
        binary: String,
        identifier: String,
        label: String,
    },
    Vst3 {
        binary: String,
        class_id: String,
        name: String,
        is_instrument: bool,
    },
}

#[derive(Default)]
pub struct Dialogs {
    pub project_props: bool,
    pub event_props: Option<Id>,
    pub pan_crop: Option<Id>,
    pub track_motion: Option<Id>,
    /// Área da janela Movimento da trilha quando acoplada na janela
    /// principal (quadro anterior): com o mouse sobre ela, as teclas da
    /// janela não chegam aos atalhos da timeline.
    pub(crate) tm_kb_rect: Option<egui::Rect>,
    pub fx_target: Option<FxTarget>,
    pub(crate) fx_chooser_open: bool,
    fx_chooser_cat: usize,
    fx_chooser_filter: String,
    fx_chooser_selected: Option<FxChooserItem>,
    fx_chooser_snapshot: Option<Vec<FxInstance>>,
    pub(crate) fx_selected_slot: Option<usize>,
    pub gen_editor: Option<Id>,
    pub paste_attrs_open: bool,
    pub paste_attrs_mask: neoveg_engine::session::PasteAttributesMask,
    /// Diálogo *Colar repetindo* (Ctrl+B): número de cópias, espaçamento
    /// uniforme (senão uma após a outra) e o passo entre os inícios.
    pub paste_repeat_open: bool,
    pub paste_repeat_times: u32,
    pub paste_repeat_even: bool,
    pub paste_repeat_every: Ticks,
    pub take_chooser: Option<Id>,
    take_chooser_selected: Option<usize>,
    take_chooser_tex: Option<(egui::TextureHandle, (Id, usize))>,
    take_chooser_add_media: Option<Id>,
    take_chooser_name_buf: String,
    take_chooser_renamed_idx: Option<(Id, usize)>,
    pub scene_detect: Option<Id>,
    pub scene_detect_threshold: f32,
    pub scene_detect_min_frames: u32,
    pub scene_detect_markers: bool,
    pub scene_detect_cuts: Vec<Ticks>,
    pub scene_detect_analyzed: bool,
    scene_detect_job: Option<SceneDetectJob>,
    pub shortcuts: bool,
    pub prefs_open: bool,
    pub prefs_tab: PrefsCategory,
    /// Aba aberta nas Propriedades do projeto (0 Vídeo … 4 CD de áudio).
    pub project_props_tab: u8,
    prefs_draft: Option<Preferences>,
    prefs_orig: Option<(String, EditLayoutPrefs, String)>,
    prefs_orig_metrics: Option<(f32, f32)>,
    pub edit_layout_open: bool,
    edit_layout_draft: Option<EditLayoutPrefs>,
    edit_layout_orig: Option<(EditLayoutPrefs, String, f32, f32)>,
    shortcut_filter: String,
    pub capturing_shortcut: Option<&'static str>,
    pub save_layout_open: bool,
    pub save_layout_name: String,
    pub about: bool,
    pub goto_open: bool,
    goto_text: String,
    pub render: Option<RenderDialogState>,
    /// Modelos de renderização do usuário (`render_templates`).
    pub render_custom: Vec<crate::render_templates::CustomRenderTemplate>,
    pub render_use_loop: bool,
    pub render_done: Option<String>,
    /// Arquivo da última renderização concluída sem erro (botões Abrir e
    /// Abrir pasta da janela de conclusão).
    pub render_done_path: Option<PathBuf>,
    /// Opções da janela de progresso da renderização.
    pub render_open_folder_when_done: bool,
    pub render_close_when_done: bool,
    /// Desligar o computador ao terminar (só esta renderização, não fica salvo).
    pub render_shutdown_when_done: bool,
    pub(crate) render_speed: RenderSpeed,
    pub(crate) pc_tex: Option<(egui::TextureHandle, (Id, i64))>,
    /// Estado da janela Pan/Crop (ferramentas, área de trabalho, cursor).
    pub(crate) pc: crate::pan_crop_window::PanCropUi,
    /// Estado da janela Movimento da Trilha.
    pub(crate) tm: crate::track_motion_window::TrackMotionUi,
    edit_in_progress: bool,
    /// Arquivos aguardando confirmação para conversão.
    pub convert_offer: Option<crate::convert_dialog::ConvertOffer>,
    /// Vídeos grandes recém-importados aguardando a escolha (comprimir/proxy).
    pub large_import_offers: Vec<crate::large_import::LargeImportOffer>,
    /// Conversão em andamento.
    pub convert_job: Option<crate::convert_dialog::ConvertJob>,
    /// *Editar conjunto de botões visíveis* (botão Mais do cabeçalho de
    /// faixa): `true` = faixas de vídeo, e o rascunho dos botões.
    pub header_buttons: Option<(bool, neoveg_common::prefs::HeaderButtons)>,
    pub motion_track_src: Option<Id>,
    pub motion_track_target_is_track: bool,
    pub motion_track_target_event: Option<Id>,
    pub motion_track_target_track: Option<Id>,
    pub motion_track_invert: bool,
    pub motion_track_step: usize,
    pub motion_track_planar_4pt: bool,
    pub motion_track_perspective_pin: bool,
    pub motion_track_quad: neoveg_engine::engine::planar_track::PlanarQuad,
    save_preset_for: Option<(FxTarget, usize)>,
    save_preset_name: String,
    save_chain_target: Option<FxTarget>,
    save_chain_name: String,
    pub customize_toolbar_open: bool,
    pub customize_toolbar_draft: Option<Vec<String>>,
    customize_toolbar_filter: String,
    pub cmd_marker_open: bool,
    pub cmd_marker_label: String,
    pub cmd_marker_type: String,
    pub cmd_marker_arg: String,
    pub work_folders_open: bool,
    pub work_folders_draft: Option<neoveg_engine::model::WorkFolders>,
    pub burn_disc_open: bool,
    pub burn_disc_format: neoveg_engine::disc::DiscFormat,
    pub burn_disc_tv: neoveg_engine::disc::TvStandard,
    pub burn_disc_volume: String,
    pub burn_disc_dir: String,
    pub burn_disc_write_iso: bool,
    pub notes_ui: crate::project_notes::ProjectNotesUiState,
    pub adv_save: crate::dlg_advanced_save::AdvancedSaveUiState,
    /// Janela *Mídia não encontrada* (Localizar mídia ausente).
    pub relink: crate::dlg_relink::RelinkUiState,
    pub slideshow: crate::dlg_slideshow::SlideshowUiState,
    pub audio_tools: crate::dlg_audio_tools::AudioToolsUiState,
}

const PRESETS: [(&str, u32, u32, FrameRate); 12] = [
    ("HD 1080p 29,97", 1920, 1080, FrameRate::FPS_29_97),
    ("HD 1080p 30", 1920, 1080, FrameRate::FPS_30),
    ("HD 1080p 25 (PAL)", 1920, 1080, FrameRate::FPS_25),
    ("HD 1080p 24", 1920, 1080, FrameRate::FPS_24),
    ("HD 1080p 60", 1920, 1080, FrameRate::FPS_60),
    ("HD 720p 29,97", 1280, 720, FrameRate::FPS_29_97),
    ("HD 720p 30", 1280, 720, FrameRate::FPS_30),
    ("4K UHD 29,97", 3840, 2160, FrameRate::FPS_29_97),
    ("4K UHD 25", 3840, 2160, FrameRate::FPS_25),
    ("Vertical 1080x1920 30", 1080, 1920, FrameRate::FPS_30),
    ("Quadrado 1080x1080 30", 1080, 1080, FrameRate::FPS_30),
    ("SD 640x480 29,97", 640, 480, FrameRate::FPS_29_97),
];

/// Aba *Vídeo* das Propriedades do projeto. Devolve `true` se algo mudou.
fn project_video_tab(
    ui: &mut egui::Ui,
    lang: neoveg_common::Language,
    s: &mut crate::model::ProjectSettings,
) -> bool {
    let mut changed = false;
    egui::ComboBox::from_label(tr(lang, "Modelo"))
        .selected_text(tr(lang, "Escolher modelo..."))
        .show_ui(ui, |ui| {
            for (name, w, h, fps) in PRESETS {
                if ui.selectable_label(false, tr(lang, name)).clicked() {
                    s.width = w;
                    s.height = h;
                    s.fps = fps;
                    changed = true;
                }
            }
        });
    egui::Grid::new("pp").num_columns(2).show(ui, |ui| {
        ui.label(tr(lang, "Largura"));
        changed |= ui
            .add(egui::DragValue::new(&mut s.width).range(16..=8192))
            .changed();
        ui.end_row();
        ui.label(tr(lang, "Altura"));
        changed |= ui
            .add(egui::DragValue::new(&mut s.height).range(16..=8192))
            .changed();
        ui.end_row();
        ui.label(tr(lang, "Quadros por segundo"));
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("fps_std")
                .selected_text(s.fps.label_in(lang))
                .show_ui(ui, |ui| {
                    for f in FrameRate::STANDARD {
                        changed |= ui
                            .selectable_value(&mut s.fps, f, f.label_in(lang))
                            .changed();
                    }
                });
            let (mut num, mut den) = (s.fps.num, s.fps.den);
            let c_n = ui
                .add(egui::DragValue::new(&mut num).range(1..=240_000))
                .changed();
            ui.label("/");
            let c_d = ui
                .add(egui::DragValue::new(&mut den).range(1..=1001))
                .changed();
            if c_n || c_d {
                if let Some(fr) = FrameRate::new(num, den) {
                    let fv = fr.as_f64();
                    if (1.0..=240.0).contains(&fv) {
                        s.fps = fr;
                        changed = true;
                    }
                }
            }
            ui.add_enabled_ui(s.fps.is_ntsc_drop_eligible(), |ui| {
                changed |= ui
                    .checkbox(&mut s.drop_frame, tr(lang, "Drop-frame (;)"))
                    .on_hover_text(tr(lang, "SMPTE Drop-Frame para 29,97 / 59,94 qps"))
                    .changed();
            });
        });
        ui.end_row();
        ui.label(tr(lang, "Ordem dos campos"));
        egui::ComboBox::from_id_salt("pp_field_order")
            .selected_text(s.field_order.name_in(lang))
            .show_ui(ui, |ui| {
                for f in FieldOrder::ALL {
                    changed |= ui
                        .selectable_value(&mut s.field_order, f, f.name_in(lang))
                        .changed();
                }
            });
        ui.end_row();
        ui.label(tr(lang, "Rotação de saída"));
        egui::ComboBox::from_id_salt("pp_output_rotation")
            .selected_text(s.output_rotation.name_in(lang))
            .show_ui(ui, |ui| {
                for rot in OutputRotation::ALL {
                    changed |= ui
                        .selectable_value(&mut s.output_rotation, rot, rot.name_in(lang))
                        .changed();
                }
            });
        ui.end_row();
        ui.label(tr(lang, "Proporção do pixel"));
        changed |= ui
            .add(
                egui::DragValue::new(&mut s.pixel_aspect)
                    .range(0.1..=4.0)
                    .speed(0.001)
                    .fixed_decimals(4),
            )
            .changed();
        ui.end_row();
        ui.label(tr(lang, "Formato de pixel"));
        egui::ComboBox::from_id_salt("pixel_format")
            .selected_text(s.pixel_format.label())
            .show_ui(ui, |ui| {
                for pf in neoveg_engine::color::PixelFormat::ALL {
                    changed |= ui
                        .selectable_value(&mut s.pixel_format, pf, pf.label())
                        .changed();
                }
            });
        ui.end_row();
        ui.label(tr(lang, "Gama de composição"));
        egui::ComboBox::from_id_salt("compositing_gamma")
            .selected_text(s.compositing_gamma.label())
            .show_ui(ui, |ui| {
                for cg in neoveg_engine::color::CompositingGamma::ALL {
                    changed |= ui
                        .selectable_value(&mut s.compositing_gamma, cg, cg.label())
                        .changed();
                }
            });
        ui.end_row();
        ui.label(tr(lang, "Espaço de cor (ACES)"));
        egui::ComboBox::from_id_salt("project_color_space")
            .selected_text(s.color_space.label())
            .show_ui(ui, |ui| {
                for cs in neoveg_engine::color::ProjectColorSpace::ALL {
                    changed |= ui
                        .selectable_value(&mut s.color_space, cs, cs.label())
                        .changed();
                }
            });
        ui.end_row();
        ui.label(tr(lang, "Transformação de visualização"));
        egui::ComboBox::from_id_salt("view_transform")
            .selected_text(s.view_transform.label())
            .show_ui(ui, |ui| {
                for vt in neoveg_engine::color::ViewTransform::ALL {
                    changed |= ui
                        .selectable_value(&mut s.view_transform, vt, vt.label())
                        .changed();
                }
            });
        ui.end_row();
        ui.label(tr(lang, "Qualidade de renderização em resolução total"));
        egui::ComboBox::from_id_salt("pp_render_quality")
            .selected_text(s.render_quality.name_in(lang))
            .show_ui(ui, |ui| {
                for q in RenderQuality::ALL {
                    changed |= ui
                        .selectable_value(&mut s.render_quality, q, q.name_in(lang))
                        .changed();
                }
            });
        ui.end_row();
        ui.label(tr(lang, "Método de desentrelaçamento"));
        egui::ComboBox::from_id_salt("pp_deinterlace")
            .selected_text(s.deinterlace.name_in(lang))
            .show_ui(ui, |ui| {
                for d in DeinterlaceMethod::ALL {
                    changed |= ui
                        .selectable_value(&mut s.deinterlace, d, d.name_in(lang))
                        .changed();
                }
            });
        ui.end_row();
        ui.label(tr(lang, "Modo 3D Estereoscópico"));
        egui::ComboBox::from_id_salt("stereo_3d_mode")
            .selected_text(s.stereo_3d.label())
            .show_ui(ui, |ui| {
                for m3d in Stereo3dMode::ALL {
                    changed |= ui
                        .selectable_value(&mut s.stereo_3d, m3d, m3d.label())
                        .changed();
                }
            });
        ui.end_row();
        if s.stereo_3d != Stereo3dMode::Off {
            ui.label(tr(lang, "Distância interocular 3D"));
            changed |= ui
                .add(
                    egui::DragValue::new(&mut s.stereo_3d_interocular)
                        .range(0.0..=0.25)
                        .speed(0.002)
                        .fixed_decimals(3),
                )
                .changed();
            ui.end_row();
            ui.label(tr(lang, "Convergência 3D (Z)"));
            changed |= ui
                .add(
                    egui::DragValue::new(&mut s.stereo_3d_convergence)
                        .range(-1.0..=1.0)
                        .speed(0.01)
                        .fixed_decimals(3),
                )
                .changed();
            ui.end_row();
        }
        ui.label(tr(lang, "Cor de fundo"));
        changed |= ui.color_edit_button_rgb(&mut s.background).changed();
        ui.end_row();
    });
    changed |= ui
        .checkbox(
            &mut s.adapt_source_media,
            tr(
                lang,
                "Ajustar a mídia de origem para combinar com o projeto",
            ),
        )
        .changed();
    s.width = (s.width / 2).max(8) * 2;
    s.height = (s.height / 2).max(8) * 2;
    ui.separator();
    ui.label(
        egui::RichText::new(tr(
            lang,
            "Dimensões pares são exigidas pelos formatos 4:2:0.",
        ))
        .small()
        .weak(),
    );
    changed
}

impl Dialogs {
    pub fn open_prefs(&mut self, current: &Preferences) {
        self.prefs_draft = Some(current.clone());
        self.prefs_orig = Some((
            current.theme.clone(),
            current.edit_layout.clone(),
            current.language.clone(),
        ));
        self.prefs_orig_metrics = None;
        self.prefs_open = true;
    }

    pub fn open_edit_layout(
        &mut self,
        current: &Preferences,
        dock_height: f32,
        preview_ratio: f32,
    ) {
        self.edit_layout_draft = Some(current.edit_layout.clone());
        self.edit_layout_orig = Some((
            current.edit_layout.clone(),
            current.theme.clone(),
            dock_height,
            preview_ratio,
        ));
        self.edit_layout_open = true;
    }

    pub fn open_render(&mut self, p: &Project, proj_path: Option<&Path>) {
        let render_dir = p.work_folders.effective_render_exports(proj_path);
        let base = proj_path
            .and_then(|pp| pp.file_stem())
            .map(|stem| render_dir.join(format!("{}.avi", stem.to_string_lossy())))
            .unwrap_or_else(|| render_dir.join("render.avi"));
        let (
            path,
            format,
            template_id,
            filter,
            only_favorites,
            quality,
            include_audio,
            wav_bits,
            video_bitrate_kbps,
            audio_bitrate_kbps,
            (rate_control, video_max_bitrate_kbps, video_quality),
            (stretch_to_fill, use_output_rotation, loudness_log),
            (fps, match_project, template_name, template_notes),
        ) = match &self.render {
            Some(r) => (
                r.path.clone(),
                r.format,
                r.template_id.clone(),
                r.filter.clone(),
                r.only_favorites,
                r.quality,
                r.include_audio,
                r.wav_bits,
                r.video_bitrate_kbps,
                r.audio_bitrate_kbps,
                (r.rate_control, r.video_max_bitrate_kbps, r.video_quality),
                (r.stretch_to_fill, r.use_output_rotation, r.loudness_log),
                (
                    r.fps,
                    r.match_project,
                    r.template_name.clone(),
                    r.template_notes.clone(),
                ),
            ),
            None => (
                base.to_string_lossy().to_string(),
                RenderFormat::AviMjpeg,
                "avi.project".to_string(),
                String::new(),
                false,
                90,
                true,
                WavBits::Pcm16,
                12_000,
                192,
                (RateControl::Constant, 24_000, 70),
                (false, true, false),
                (None, false, String::new(), String::new()),
            ),
        };
        self.render = Some(RenderDialogState {
            format,
            template_id,
            filter,
            only_favorites,
            path,
            width: p.settings.width,
            height: p.settings.height,
            quality,
            include_audio,
            wav_bits,
            video_bitrate_kbps,
            audio_bitrate_kbps,
            rate_control,
            video_max_bitrate_kbps,
            video_quality,
            stretch_to_fill,
            use_output_rotation,
            loudness_log,
            fps,
            match_project,
            template_name,
            template_notes,
            customizing: false,
            show_all_formats: false,
        });
        self.render_custom = crate::render_templates::load();
        self.render_use_loop = p.loop_region.is_some() && self.render_use_loop;
    }
}

fn time_field(
    ui: &mut egui::Ui,
    value: &mut Ticks,
    fps: FrameRate,
    sample_rate: u32,
    fmt: TimeFormat,
    id: impl std::hash::Hash,
) -> bool {
    let key = egui::Id::new(id);
    let mut text = ui
        .data_mut(|d| d.get_temp::<String>(key))
        .unwrap_or_else(|| format_ticks(*value, fps, sample_rate, fmt));
    let r = ui.add(
        egui::TextEdit::singleline(&mut text)
            .desired_width(110.0)
            .font(egui::TextStyle::Monospace),
    );
    let mut changed = false;
    if r.has_focus() {
        ui.data_mut(|d| d.insert_temp(key, text.clone()));
    } else {
        ui.data_mut(|d| d.remove::<String>(key));
    }
    if r.lost_focus() {
        if let Some(t) = parse_time(&text, fps, sample_rate, fmt) {
            let t = t.max(Ticks::ZERO);
            if t != *value {
                *value = t;
                changed = true;
            }
        }
        ui.data_mut(|d| d.remove::<String>(key));
    }
    changed
}

fn curve_combo(ui: &mut egui::Ui, c: &mut Curve, id: impl std::hash::Hash, lang: Language) -> bool {
    let before = *c;
    egui::ComboBox::from_id_salt(id)
        .selected_text(c.name_in(lang))
        .show_ui(ui, |ui| {
            for k in Curve::ALL.iter().take(5) {
                ui.selectable_value(c, *k, k.name_in(lang));
            }
        });
    *c != before
}

impl App {
    /// Registra desfazer para edições feitas em diálogos (uma vez por gesto).
    pub(crate) fn dialog_change(&mut self) {
        if !self.dlg.edit_in_progress {
            let snap = (*self.session.snapshot).clone();
            self.session.undo.push(snap);
            self.session.redo.clear();
            self.dlg.edit_in_progress = true;
        }
        self.changed();
    }

    pub fn show_dialogs(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.pointer.any_down()) && !ctx.wants_keyboard_input() {
            self.dlg.edit_in_progress = false;
        }
        self.project_props_window(ctx);
        self.event_props_window(ctx);
        self.pan_crop_window(ctx);
        self.track_motion_window(ctx);
        self.fx_window(ctx);
        self.gen_editor_window(ctx);
        self.paste_attributes_window(ctx);
        self.paste_repeat_window(ctx);
        self.take_chooser_window(ctx);
        self.scene_detect_window(ctx);
        self.motion_track_window(ctx);
        self.burn_disc_window(ctx);
        self.render_window(ctx);
        self.render_progress_window(ctx);
        self.convert_windows(ctx);
        self.large_import_window(ctx);
        self.header_buttons_window(ctx);
        self.event_buttons_window(ctx);
        self.customize_toolbar_window(ctx);
        self.command_marker_window(ctx);
        crate::dlg_work_folders::show_work_folders_window(self, ctx);
        crate::dlg_relink::show_relink_window(self, ctx);
        crate::dlg_advanced_save::show_advanced_save_windows(self, ctx);
        crate::dlg_slideshow::show_slideshow_window(self, ctx);
        crate::dlg_audio_tools::show_audio_tools_windows(self, ctx);
        self.misc_windows(ctx);
    }

    fn customize_toolbar_window(&mut self, ctx: &egui::Context) {
        if !self.dlg.customize_toolbar_open {
            return;
        }
        let Some(mut draft) = self.dlg.customize_toolbar_draft.take() else {
            self.dlg.customize_toolbar_open = false;
            return;
        };
        let mut open = true;
        let mut save_close = false;
        let mut cancel_close = false;
        let mut restore_def = false;
        crate::dialog_window::DialogWindow::new("Personalizar barra de ferramentas")
            .id(egui::Id::new("customize_toolbar_win"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(600.0)
            .default_height(420.0)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.screen_rect().center())
            .show(ctx, |ui| {
                ui.label("Escolha quais comandos da Tabela Única aparecem na barra de ferramentas principal (VEGAS Pro p. 75).");
                ui.horizontal(|ui| {
                    ui.label("Filtrar:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.dlg.customize_toolbar_filter)
                            .desired_width(220.0),
                    );
                    if ui.button("＋ Separador (|)").clicked()
                        && draft.len() < neoveg_common::prefs::MAX_TOOLBAR_BUTTONS
                    {
                        draft.push("|".into());
                    }
                });
                ui.separator();
                let q = self.dlg.customize_toolbar_filter.trim().to_lowercase();
                ui.columns(2, |cols| {
                    cols[0].strong("Comandos disponíveis");
                    egui::ScrollArea::vertical()
                        .id_salt("ctb_avail")
                        .max_height(260.0)
                        .show(&mut cols[0], |ui| {
                            for cmd in COMMANDS {
                                if !q.is_empty()
                                    && !cmd.label.to_lowercase().contains(&q)
                                    && !cmd.id.to_lowercase().contains(&q)
                                {
                                    continue;
                                }
                                ui.horizontal(|ui| {
                                    let can_add = draft.len()
                                        < neoveg_common::prefs::MAX_TOOLBAR_BUTTONS;
                                    if ui
                                        .add_enabled(can_add, egui::Button::new("Adicionar →").small())
                                        .clicked()
                                    {
                                        draft.push(cmd.id.to_string());
                                    }
                                    ui.label(egui::RichText::new(cmd.label).small())
                                        .on_hover_text(cmd.id);
                                });
                            }
                        });

                    cols[1].strong(format!("Barra ativa ({})", draft.len()));
                    let mut move_up: Option<usize> = None;
                    let mut move_down: Option<usize> = None;
                    let mut remove_idx: Option<usize> = None;
                    egui::ScrollArea::vertical()
                        .id_salt("ctb_active")
                        .max_height(260.0)
                        .show(&mut cols[1], |ui| {
                            for (i, id) in draft.iter().enumerate() {
                                ui.horizontal(|ui| {
                                    let lbl = if id == "|" {
                                        "── Separador ──"
                                    } else {
                                        neoveg_engine::commands::find_command(id)
                                            .map(|c| c.label)
                                            .unwrap_or(id.as_str())
                                    };
                                    if i > 0 && ui.small_button("↑").clicked() {
                                        move_up = Some(i);
                                    }
                                    if i + 1 < draft.len() && ui.small_button("↓").clicked() {
                                        move_down = Some(i);
                                    }
                                    if ui.small_button("×").clicked() {
                                        remove_idx = Some(i);
                                    }
                                    ui.label(egui::RichText::new(lbl).small());
                                });
                            }
                        });
                    if let Some(i) = move_up {
                        draft.swap(i, i - 1);
                    }
                    if let Some(i) = move_down {
                        draft.swap(i, i + 1);
                    }
                    if let Some(i) = remove_idx {
                        draft.remove(i);
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("Restaurar padrão").clicked() {
                        restore_def = true;
                    }
                    if ui.button("OK").clicked() {
                        save_close = true;
                    }
                    if ui.button("Cancelar").clicked() {
                        cancel_close = true;
                    }
                });
            });

        if restore_def {
            draft = neoveg_common::prefs::default_toolbar_buttons();
        }
        if save_close {
            self.prefs.toolbar_buttons = draft;
            self.prefs.sanitize();
            let _ = self.prefs.save();
            self.dlg.customize_toolbar_open = false;
            self.set_status("Barra de ferramentas atualizada.");
        } else if !open || cancel_close {
            self.dlg.customize_toolbar_open = false;
        } else {
            self.dlg.customize_toolbar_draft = Some(draft);
        }
    }

    fn command_marker_window(&mut self, ctx: &egui::Context) {
        if !self.dlg.cmd_marker_open {
            return;
        }
        let mut open = true;
        let mut insert_now = false;
        let mut cancel_now = false;
        crate::dialog_window::DialogWindow::new("Inserir marcador de comando")
            .id(egui::Id::new("command_marker_win"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(360.0)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.screen_rect().center())
            .show(ctx, |ui| {
                ui.label("Insere um marcador de comando no cursor (TEXT, URL, CHAPTER ou personalizado, p. 725).");
                ui.separator();
                egui::Grid::new("cmd_marker_grid").num_columns(2).show(ui, |ui| {
                    ui.label("Rótulo:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.dlg.cmd_marker_label)
                            .desired_width(210.0),
                    );
                    ui.end_row();
                    ui.label("Comando:");
                    ui.horizontal(|ui| {
                        egui::ComboBox::from_id_salt("cmd_mk_preset")
                            .selected_text(if self.dlg.cmd_marker_type.is_empty() {
                                "TEXT"
                            } else {
                                self.dlg.cmd_marker_type.as_str()
                            })
                            .show_ui(ui, |ui| {
                                for k in ["TEXT", "URL", "WM_CAPTION", "CHAPTER"] {
                                    ui.selectable_value(
                                        &mut self.dlg.cmd_marker_type,
                                        k.to_string(),
                                        k,
                                    );
                                }
                            });
                        ui.add(
                            egui::TextEdit::singleline(&mut self.dlg.cmd_marker_type)
                                .desired_width(90.0),
                        );
                    });
                    ui.end_row();
                    ui.label("Parâmetro:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.dlg.cmd_marker_arg)
                            .desired_width(210.0),
                    );
                    ui.end_row();
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("Inserir marcador").clicked() {
                        insert_now = true;
                    }
                    if ui.button("Cancelar").clicked() {
                        cancel_now = true;
                    }
                });
            });

        if insert_now {
            self.session.insert_marker_kind(
                MarkerKind::Command,
                &self.dlg.cmd_marker_label,
                &self.dlg.cmd_marker_type,
                &self.dlg.cmd_marker_arg,
            );
            self.sync_after_session();
            self.dlg.cmd_marker_open = false;
        } else if !open || cancel_now {
            self.dlg.cmd_marker_open = false;
        }
    }

    /// *Editar conjunto de botões visíveis* (manual do VEGAS Pro 21, p. 69):
    /// quais botões aparecem no cabeçalho das faixas de vídeo ou de áudio.
    fn header_buttons_window(&mut self, ctx: &egui::Context) {
        use neoveg_common::prefs::HeaderButtons;
        let Some((video, mut draft)) = self.dlg.header_buttons else {
            return;
        };
        let lang = self.lang();
        let mut open = true;
        let mut done: Option<bool> = None;
        let title = if video {
            tr(lang, "Botões visíveis: faixas de vídeo")
        } else {
            tr(lang, "Botões visíveis: faixas de áudio")
        };
        crate::dialog_window::DialogWindow::new(title)
            .id(egui::Id::new("header_buttons_win"))
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.screen_rect().center())
            .show(ctx, |ui| {
                ui.checkbox(&mut draft.mute, tr(lang, "Mudo"));
                ui.checkbox(&mut draft.solo, tr(lang, "Solo"));
                ui.checkbox(&mut draft.lock, tr(lang, "Travar trilha (Lock)"));
                ui.checkbox(&mut draft.fx, tr(lang, "Efeitos da trilha (fx)"));
                ui.checkbox(
                    &mut draft.automation,
                    tr(lang, "Configurações de automação"),
                );
                if video {
                    ui.checkbox(&mut draft.compositing_mode, tr(lang, "Modo de composição"));
                    ui.checkbox(
                        &mut draft.track_motion,
                        tr(lang, "Movimento da trilha (Track Motion)"),
                    );
                    ui.checkbox(
                        &mut draft.parent_motion,
                        tr(lang, "Movimento da trilha pai (Parent Motion)"),
                    );
                    ui.checkbox(
                        &mut draft.compositing_child,
                        tr(lang, "Tornar filho de composição (Pai/Filho)"),
                    );
                    ui.checkbox(
                        &mut draft.bypass_motion_blur,
                        tr(lang, "Ignorar desfoque de movimento"),
                    );
                    ui.checkbox(
                        &mut draft.expand_layers,
                        tr(lang, "Expandir camadas da trilha (A/B)"),
                    );
                } else {
                    ui.checkbox(&mut draft.record_arm, tr(lang, "Armar para gravação"));
                    ui.checkbox(
                        &mut draft.record_input,
                        tr(lang, "Entrada de gravação (Record Input)"),
                    );
                    ui.checkbox(&mut draft.phase, tr(lang, "Inverter a fase da trilha"));
                }
                ui.checkbox(
                    &mut draft.height,
                    tr(lang, "Minimizar / Maximizar a altura"),
                );
                ui.label(
                    egui::RichText::new(tr(lang, "Os botões ocultos continuam no botão Mais (…)."))
                        .small()
                        .weak(),
                );
                ui.horizontal(|ui| {
                    if ui.button(tr(lang, "Mostrar todos")).clicked() {
                        draft = HeaderButtons::all(true);
                    }
                    if ui.button(tr(lang, "Ocultar todos")).clicked() {
                        draft = HeaderButtons::all(false);
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button(tr(lang, "OK")).clicked() {
                        done = Some(true);
                    }
                    if ui.button(tr(lang, "Cancelar")).clicked() {
                        done = Some(false);
                    }
                });
            });
        match done {
            Some(true) => {
                self.prefs.track_header.set(video, draft);
                let _ = self.prefs.save();
                self.sync_header_width_to_buttons();
                self.dlg.header_buttons = None;
            }
            Some(false) => self.dlg.header_buttons = None,
            None if !open => self.dlg.header_buttons = None,
            None => self.dlg.header_buttons = Some((video, draft)),
        }
    }

    fn event_buttons_window(&mut self, ctx: &egui::Context) {
        let Some(is_video) = self.event_buttons_dlg_video else {
            return;
        };
        let lang = self.lang();
        let mut open = true;
        let mut close_now = false;
        let list = if is_video {
            &self.prefs.event_hidden_buttons_video
        } else {
            &self.prefs.event_hidden_buttons_audio
        };
        let extra = if is_video {
            &self.prefs.event_extra_buttons_video
        } else {
            &self.prefs.event_extra_buttons_audio
        };
        let mut show_fx = !list.iter().any(|k| k == "fx");
        let mut show_pc = !list.iter().any(|k| k == "pan_crop");
        let mut show_gen = !list.iter().any(|k| k == "gen_media");
        let mut show_dur = !list.iter().any(|k| k == "duration");
        let mut show_mute = extra.iter().any(|k| k == "mute");
        let mut show_lock = extra.iter().any(|k| k == "lock");
        let mut show_loop = extra.iter().any(|k| k == "loop");
        let mut show_freeze = extra.iter().any(|k| k == "freeze_frame");
        let mut show_vel = extra.iter().any(|k| k == "velocity");
        let mut show_norm = extra.iter().any(|k| k == "normalize");
        let mut show_phase = extra.iter().any(|k| k == "invert_phase");
        let title = if is_video {
            tr(lang, "Botões visíveis nos eventos de vídeo")
        } else {
            tr(lang, "Botões visíveis nos eventos de áudio")
        };
        let mut changed = false;
        crate::dialog_window::DialogWindow::new(title)
            .id(egui::Id::new("event_buttons_win"))
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.screen_rect().center())
            .show(ctx, |ui| {
                changed |= ui
                    .checkbox(&mut show_fx, tr(lang, "Efeitos do evento (fx)"))
                    .changed();
                if is_video {
                    changed |= ui
                        .checkbox(&mut show_pc, tr(lang, "Pan/Crop do evento"))
                        .changed();
                    changed |= ui
                        .checkbox(&mut show_gen, tr(lang, "Mídia gerada"))
                        .changed();
                }
                changed |= ui
                    .checkbox(&mut show_dur, tr(lang, "Duração no cabeçalho do evento"))
                    .changed();
                ui.separator();
                changed |= ui
                    .checkbox(&mut show_mute, tr(lang, "Silenciar evento (Mudo)"))
                    .changed();
                changed |= ui
                    .checkbox(&mut show_lock, tr(lang, "Travar evento (Lock)"))
                    .changed();
                changed |= ui
                    .checkbox(&mut show_loop, tr(lang, "Loop do evento"))
                    .changed();
                if is_video {
                    changed |= ui
                        .checkbox(&mut show_freeze, tr(lang, "Congelar quadro (Freeze Frame)"))
                        .changed();
                    changed |= ui
                        .checkbox(&mut show_vel, tr(lang, "Envelope de velocidade"))
                        .changed();
                } else {
                    changed |= ui
                        .checkbox(&mut show_norm, tr(lang, "Normalizar áudio"))
                        .changed();
                    changed |= ui
                        .checkbox(&mut show_phase, tr(lang, "Inverter fase (Ø)"))
                        .changed();
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button(tr(lang, "Mostrar todos")).clicked() {
                        show_fx = true;
                        show_pc = true;
                        show_gen = true;
                        show_dur = true;
                        show_mute = true;
                        show_lock = true;
                        show_loop = true;
                        show_freeze = true;
                        show_vel = true;
                        show_norm = true;
                        show_phase = true;
                        changed = true;
                    }
                    if ui.button(tr(lang, "Ocultar todos")).clicked() {
                        show_fx = false;
                        show_pc = false;
                        show_gen = false;
                        show_dur = false;
                        show_mute = false;
                        show_lock = false;
                        show_loop = false;
                        show_freeze = false;
                        show_vel = false;
                        show_norm = false;
                        show_phase = false;
                        changed = true;
                    }
                    if ui.button(tr(lang, "Fechar")).clicked() {
                        close_now = true;
                    }
                });
            });
        if changed {
            let (list, extra) = if is_video {
                (
                    &mut self.prefs.event_hidden_buttons_video,
                    &mut self.prefs.event_extra_buttons_video,
                )
            } else {
                (
                    &mut self.prefs.event_hidden_buttons_audio,
                    &mut self.prefs.event_extra_buttons_audio,
                )
            };
            list.clear();
            if !show_fx {
                list.push("fx".into());
            }
            if is_video && !show_pc {
                list.push("pan_crop".into());
            }
            if is_video && !show_gen {
                list.push("gen_media".into());
            }
            if !show_dur {
                list.push("duration".into());
            }
            extra.clear();
            if show_mute {
                extra.push("mute".into());
            }
            if show_lock {
                extra.push("lock".into());
            }
            if show_loop {
                extra.push("loop".into());
            }
            if is_video {
                if show_freeze {
                    extra.push("freeze_frame".into());
                }
                if show_vel {
                    extra.push("velocity".into());
                }
            } else {
                if show_norm {
                    extra.push("normalize".into());
                }
                if show_phase {
                    extra.push("invert_phase".into());
                }
            }
            self.prefs.sanitize();
            let _ = self.prefs.save();
        }
        if !open || close_now {
            self.event_buttons_dlg_video = None;
        }
    }

    fn paste_attributes_window(&mut self, ctx: &egui::Context) {
        if !self.dlg.paste_attrs_open {
            return;
        }
        let mut open = true;
        let mut apply = false;
        let mut cancel = false;
        let mut mask = self.dlg.paste_attrs_mask;
        crate::dialog_window::DialogWindow::new("Colar atributos do evento")
            .id(egui::Id::new("paste_attrs_win"))
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.screen_rect().center())
            .show(ctx, |ui| {
                ui.label("Escolha os atributos da área de transferência para aplicar aos eventos selecionados:");
                ui.separator();
                ui.checkbox(&mut mask.fx, "Cadeia de efeitos (Video FX / Audio FX)");
                ui.checkbox(&mut mask.pan_crop, "Pan/Crop (quadros-chave)");
                ui.checkbox(&mut mask.gain_db, "Ganho de áudio (dB)");
                ui.checkbox(&mut mask.rate, "Taxa de reprodução (Velocidade)");
                ui.checkbox(&mut mask.pitch, "Tom (Pitch Shift / Preservar tom)");
                ui.checkbox(&mut mask.fades, "Fades de entrada e saída");
                ui.checkbox(&mut mask.switches, "Opções (Mudo, Loop, Reverso, Proporção)");
                ui.checkbox(&mut mask.transition, "Transição de entrada");
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("Marcar tudo").clicked() {
                        mask = neoveg_engine::session::PasteAttributesMask::ALL;
                    }
                    if ui.button("Desmarcar tudo").clicked() {
                        mask = neoveg_engine::session::PasteAttributesMask {
                            fx: false,
                            pan_crop: false,
                            gain_db: false,
                            rate: false,
                            pitch: false,
                            fades: false,
                            switches: false,
                            transition: false,
                        };
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    let can_apply =
                        mask.any() && !self.clipboard.is_empty() && !self.sel_events.is_empty();
                    if ui
                        .add_enabled(can_apply, egui::Button::new("Aplicar"))
                        .clicked()
                    {
                        apply = true;
                    }
                    if ui.button("Cancelar").clicked() {
                        cancel = true;
                    }
                });
            });
        self.dlg.paste_attrs_mask = mask;
        if apply {
            self.session.paste_attributes(mask);
            self.sync_after_session();
            self.dlg.paste_attrs_open = false;
        } else if !open || cancel {
            self.dlg.paste_attrs_open = false;
        }
    }

    /// Diálogo **Colar repetindo** (Ctrl+B; manual do VEGAS Pro 21, "Pasting
    /// the contents of the clipboard multiple times").
    fn paste_repeat_window(&mut self, ctx: &egui::Context) {
        if !self.dlg.paste_repeat_open {
            return;
        }
        let lang = self.lang();
        let (fps, sr) = (self.project.settings.fps, self.project.settings.sample_rate);
        let fmt = self.opts.time_format;
        let has_clip = !self.clipboard.is_empty();
        let mut times = self
            .dlg
            .paste_repeat_times
            .clamp(1, neoveg_engine::session::MAX_PASTE_REPEAT);
        let mut even = self.dlg.paste_repeat_even;
        let mut every = self.dlg.paste_repeat_every.max(Ticks::ZERO);
        let mut open = true;
        let mut ok = false;
        let mut cancel = false;
        crate::dialog_window::DialogWindow::new(tr(lang, "Colar repetindo"))
            .id(egui::Id::new("paste_repeat_win"))
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.screen_rect().center())
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(tr(lang, "Número de vezes:"));
                    ui.add(
                        egui::DragValue::new(&mut times)
                            .range(1..=neoveg_engine::session::MAX_PASTE_REPEAT),
                    );
                });
                ui.radio_value(&mut even, false, tr(lang, "Uma após a outra"));
                ui.radio_value(&mut even, true, tr(lang, "Espaçamento uniforme"));
                ui.add_enabled_ui(even, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(tr(lang, "Colar a cada:"));
                        time_field(ui, &mut every, fps, sr, fmt, "paste_repeat_every");
                    });
                });
                ui.separator();
                ui.horizontal(|ui| {
                    let can = has_clip && (!even || every > Ticks::ZERO);
                    if ui
                        .add_enabled(can, egui::Button::new(tr(lang, "OK")))
                        .clicked()
                    {
                        ok = true;
                    }
                    if ui.button(tr(lang, "Cancelar")).clicked() {
                        cancel = true;
                    }
                });
            });
        self.dlg.paste_repeat_times = times;
        self.dlg.paste_repeat_even = even;
        self.dlg.paste_repeat_every = every;
        if ok {
            let n = self
                .session
                .paste_repeat(times, if even { Some(every) } else { None });
            self.sync_after_session();
            self.set_status(tr_args(
                lang,
                "{n} evento(s) colado(s) por Colar repetindo.",
                &[("n", &n)],
            ));
            self.dlg.paste_repeat_open = false;
        } else if !open || cancel {
            self.dlg.paste_repeat_open = false;
        }
    }

    /// Diálogo **Take Chooser** (manual do VEGAS Pro 21, p. 347): lista os takes
    /// do evento selecionado, mostra miniatura de pré-visualização, permite
    /// renomear, reordenar, adicionar mídia como take e definir o take ativo.
    fn take_chooser_window(&mut self, ctx: &egui::Context) {
        use neoveg_engine::{model::Take, takes};

        let Some(id) = self.dlg.take_chooser else {
            return;
        };
        let Some((ti, ei)) = self.project.find_event(id) else {
            self.dlg.take_chooser = None;
            self.dlg.take_chooser_tex = None;
            return;
        };
        let is_video = self.project.tracks[ti].kind == TrackKind::Video;
        let track_locked = self.project.tracks[ti].locked;
        let ev = self.project.tracks[ti].events[ei].clone();
        let list = takes::takes(&ev);
        let active = takes::active_index(&ev);
        let sel_idx = self
            .dlg
            .take_chooser_selected
            .filter(|&i| i < list.len())
            .unwrap_or(active);
        if self.dlg.take_chooser_renamed_idx != Some((id, sel_idx)) {
            self.dlg.take_chooser_name_buf = list
                .get(sel_idx)
                .map(|t| t.name.clone())
                .unwrap_or_default();
            self.dlg.take_chooser_renamed_idx = Some((id, sel_idx));
        }

        // Prévia visual do take selecionado (para faixas de vídeo)
        if is_video {
            let key = (id, sel_idx);
            let need_tex = self
                .dlg
                .take_chooser_tex
                .as_ref()
                .is_none_or(|(_, k)| *k != key);
            if need_tex {
                if let Some(tk) = list.get(sel_idx) {
                    if let Some(m) = self.project.media(tk.media_id).cloned() {
                        let local = if (self.cursor >= ev.start && self.cursor <= ev.end())
                            && ev.length > Ticks::ZERO
                        {
                            self.cursor - ev.start
                        } else {
                            ev.length.div_i64(2)
                        };
                        let raw_t = tk.offset + ev.rate.scale_ticks(local);
                        let mt = match m.duration {
                            Some(d) if d > Ticks::ZERO => raw_t.clamp_safe(Ticks::ZERO, d),
                            _ => raw_t.max(Ticks::ZERO),
                        };
                        if let Some(img) = self.media.video_frame(&m, mt, 288, 162) {
                            let ci = super::rgba_to_color_image(&img);
                            let tex = ctx.load_texture(
                                "take_chooser_preview",
                                ci,
                                egui::TextureOptions::LINEAR,
                            );
                            self.dlg.take_chooser_tex = Some((tex, key));
                        } else {
                            self.dlg.take_chooser_tex = None;
                        }
                    }
                }
            }
        } else {
            self.dlg.take_chooser_tex = None;
        }

        let sel_take_opt = list.get(sel_idx).cloned();
        let sel_media_info = sel_take_opt
            .as_ref()
            .and_then(|tk| self.project.media(tk.media_id))
            .map(|m| (m.name.clone(), m.info.clone()));
        let add_candidates: Vec<(Id, String)> = self
            .project
            .media
            .iter()
            .filter(|m| if is_video { m.has_video } else { m.has_audio })
            .map(|m| (m.id, m.name.clone()))
            .collect();
        if self
            .dlg
            .take_chooser_add_media
            .is_none_or(|mid| !add_candidates.iter().any(|(cid, _)| *cid == mid))
        {
            self.dlg.take_chooser_add_media = add_candidates.first().map(|(cid, _)| *cid);
        }

        let mut open = true;
        let mut new_sel = sel_idx;
        let mut activate_idx: Option<usize> = None;
        let mut move_delta: Option<isize> = None;
        let mut delete_idx: Option<usize> = None;
        let mut rename_apply: Option<(usize, String)> = None;
        let mut add_media: Option<Id> = None;
        let mut close_dlg = false;

        let editable = !track_locked && !ev.locked;
        crate::dialog_window::DialogWindow::new(format!("Escolher take — {}", ev.name))
            .id(egui::Id::new("take_chooser_win"))
            .open(&mut open)
            .resizable(true)
            .default_size([560.0, 360.0])
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.screen_rect().center())
            .show(ctx, |ui| {
                ui.columns(2, |cols| {
                    let left = &mut cols[0];
                    left.label(
                        egui::RichText::new(format!(
                            "Takes do evento ({} de {})",
                            active + 1,
                            list.len()
                        ))
                        .strong(),
                    );
                    left.add_space(4.0);
                    egui::ScrollArea::vertical()
                        .id_salt("take_chooser_list")
                        .max_height(190.0)
                        .show(left, |ui| {
                            for (idx, tk) in list.iter().enumerate() {
                                let name = takes::display_name(tk, |mid| {
                                    self.project.media(mid).map(|m| m.name.clone())
                                });
                                let tag = if idx == active { " [Ativo]" } else { "" };
                                let resp = ui.selectable_label(
                                    idx == sel_idx,
                                    format!("{}. {name}{tag}", idx + 1),
                                );
                                if resp.clicked() {
                                    new_sel = idx;
                                }
                                if resp.double_clicked() && editable {
                                    new_sel = idx;
                                    activate_idx = Some(idx);
                                    close_dlg = true;
                                }
                            }
                        });
                    left.add_space(4.0);
                    left.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(editable && sel_idx != active, egui::Button::new("Ativar"))
                            .clicked()
                        {
                            activate_idx = Some(sel_idx);
                        }
                        if ui
                            .add_enabled(editable && sel_idx > 0, egui::Button::new("Subir"))
                            .clicked()
                        {
                            move_delta = Some(-1);
                        }
                        if ui
                            .add_enabled(
                                editable && sel_idx + 1 < list.len(),
                                egui::Button::new("Descer"),
                            )
                            .clicked()
                        {
                            move_delta = Some(1);
                        }
                        if ui
                            .add_enabled(editable && list.len() > 1, egui::Button::new("Excluir"))
                            .clicked()
                        {
                            delete_idx = Some(sel_idx);
                        }
                    });
                    if !add_candidates.is_empty() {
                        left.separator();
                        left.label(egui::RichText::new("Adicionar mídia como take:").small());
                        let sel_add_label = self
                            .dlg
                            .take_chooser_add_media
                            .and_then(|mid| {
                                add_candidates
                                    .iter()
                                    .find(|(cid, _)| *cid == mid)
                                    .map(|(_, n)| n.as_str())
                            })
                            .unwrap_or("Selecionar mídia...");
                        left.horizontal(|ui| {
                            egui::ComboBox::from_id_salt("take_chooser_add_combo")
                                .selected_text(sel_add_label)
                                .width(155.0)
                                .show_ui(ui, |ui| {
                                    for (cid, cname) in &add_candidates {
                                        ui.selectable_value(
                                            &mut self.dlg.take_chooser_add_media,
                                            Some(*cid),
                                            cname,
                                        );
                                    }
                                });
                            if ui
                                .add_enabled(
                                    editable && self.dlg.take_chooser_add_media.is_some(),
                                    egui::Button::new("+ Take"),
                                )
                                .clicked()
                            {
                                add_media = self.dlg.take_chooser_add_media;
                            }
                        });
                    }

                    let right = &mut cols[1];
                    right.label(egui::RichText::new("Prévia e propriedades").strong());
                    right.add_space(4.0);
                    let preview_size = egui::vec2(240.0, 135.0);
                    let (prev_rect, _) =
                        right.allocate_exact_size(preview_size, egui::Sense::hover());
                    right.painter().rect_filled(
                        prev_rect,
                        2.0,
                        egui::Color32::from_rgb(18, 20, 24),
                    );
                    if let Some((tex, key)) = &self.dlg.take_chooser_tex {
                        if *key == (id, sel_idx) {
                            let ts = tex.size_vec2();
                            let scale = (prev_rect.width() / ts.x.max(1.0))
                                .min(prev_rect.height() / ts.y.max(1.0));
                            let draw_sz = ts * scale;
                            let draw_r = egui::Rect::from_center_size(prev_rect.center(), draw_sz);
                            right.painter().image(
                                tex.id(),
                                draw_r,
                                egui::Rect::from_min_max(
                                    egui::pos2(0.0, 0.0),
                                    egui::pos2(1.0, 1.0),
                                ),
                                egui::Color32::WHITE,
                            );
                        }
                    } else {
                        let msg = if is_video {
                            "(Sem quadro decodificado)"
                        } else {
                            "Evento de áudio"
                        };
                        right.painter().text(
                            prev_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            msg,
                            egui::FontId::proportional(11.0),
                            self.theme.text_muted,
                        );
                    }
                    right.add_space(6.0);
                    if let Some((mname, minfo)) = &sel_media_info {
                        right.label(egui::RichText::new(format!("Mídia: {mname}")).small());
                        if !minfo.is_empty() {
                            right.label(
                                egui::RichText::new(minfo)
                                    .small()
                                    .color(self.theme.text_muted),
                            );
                        }
                    }
                    if let Some(tk) = &sel_take_opt {
                        right.label(
                            egui::RichText::new(format!("Offset: {}", self.fmt_time(tk.offset)))
                                .small(),
                        );
                    }
                    right.add_space(4.0);
                    right.horizontal(|ui| {
                        ui.label("Nome:");
                        let te = ui.add_enabled(
                            editable,
                            egui::TextEdit::singleline(&mut self.dlg.take_chooser_name_buf)
                                .desired_width(130.0),
                        );
                        let enter_pressed =
                            te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if (enter_pressed
                            || ui
                                .add_enabled(editable, egui::Button::new("Salvar"))
                                .clicked())
                            && editable
                        {
                            rename_apply =
                                Some((sel_idx, self.dlg.take_chooser_name_buf.trim().to_string()));
                        }
                    });
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.add_enabled(editable, egui::Button::new("OK")).clicked() {
                        activate_idx = Some(new_sel);
                        close_dlg = true;
                    }
                    if ui.button("Fechar").clicked() {
                        close_dlg = true;
                    }
                });
            });

        self.dlg.take_chooser_selected = Some(new_sel);

        if let Some((ridx, new_name)) = rename_apply {
            let mut updated = list.clone();
            if let Some(tk) = updated.get_mut(ridx) {
                if tk.name != new_name {
                    tk.name = new_name;
                    self.checkpoint();
                    if let Some(ev_mut) = self.project.event_mut(id) {
                        takes::replace_takes(ev_mut, updated, active);
                    }
                    self.changed();
                }
            }
        }
        if let Some(delta) = move_delta {
            let target = sel_idx as isize + delta;
            if target >= 0 && (target as usize) < list.len() {
                let tidx = target as usize;
                let mut reordered = list.clone();
                reordered.swap(sel_idx, tidx);
                let new_active = if active == sel_idx {
                    tidx
                } else if active == tidx {
                    sel_idx
                } else {
                    active
                };
                self.checkpoint();
                if let Some(ev_mut) = self.project.event_mut(id) {
                    takes::replace_takes(ev_mut, reordered, new_active);
                }
                self.dlg.take_chooser_selected = Some(tidx);
                self.dlg.take_chooser_renamed_idx = None;
                self.dlg.take_chooser_tex = None;
                self.changed();
            }
        }
        if let Some(didx) = delete_idx {
            self.checkpoint();
            let removed = self
                .project
                .event_mut(id)
                .is_some_and(|ev_mut| takes::delete_take(ev_mut, didx));
            if removed {
                let next_sel = didx.min(list.len().saturating_sub(2));
                self.dlg.take_chooser_selected = Some(next_sel);
                self.dlg.take_chooser_renamed_idx = None;
                self.dlg.take_chooser_tex = None;
                self.changed();
            } else {
                self.undo.pop();
            }
        }
        if let Some(mid) = add_media {
            if let Some(m) = self.project.media(mid).cloned() {
                let tk = Take {
                    media_id: m.id,
                    offset: Ticks::ZERO,
                    name: m.name,
                };
                self.checkpoint();
                let added = self
                    .project
                    .event_mut(id)
                    .is_some_and(|ev_mut| takes::add_take(ev_mut, tk, true));
                if added {
                    let next_active = list.len();
                    self.dlg.take_chooser_selected = Some(next_active);
                    self.dlg.take_chooser_renamed_idx = None;
                    self.dlg.take_chooser_tex = None;
                    self.changed();
                } else {
                    self.undo.pop();
                }
            }
        }
        if let Some(aidx) = activate_idx {
            if aidx != active {
                self.session.set_active_take(id, aidx);
                self.sync_after_session();
            }
        }
        if !open || close_dlg {
            self.dlg.take_chooser = None;
            self.dlg.take_chooser_tex = None;
            self.dlg.take_chooser_renamed_idx = None;
        }
    }

    pub(crate) fn open_scene_detect_for(&mut self, event_id: Id) {
        self.dlg.scene_detect = Some(event_id);
        if self.dlg.scene_detect_threshold < 5.0 {
            self.dlg.scene_detect_threshold = 35.0;
        }
        if self.dlg.scene_detect_min_frames == 0 {
            self.dlg.scene_detect_min_frames = 6;
        }
        self.dlg.scene_detect_cuts.clear();
        self.dlg.scene_detect_analyzed = false;
        self.dlg.scene_detect_job = None;
    }

    /// Diálogo **Detecção de Cenas e Cortes** (manual do VEGAS Pro 21, p. 300).
    fn scene_detect_window(&mut self, ctx: &egui::Context) {
        use neoveg_engine::engine::scene_detect::{detect_cuts_in_media, SceneDetectConfig};
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::mpsc;

        // Consulta resultado de análise assíncrona em andamento.
        let mut finished_cuts: Option<Vec<Ticks>> = None;
        let mut cancel_job = false;
        if let Some(job) = &self.dlg.scene_detect_job {
            match job.rx.try_recv() {
                Ok(cuts) => {
                    finished_cuts = Some(cuts);
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    finished_cuts = Some(Vec::new());
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(50));
                }
            }
        }
        if let Some(cuts) = finished_cuts {
            self.dlg.scene_detect_cuts = cuts;
            self.dlg.scene_detect_analyzed = true;
            self.dlg.scene_detect_job = None;
        }

        let Some(id) = self.dlg.scene_detect else {
            return;
        };
        let Some((ti, ei)) = self.project.find_event(id) else {
            self.dlg.scene_detect = None;
            return;
        };
        let ev = self.project.tracks[ti].events[ei].clone();
        let Some(media_item) = self.project.media(ev.media_id).cloned() else {
            self.dlg.scene_detect = None;
            return;
        };

        let mut open = true;
        let mut start_scan = false;
        let mut apply = false;
        let mut close = false;
        let running = self.dlg.scene_detect_job.is_some();

        crate::dialog_window::DialogWindow::new(format!("Detectar cenas e cortes — {}", ev.name))
            .id(egui::Id::new("scene_detect_win"))
            .open(&mut open)
            .resizable(false)
            .default_width(380.0)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.screen_rect().center())
            .show(ctx, |ui| {
                ui.label("Analisa diferenças visuais entre quadros consecutivos do evento selecionado para localizar mudanças de plano.");
                ui.separator();
                egui::Grid::new("scene_detect_grid")
                    .num_columns(2)
                    .show(ui, |ui| {
                        ui.label("Sensibilidade ao corte (%)");
                        ui.add_enabled(
                            !running,
                            egui::Slider::new(&mut self.dlg.scene_detect_threshold, 10.0..=90.0)
                                .fixed_decimals(0)
                                .suffix(" %"),
                        );
                        ui.end_row();
                        ui.label("Duração mínima da cena");
                        ui.add_enabled(
                            !running,
                            egui::DragValue::new(&mut self.dlg.scene_detect_min_frames)
                                .range(2..=120)
                                .suffix(" quadros"),
                        );
                        ui.end_row();
                        ui.label("Ação");
                        ui.vertical(|ui| {
                            ui.radio_value(
                                &mut self.dlg.scene_detect_markers,
                                false,
                                "Dividir evento nos cortes detectados",
                            );
                            ui.radio_value(
                                &mut self.dlg.scene_detect_markers,
                                true,
                                "Inserir marcadores de cena na timeline",
                            );
                        });
                        ui.end_row();
                    });
                ui.separator();
                if running {
                    ui.horizontal(|ui| {
                        crate::splash::spinner_inline(
                            ui,
                            ui.input(|i| i.time as f32),
                            16.0,
                            &self.theme,
                        );
                        ui.label("Analisando quadros do evento...");
                        if ui.button("Cancelar").clicked() {
                            cancel_job = true;
                        }
                    });
                } else {
                    if self.dlg.scene_detect_analyzed {
                        let msg = if self.dlg.scene_detect_cuts.is_empty() {
                            "Nenhum corte detectado com esse limiar.".to_string()
                        } else {
                            format!(
                                "{} corte(s) de cena detectado(s).",
                                self.dlg.scene_detect_cuts.len()
                            )
                        };
                        ui.label(egui::RichText::new(msg).strong());
                    }
                    ui.horizontal(|ui| {
                        if ui.button("Analisar clipe").clicked() {
                            start_scan = true;
                        }
                        if ui
                            .add_enabled(
                                !self.dlg.scene_detect_cuts.is_empty(),
                                egui::Button::new("Aplicar na timeline"),
                            )
                            .clicked()
                        {
                            apply = true;
                        }
                        if ui.button("Fechar").clicked() {
                            close = true;
                        }
                    });
                }
            });

        if cancel_job {
            if let Some(job) = self.dlg.scene_detect_job.take() {
                job.cancel.store(true, Ordering::Relaxed);
            }
        }
        if start_scan {
            let cancel = std::sync::Arc::new(AtomicBool::new(false));
            let cancel_w = cancel.clone();
            let cache = self.media.clone();
            let fd = self
                .project
                .settings
                .frame_dur()
                .max(Ticks::from_millis_i64(15));
            let content_len = ev.rate.scale_ticks(ev.length).max(fd);
            let range = (ev.offset, ev.offset + content_len);
            let step = Ticks::from_raw(fd.0.saturating_mul(2)).max(Ticks::from_millis_i64(33));
            let cfg = SceneDetectConfig {
                threshold: (self.dlg.scene_detect_threshold / 100.0).clamp(0.1, 0.9),
                min_scene_ticks: Ticks::from_raw(
                    fd.0.saturating_mul(i64::from(self.dlg.scene_detect_min_frames.max(2))),
                ),
                sample_w: 64,
                sample_h: 36,
            };
            let (tx, rx) = mpsc::channel();
            self.dlg.scene_detect_analyzed = false;
            self.dlg.scene_detect_cuts.clear();
            if crate::util::spawn("scene-detect", move || {
                let cuts =
                    detect_cuts_in_media(&media_item, &cache, range, step, cfg, Some(&cancel_w));
                let _ = tx.send(cuts);
            })
            .is_ok()
            {
                self.dlg.scene_detect_job = Some(SceneDetectJob { cancel, rx });
            } else {
                self.set_status("Não foi possível iniciar o worker de detecção de cenas.");
            }
        }
        if apply {
            let cuts = self.dlg.scene_detect_cuts.clone();
            let as_markers = self.dlg.scene_detect_markers;
            self.session.apply_scene_cuts(id, &cuts, as_markers);
            self.sync_after_session();
            self.dlg.scene_detect = None;
        }
        if !open || close {
            if let Some(job) = self.dlg.scene_detect_job.take() {
                job.cancel.store(true, Ordering::Relaxed);
            }
            self.dlg.scene_detect = None;
        }
    }

    fn motion_track_window(&mut self, ctx: &egui::Context) {
        let lang = self.lang();
        let Some(src_id) = self.dlg.motion_track_src else {
            return;
        };
        let Some((src_ti, src_ei)) = self.project.find_event(src_id) else {
            self.dlg.motion_track_src = None;
            return;
        };
        let src_name = self.project.tracks[src_ti].events[src_ei].name.clone();
        let video_events: Vec<(Id, String)> = self
            .project
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Video && !t.is_folder)
            .flat_map(|t| t.events.iter().map(|e| (e.id, e.name.clone())))
            .collect();
        let video_tracks: Vec<(Id, String)> = self
            .project
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Video && !t.is_folder)
            .map(|t| (t.id, t.name.clone()))
            .collect();

        if self.dlg.motion_track_target_event.is_none() {
            self.dlg.motion_track_target_event = Some(src_id);
        }
        if self.dlg.motion_track_target_track.is_none() {
            self.dlg.motion_track_target_track = video_tracks.first().map(|t| t.0);
        }
        if self.dlg.motion_track_step == 0 {
            self.dlg.motion_track_step = 1;
        }

        let mut open = true;
        let mut run_track = false;
        let mut close = false;
        crate::dialog_window::DialogWindow::new(format!("Rastreamento de Movimento — {src_name}"))
            .id(egui::Id::new("motion_track_win"))
            .open(&mut open)
            .resizable(false)
            .default_width(390.0)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.screen_rect().center())
            .show(ctx, |ui| {
                ui.label("Rastreia o deslocamento planar quadro a quadro no evento de vídeo selecionado e gera quadros-chave (Planar / Pan/Crop / Track Motion).");
                ui.separator();
                ui.label("Destino dos quadros-chave:");
                ui.radio_value(
                    &mut self.dlg.motion_track_target_is_track,
                    false,
                    "Pan/Crop de evento de vídeo",
                );
                if !self.dlg.motion_track_target_is_track {
                    let sel_ev_label = self
                        .dlg
                        .motion_track_target_event
                        .and_then(|id| video_events.iter().find(|e| e.0 == id))
                        .map(|e| e.1.clone())
                        .unwrap_or_else(|| src_name.clone());
                    egui::ComboBox::from_id_salt("mt_target_event")
                        .selected_text(sel_ev_label)
                        .show_ui(ui, |ui| {
                            for (eid, ename) in &video_events {
                                ui.selectable_value(
                                    &mut self.dlg.motion_track_target_event,
                                    Some(*eid),
                                    ename,
                                );
                            }
                        });
                }
                ui.radio_value(
                    &mut self.dlg.motion_track_target_is_track,
                    true,
                    "Movimento da trilha (Track Motion)",
                );
                if self.dlg.motion_track_target_is_track {
                    let sel_tr_label = self
                        .dlg
                        .motion_track_target_track
                        .and_then(|id| video_tracks.iter().find(|t| t.0 == id))
                        .map(|t| t.1.clone())
                        .unwrap_or_else(|| "Selecionar trilha".into());
                    egui::ComboBox::from_id_salt("mt_target_track")
                        .selected_text(sel_tr_label)
                        .show_ui(ui, |ui| {
                            for (tid, tname) in &video_tracks {
                                ui.selectable_value(
                                    &mut self.dlg.motion_track_target_track,
                                    Some(*tid),
                                    tname,
                                );
                            }
                        });
                }
                ui.add_space(4.0);
                ui.checkbox(
                    &mut self.dlg.motion_track_planar_4pt,
                    tr(lang, "Rastreamento planar de 4 pontos (escala / rotação / perspectiva)"),
                );
                if self.dlg.motion_track_planar_4pt {
                    if !self.dlg.motion_track_target_is_track {
                        ui.checkbox(
                            &mut self.dlg.motion_track_perspective_pin,
                            tr(lang, "Aplicar fixação em perspectiva (Corner Pin 4 pontos)"),
                        );
                    }
                    let corner_labels = ["SE", "SD", "ID", "IE"];
                    egui::Grid::new("mt_planar_corners")
                        .num_columns(3)
                        .spacing([6.0, 2.0])
                        .show(ui, |ui| {
                            for (ci, lbl) in corner_labels.iter().enumerate() {
                                ui.label(egui::RichText::new(*lbl).small().strong());
                                ui.add(
                                    egui::DragValue::new(&mut self.dlg.motion_track_quad.corners[ci][0])
                                        .range(0.0..=1.0)
                                        .speed(0.01)
                                        .prefix("X "),
                                );
                                ui.add(
                                    egui::DragValue::new(&mut self.dlg.motion_track_quad.corners[ci][1])
                                        .range(0.0..=1.0)
                                        .speed(0.01)
                                        .prefix("Y "),
                                );
                                ui.end_row();
                            }
                        });
                }
                ui.checkbox(
                    &mut self.dlg.motion_track_invert,
                    "Inverter movimento (estabilizar / travar ponto)",
                );
                ui.horizontal(|ui| {
                    ui.label("Amostragem (quadros)");
                    ui.add(
                        egui::DragValue::new(&mut self.dlg.motion_track_step)
                            .range(1..=30)
                            .suffix(" q"),
                    );
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("Rastrear e aplicar keyframes").clicked() {
                        run_track = true;
                    }
                    if ui.button("Fechar").clicked() {
                        close = true;
                    }
                });
            });

        if run_track {
            let dst_ev = (!self.dlg.motion_track_target_is_track)
                .then_some(self.dlg.motion_track_target_event.unwrap_or(src_id));
            let dst_tr = self
                .dlg
                .motion_track_target_is_track
                .then_some(self.dlg.motion_track_target_track)
                .flatten();
            let track_res = if self.dlg.motion_track_planar_4pt {
                self.session.track_event_planar_4pt(
                    &self.media,
                    src_id,
                    dst_ev,
                    dst_tr,
                    self.dlg.motion_track_quad,
                    self.dlg.motion_track_perspective_pin,
                    self.dlg.motion_track_invert,
                    self.dlg.motion_track_step,
                )
            } else {
                self.session.track_event_motion(
                    &self.media,
                    src_id,
                    dst_ev,
                    dst_tr,
                    self.dlg.motion_track_invert,
                    self.dlg.motion_track_step,
                )
            };
            match track_res {
                Ok(_) => {
                    self.sync_after_session();
                    self.dlg.motion_track_src = None;
                }
                Err(e) => self.set_status(format!("Rastreamento de movimento: {e}")),
            }
        }
        if !open || close {
            self.dlg.motion_track_src = None;
        }
    }

    fn burn_disc_window(&mut self, ctx: &egui::Context) {
        if !self.dlg.burn_disc_open {
            return;
        }
        use neoveg_engine::disc::{author_disc, DiscAuthorOptions, DiscFormat, TvStandard};
        let lang = self.lang();
        if self.dlg.burn_disc_volume.is_empty() {
            self.dlg.burn_disc_volume = "NEOVEG_DISC".into();
        }
        let cd_tracks = self
            .project
            .markers
            .iter()
            .filter(|m| m.kind == MarkerKind::CdTrack)
            .count()
            .max(1);
        let chapters = self
            .project
            .markers
            .iter()
            .filter(|m| m.kind == MarkerKind::Standard)
            .count()
            .max(1);
        let mut open = true;
        let mut run_author = false;
        let mut close = false;
        crate::dialog_window::DialogWindow::new(tr(lang, "Gravar disco (CD de áudio / DVD / VCD)"))
            .id(egui::Id::new("burn_disc_win"))
            .open(&mut open)
            .resizable(false)
            .default_width(430.0)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.screen_rect().center())
            .show(ctx, |ui| {
                ui.label(tr(
                    lang,
                    "Prepara estrutura de autoração, folha .cue/capítulos e imagem ISO 9660 pronta para gravação.",
                ));
                ui.separator();
                egui::Grid::new("burn_disc_grid")
                    .num_columns(2)
                    .spacing([8.0, 6.0])
                    .show(ui, |ui| {
                        ui.label(tr(lang, "Formato do disco"));
                        egui::ComboBox::from_id_salt("burn_disc_fmt")
                            .width(260.0)
                            .selected_text(self.dlg.burn_disc_format.name_in(lang))
                            .show_ui(ui, |ui| {
                                for fmt in DiscFormat::ALL {
                                    ui.selectable_value(
                                        &mut self.dlg.burn_disc_format,
                                        fmt,
                                        fmt.name_in(lang),
                                    );
                                }
                            });
                        ui.end_row();

                        if self.dlg.burn_disc_format != DiscFormat::AudioCd {
                            ui.label(tr(lang, "Padrão de vídeo"));
                            egui::ComboBox::from_id_salt("burn_disc_tv")
                                .width(180.0)
                                .selected_text(self.dlg.burn_disc_tv.label())
                                .show_ui(ui, |ui| {
                                    for std in TvStandard::ALL {
                                        ui.selectable_value(
                                            &mut self.dlg.burn_disc_tv,
                                            std,
                                            std.label(),
                                        );
                                    }
                                });
                            ui.end_row();
                        }

                        ui.label(tr(lang, "Rótulo do volume"));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.dlg.burn_disc_volume)
                                .desired_width(220.0),
                        );
                        ui.end_row();

                        ui.label(tr(lang, "Pasta de saída"));
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.dlg.burn_disc_dir)
                                    .desired_width(210.0),
                            );
                            if ui.small_button(tr(lang, "Procurar...")).clicked() {
                                if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                    self.dlg.burn_disc_dir = dir.to_string_lossy().to_string();
                                }
                            }
                        });
                        ui.end_row();
                    });

                ui.add_space(4.0);
                ui.checkbox(
                    &mut self.dlg.burn_disc_write_iso,
                    tr(lang, "Gerar imagem ISO 9660 (.iso)"),
                );
                let summary = if self.dlg.burn_disc_format == DiscFormat::AudioCd {
                    format!("{}: {cd_tracks}", tr(lang, "Faixas de CD detectadas"))
                } else {
                    format!("{}: {chapters}", tr(lang, "Capítulos detectados"))
                };
                ui.label(egui::RichText::new(summary).small().color(self.theme.text_muted));
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button(tr(lang, "Gerar pacote / ISO do disco")).clicked() {
                        run_author = true;
                    }
                    if ui.button(tr(lang, "Fechar")).clicked() {
                        close = true;
                    }
                });
            });

        if run_author {
            let opts = DiscAuthorOptions {
                format: self.dlg.burn_disc_format,
                tv_standard: self.dlg.burn_disc_tv,
                volume_id: self.dlg.burn_disc_volume.clone(),
                output_dir: PathBuf::from(self.dlg.burn_disc_dir.trim()),
                write_iso: self.dlg.burn_disc_write_iso,
            };
            match author_disc(&self.project, &self.media, &opts) {
                Ok(rep) => {
                    let msg = if let Some(iso) = rep.iso_path {
                        format!("Disco gerado ({} bytes): {}", rep.iso_bytes, iso.display())
                    } else {
                        format!("Pacote de disco gerado em {}", rep.output_dir.display())
                    };
                    self.set_status(msg);
                    self.dlg.burn_disc_open = false;
                }
                Err(e) => self.set_status(format!("Gravar disco: {e}")),
            }
        }
        if !open || close {
            self.dlg.burn_disc_open = false;
        }
    }

    // -----------------------------------------------------------------

    fn project_props_window(&mut self, ctx: &egui::Context) {
        if !self.dlg.project_props {
            return;
        }
        let lang = self.lang();
        let mut open = true;
        let mut changed = false;
        let mut tab = self.dlg.project_props_tab.min(4);
        let mut time_format = self.opts.time_format;
        let bus_count = self.project.audio_buses.len();
        crate::dialog_window::DialogWindow::new(tr(lang, "Propriedades do projeto"))
            .id(egui::Id::new("project_props_win"))
            .open(&mut open)
            .resizable(true)
            .default_width(540.0)
            .min_width(480.0)
            .show(ctx, |ui| {
                // abas na ordem do VEGAS Pro: Vídeo, Áudio, Régua, Resumo, CD de áudio
                ui.horizontal(|ui| {
                    for (i, name) in ["Vídeo", "Áudio", "Régua", "Resumo", "CD de áudio"]
                        .into_iter()
                        .enumerate()
                    {
                        ui.selectable_value(&mut tab, i as u8, tr(lang, name));
                    }
                });
                ui.separator();
                let s = &mut self.project.settings;
                match tab {
                    0 => changed |= project_video_tab(ui, lang, s),
                    1 => {
                        egui::Grid::new("pp_audio").num_columns(2).show(ui, |ui| {
                            ui.label(tr(lang, "Taxa de amostragem (áudio)"));
                            egui::ComboBox::from_id_salt("sr")
                                .selected_text(format!("{} Hz", s.sample_rate))
                                .show_ui(ui, |ui| {
                                    for r in [44100, 48000, 88200, 96000] {
                                        changed |= ui
                                            .selectable_value(
                                                &mut s.sample_rate,
                                                r,
                                                format!("{r} Hz"),
                                            )
                                            .changed();
                                    }
                                });
                            ui.end_row();
                            ui.label(tr(lang, "Profundidade de bits"));
                            egui::ComboBox::from_id_salt("pp_bits")
                                .selected_text(format!("{}", s.audio_bit_depth))
                                .show_ui(ui, |ui| {
                                    for b in [16u16, 24, 32] {
                                        changed |= ui
                                            .selectable_value(
                                                &mut s.audio_bit_depth,
                                                b,
                                                format!("{b}"),
                                            )
                                            .changed();
                                    }
                                });
                            ui.end_row();
                            ui.label(tr(lang, "Modo do Master (áudio)"));
                            egui::ComboBox::from_id_salt("master_layout")
                                .selected_text(s.channel_layout.name_in(lang))
                                .show_ui(ui, |ui| {
                                    for l in crate::model::ChannelLayout::ALL {
                                        changed |= ui
                                            .selectable_value(
                                                &mut s.channel_layout,
                                                l,
                                                l.name_in(lang),
                                            )
                                            .changed();
                                    }
                                });
                            ui.end_row();
                            ui.label(tr(lang, "Modo de panorâmica (Pan)"));
                            egui::ComboBox::from_id_salt("pp_pan_mode")
                                .selected_text(s.pan_mode.name_in(lang))
                                .show_ui(ui, |ui| {
                                    for pm in AudioPanMode::ALL {
                                        changed |= ui
                                            .selectable_value(&mut s.pan_mode, pm, pm.name_in(lang))
                                            .changed();
                                    }
                                });
                            ui.end_row();
                            ui.label(tr(lang, "Qualidade da reamostragem e do esticamento"));
                            egui::ComboBox::from_id_salt("pp_resample")
                                .selected_text(s.resample_quality.name_in(lang))
                                .show_ui(ui, |ui| {
                                    for q in RenderQuality::ALL {
                                        changed |= ui
                                            .selectable_value(
                                                &mut s.resample_quality,
                                                q,
                                                q.name_in(lang),
                                            )
                                            .changed();
                                    }
                                });
                            ui.end_row();
                            ui.label(tr(lang, "Barramentos de áudio"));
                            ui.label(format!("{bus_count}"));
                            ui.end_row();
                        });
                    }
                    2 => {
                        egui::Grid::new("pp_ruler").num_columns(2).show(ui, |ui| {
                            ui.label(tr(lang, "Formato de tempo da régua"));
                            egui::ComboBox::from_id_salt("pp_time_fmt")
                                .selected_text(time_format.name_in(lang))
                                .show_ui(ui, |ui| {
                                    for f in TimeFormat::ALL {
                                        ui.selectable_value(&mut time_format, f, f.name_in(lang));
                                    }
                                });
                            ui.end_row();
                            ui.label(tr(lang, "Tempo musical (BPM)"));
                            changed |= ui
                                .add(
                                    egui::DragValue::new(&mut s.bpm)
                                        .range(20.0..=300.0)
                                        .speed(0.5)
                                        .suffix(" BPM"),
                                )
                                .changed();
                            ui.end_row();
                            ui.label(tr(lang, "Batidas por compasso"));
                            changed |= ui
                                .add(egui::DragValue::new(&mut s.beats_per_measure).range(1..=32))
                                .changed();
                            ui.end_row();
                            ui.label(tr(lang, "Figura da batida"));
                            egui::ComboBox::from_id_salt("pp_beat_note")
                                .selected_text(format!("1/{}", s.beat_note))
                                .show_ui(ui, |ui| {
                                    for n in [2u32, 4, 8, 16] {
                                        changed |= ui
                                            .selectable_value(&mut s.beat_note, n, format!("1/{n}"))
                                            .changed();
                                    }
                                });
                            ui.end_row();
                        });
                    }
                    3 => {
                        let sm = &mut s.summary;
                        egui::Grid::new("pp_summary").num_columns(2).show(ui, |ui| {
                            for (label, field) in [
                                ("Título", &mut sm.title),
                                ("Artista", &mut sm.artist),
                                ("Engenheiro", &mut sm.engineer),
                                ("Direitos autorais", &mut sm.copyright),
                            ] {
                                ui.label(tr(lang, label));
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(field)
                                            .char_limit(SUMMARY_FIELD_MAX)
                                            .desired_width(280.0),
                                    )
                                    .changed();
                                ui.end_row();
                            }
                            ui.label(tr(lang, "Comentários"));
                            changed |= ui
                                .add(
                                    egui::TextEdit::multiline(&mut sm.comments)
                                        .char_limit(SUMMARY_FIELD_MAX)
                                        .desired_rows(4)
                                        .desired_width(280.0),
                                )
                                .changed();
                            ui.end_row();
                        });
                    }
                    _ => {
                        let cd = &mut s.audio_cd;
                        egui::Grid::new("pp_cd").num_columns(2).show(ui, |ui| {
                            ui.label(tr(lang, "Código UPC/EAN do disco"));
                            let r = ui.add(
                                egui::TextEdit::singleline(&mut cd.upc)
                                    .char_limit(13)
                                    .desired_width(160.0),
                            );
                            if r.changed() {
                                cd.upc.retain(|c| c.is_ascii_digit());
                                changed = true;
                            }
                            ui.end_row();
                            ui.label(tr(lang, "Primeira faixa"));
                            changed |= ui
                                .add(egui::DragValue::new(&mut cd.first_track).range(1..=99))
                                .changed();
                            ui.end_row();
                        });
                        ui.label(
                            egui::RichText::new(tr(
                                lang,
                                "O código e a numeração vão para a folha .cue exportada.",
                            ))
                            .small()
                            .weak(),
                        );
                    }
                }
            });
        self.dlg.project_props_tab = tab;
        if time_format != self.opts.time_format {
            self.opts.time_format = time_format;
        }
        if changed {
            self.session.project.settings.manually_configured = true;
            self.dialog_change();
        }
        self.dlg.project_props = open;
    }

    fn event_props_window(&mut self, ctx: &egui::Context) {
        let Some(id) = self.dlg.event_props else {
            return;
        };
        let Some((ti, _)) = self.project.find_event(id) else {
            self.dlg.event_props = None;
            return;
        };
        let is_video = self.project.tracks[ti].kind == TrackKind::Video;
        let fps = self.project.settings.fps;
        let sr = self.project.settings.sample_rate;
        let fd = self.project.settings.frame_dur();
        let tf = self
            .project
            .settings
            .effective_time_format(self.opts.time_format);
        let lang = self.lang();
        let mut open = true;
        let mut changed = false;
        let (media_info, sync_master_name, has_sync_followers) = {
            let Some(e) = self.project.event(id) else {
                return;
            };
            let info = self
                .project
                .media(e.media_id)
                .map(|m| format!("{}  —  {}", m.name, m.info))
                .unwrap_or_default();
            let master_name = e.sync_link_master.and_then(|mid| {
                self.project
                    .event(mid)
                    .map(|me| format!("{} ({})", me.name, self.fmt_time(me.start)))
            });
            let followers = self.session.has_sync_followers(id);
            (info, master_name, followers)
        };
        let mut unlink_sync = false;
        let mut select_sync = false;
        let mut open_tc = false;
        let mut open_pc = false;
        let mut open_fx = false;
        crate::dialog_window::DialogWindow::new(tr(lang, "Propriedades do evento"))
            .id(egui::Id::new("event_props_win"))
            .open(&mut open)
            .default_width(460.0)
            .min_width(400.0)
            .show(ctx, |ui| {
                ui.add(egui::Label::new(egui::RichText::new(media_info).small()).wrap());
                ui.separator();
                let Some(e) = self.project.event_mut(id) else {
                    return;
                };
                egui::Grid::new(("ep", id)).num_columns(2).show(ui, |ui| {
                    ui.label(tr(lang, "Nome"));
                    changed |= ui.text_edit_singleline(&mut e.name).changed();
                    ui.end_row();
                    ui.label(tr(lang, "Início"));
                    changed |= time_field(ui, &mut e.start, fps, sr, tf, ("ep_start", id));
                    ui.end_row();
                    ui.label(tr(lang, "Duração"));
                    let mut len = e.length;
                    if time_field(ui, &mut len, fps, sr, tf, ("ep_len", id)) {
                        e.length = len.max(fd);
                        e.fade_in.len = e.fade_in.len.min(e.length);
                        e.fade_out.len = e.fade_out.len.min(e.length - e.fade_in.len);
                        changed = true;
                    }
                    ui.end_row();
                    ui.label(tr(lang, "Deslocamento na mídia"));
                    changed |= time_field(ui, &mut e.offset, fps, sr, tf, ("ep_off", id));
                    ui.end_row();
                    ui.label(tr(lang, "Velocidade"));
                    let mut pct = e.rate.percent_f64();
                    if ui
                        .add(
                            egui::DragValue::new(&mut pct)
                                .speed(1.0)
                                .range(0.0..=1000.0)
                                .suffix(" %"),
                        )
                        .changed()
                    {
                        if let Some(r) = Rate::from_f64(pct / 100.0) {
                            e.rate = r;
                            changed = true;
                        }
                    }
                    ui.end_row();
                    if is_video {
                        ui.label(tr(lang, "Opacidade"));
                        let mut pct = (e.opacity * 100.0).clamp(0.0, 100.0);
                        if ui
                            .add(
                                egui::Slider::new(&mut pct, 0.0..=100.0)
                                    .suffix(" %")
                                    .fixed_decimals(0),
                            )
                            .changed()
                        {
                            e.opacity = (pct / 100.0).clamp(0.0, 1.0);
                            changed = true;
                        }
                        ui.end_row();
                    }
                    if !is_video {
                        ui.label(tr(lang, "Ganho"));
                        changed |= ui
                            .add(egui::Slider::new(&mut e.gain_db, -40.0..=20.0).suffix(" dB"))
                            .changed();
                        ui.end_row();
                        ui.label("Tom (Pitch Shift)");
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                changed |= ui
                                    .add(
                                        egui::Slider::new(&mut e.pitch_semitones, -24.0..=24.0)
                                            .step_by(0.1)
                                            .suffix(" st"),
                                    )
                                    .changed();
                                if e.pitch_semitones.abs() > 1e-4
                                    && ui.small_button("0 st").clicked()
                                {
                                    e.pitch_semitones = 0.0;
                                    changed = true;
                                }
                            });
                            changed |= ui
                                .checkbox(&mut e.lock_pitch_to_stretch, "Preservar tom ao esticar")
                                .changed();
                        });
                        ui.end_row();
                    }
                    ui.label(tr(lang, "Fade de entrada"));
                    ui.horizontal(|ui| {
                        let mut fi = e.fade_in.len;
                        if time_field(ui, &mut fi, fps, sr, tf, ("ep_fi", id)) {
                            e.fade_in.len = fi.clamp_safe(Ticks::ZERO, e.length - e.fade_out.len);
                            changed = true;
                        }
                        if curve_combo(ui, &mut e.fade_in.curve, ("fic", id), lang) {
                            e.crossfade_in_curve = Some(e.fade_in.curve);
                            changed = true;
                        }
                    });
                    ui.end_row();
                    ui.label(tr(lang, "Fade de saída"));
                    ui.horizontal(|ui| {
                        let mut fo = e.fade_out.len;
                        if time_field(ui, &mut fo, fps, sr, tf, ("ep_fo", id)) {
                            e.fade_out.len = fo.clamp_safe(Ticks::ZERO, e.length - e.fade_in.len);
                            changed = true;
                        }
                        if curve_combo(ui, &mut e.fade_out.curve, ("foc", id), lang) {
                            e.crossfade_out_curve = Some(e.fade_out.curve);
                            changed = true;
                        }
                    });
                    ui.end_row();
                    ui.label(tr(lang, "Opções"));
                    // linhas fixas: `horizontal_wrapped` dentro da Grid quebra
                    // depois de a altura da linha ser medida e invade a linha
                    // de baixo (Transição de entrada)
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            changed |= ui.checkbox(&mut e.mute, tr(lang, "Mudo")).changed();
                            changed |= ui.checkbox(&mut e.locked, tr(lang, "Travado")).changed();
                            changed |= ui.checkbox(&mut e.looped, tr(lang, "Loop")).changed();
                            changed |= ui.checkbox(&mut e.reverse, tr(lang, "Reverso")).changed();
                        });
                        if is_video {
                            changed |= ui
                                .checkbox(&mut e.maintain_aspect, tr(lang, "Manter proporção"))
                                .changed();
                            ui.horizontal(|ui| {
                                ui.label(tr(lang, "Modo de reamostragem"));
                                let before_rs = e.resample_mode;
                                egui::ComboBox::from_id_salt(("ev_resample", id))
                                    .selected_text(e.resample_mode.name_in(lang))
                                    .show_ui(ui, |ui| {
                                        for mode in VideoResampleMode::ALL {
                                            ui.selectable_value(
                                                &mut e.resample_mode,
                                                mode,
                                                mode.name_in(lang),
                                            );
                                        }
                                    });
                                if e.resample_mode != before_rs {
                                    changed = true;
                                }
                            });
                            if !e.planar_pin.is_empty()
                                && ui
                                    .small_button(tr(lang, "Limpar fixação planar (Corner Pin)"))
                                    .clicked()
                            {
                                e.planar_pin.clear();
                                changed = true;
                            }
                        }
                    });
                    ui.end_row();
                    if is_video {
                        ui.label(tr(lang, "Transição de entrada"));
                        ui.vertical(|ui| {
                            let mut kind = e.transition.as_ref().map(|t| t.kind);
                            let before = kind;
                            egui::ComboBox::from_id_salt(("trk", id))
                                .selected_text(
                                    kind.map(|k| k.name_in(lang))
                                        .unwrap_or_else(|| tr(lang, "Nenhuma (crossfade)")),
                                )
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut kind,
                                        None,
                                        tr(lang, "Nenhuma (crossfade)"),
                                    );
                                    for k in TransitionKind::ALL {
                                        ui.selectable_value(&mut kind, Some(k), k.name_in(lang));
                                    }
                                });
                            if kind != before {
                                e.transition = kind.map(|k| TransitionSpec {
                                    kind: k,
                                    softness: 0.05,
                                });
                                changed = true;
                            }
                            if let Some(tr_spec) = &mut e.transition {
                                changed |= ui
                                    .add(
                                        egui::Slider::new(&mut tr_spec.softness, 0.0..=0.5)
                                            .text(tr(lang, "Suavidade da borda")),
                                    )
                                    .changed();
                            }
                        });
                        ui.end_row();
                        ui.label("3D Estereoscópico");
                        ui.vertical(|ui| {
                            egui::ComboBox::from_id_salt(("ep_s3d", id))
                                .selected_text(e.stereo_3d.layout.label())
                                .show_ui(ui, |ui| {
                                    for l in Stereo3dSourceLayout::ALL {
                                        changed |= ui
                                            .selectable_value(&mut e.stereo_3d.layout, l, l.label())
                                            .changed();
                                    }
                                });
                            changed |= ui
                                .checkbox(
                                    &mut e.stereo_3d.swap_lr,
                                    "Inverter olho esquerdo/direito",
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut e.stereo_3d.horizontal_offset,
                                        -0.25..=0.25,
                                    )
                                    .step_by(0.002)
                                    .text("Convergência"),
                                )
                                .changed();
                        });
                        ui.end_row();
                    }
                    ui.label("Sync Link");
                    ui.horizontal(|ui| {
                        if let Some(mname) = &sync_master_name {
                            ui.label(format!("Segue: {mname}"));
                            if ui.small_button("Desvincular").clicked() {
                                unlink_sync = true;
                            }
                            if ui.small_button("Selecionar rede").clicked() {
                                select_sync = true;
                            }
                        } else if has_sync_followers {
                            ui.label("Evento mestre com seguidores");
                            if ui.small_button("Selecionar rede").clicked() {
                                select_sync = true;
                            }
                            if ui.small_button("Liberar seguidores").clicked() {
                                unlink_sync = true;
                            }
                        } else {
                            ui.label(egui::RichText::new("Sem vínculo de sincronização").weak());
                        }
                    });
                    ui.end_row();
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if is_video && ui.button(tr(lang, "Pan/Crop...")).clicked() {
                        open_pc = true;
                    }
                    if ui.button(tr(lang, "Efeitos do evento...")).clicked() {
                        open_fx = true;
                    }
                    if ui.button("Escolher take...").clicked() {
                        open_tc = true;
                    }
                });
            });
        if unlink_sync {
            if !self.sel_events.contains(&id) {
                self.sel_events.clear();
                self.sel_events.insert(id);
            }
            self.session.unlink_sync_links();
            self.sync_after_session();
        }
        if select_sync {
            if !self.sel_events.contains(&id) {
                self.sel_events.clear();
                self.sel_events.insert(id);
            }
            self.session.select_sync_linked();
            self.sync_after_session();
        }
        if open_tc {
            self.dlg.take_chooser = Some(id);
        }
        if open_pc {
            self.dlg.pan_crop = Some(id);
        }
        if open_fx {
            self.open_fx_target(FxTarget::Event(id));
        }
        if changed {
            self.dialog_change();
        }
        if !open {
            self.dlg.event_props = None;
        }
    }

    // -----------------------------------------------------------------
    // Cadeia de efeitos
    // -----------------------------------------------------------------

    pub(crate) fn fx_chain_mut(&mut self, target: FxTarget) -> Option<&mut Vec<FxInstance>> {
        match target {
            FxTarget::Event(id) => self.project.event_mut(id).map(|e| &mut e.fx),
            FxTarget::Track(id) => self
                .project
                .tracks
                .iter_mut()
                .find(|t| t.id == id)
                .map(|t| &mut t.fx),
            FxTarget::AudioBus(id) => self.project.audio_bus_mut(id).map(|b| &mut b.fx),
            FxTarget::InputBus(id) => self.project.input_bus_mut(id).map(|b| &mut b.fx),
            FxTarget::MasterAudio => Some(&mut self.project.master.fx),
            FxTarget::MasterVideo => Some(&mut self.project.master.video_fx),
        }
    }

    /// Abre a janela de efeitos para `target` seguindo o fluxo do VEGAS Pro
    /// (manual do VEGAS Pro 21, pp. 488–489): quando ainda não há nenhum plug-in
    /// na cadeia, abre automaticamente o *Plug-In Chooser* (Escolha de Plug-in);
    /// quando já há efeitos, abre direto na cadeia de parâmetros com acesso ao seletor.
    pub(crate) fn open_fx_target(&mut self, target: FxTarget) {
        let is_empty = self
            .fx_chain_mut(target)
            .map(|c| c.is_empty())
            .unwrap_or(true);
        self.dlg.fx_target = Some(target);
        if is_empty {
            self.dlg.fx_chooser_open = true;
            self.dlg.fx_chooser_snapshot = Some(Vec::new());
            self.dlg.fx_chooser_selected = None;
            self.dlg.fx_selected_slot = None;
        } else {
            self.dlg.fx_chooser_open = false;
            self.dlg.fx_chooser_snapshot = None;
            self.dlg.fx_selected_slot = Some(0);
        }
    }

    fn fx_window(&mut self, ctx: &egui::Context) {
        let Some(target) = self.dlg.fx_target else {
            return;
        };
        let lang = self.lang();
        // `span`: duração do eixo de tempo dos gráficos de velocidade (o
        // evento inteiro; nos outros alvos, até depois do último quadro-chave)
        let (title, audio, local_t, span) = match target {
            FxTarget::Event(id) => {
                let Some((ti, _)) = self.project.find_event(id) else {
                    self.dlg.fx_target = None;
                    return;
                };
                let Some(e) = self.project.event(id) else {
                    return;
                };
                (
                    tr_args(lang, "Efeitos do evento — {name}", &[("name", &e.name)]),
                    self.project.tracks[ti].kind == TrackKind::Audio,
                    (self.cursor - e.start).clamp_safe(Ticks::ZERO, e.length),
                    Some(e.length),
                )
            }
            FxTarget::Track(id) => {
                let Some(t) = self.project.tracks.iter().find(|t| t.id == id) else {
                    self.dlg.fx_target = None;
                    return;
                };
                (
                    tr_args(lang, "Efeitos da trilha — {name}", &[("name", &t.name)]),
                    t.kind == TrackKind::Audio,
                    self.cursor,
                    None,
                )
            }
            FxTarget::AudioBus(id) => {
                let Some(b) = self.project.audio_bus(id) else {
                    self.dlg.fx_target = None;
                    return;
                };
                (
                    tr_args(lang, "Efeitos do barramento — {name}", &[("name", &b.name)]),
                    true,
                    self.cursor,
                    None,
                )
            }
            FxTarget::InputBus(id) => {
                let Some(b) = self.project.input_bus(id) else {
                    self.dlg.fx_target = None;
                    return;
                };
                (
                    tr_args(
                        lang,
                        "Efeitos do barramento de entrada — {name}",
                        &[("name", &b.name)],
                    ),
                    true,
                    self.cursor,
                    None,
                )
            }
            FxTarget::MasterAudio => (
                tr(lang, "Efeitos do master bus (áudio)").into(),
                true,
                self.cursor,
                None,
            ),
            FxTarget::MasterVideo => (
                tr(lang, "Efeitos de saída de vídeo").into(),
                false,
                self.cursor,
                None,
            ),
        };
        let tol = self.project.settings.frame_dur().div_i64(2);
        let fmt_local = self.fmt_time(local_t);
        let mut open = true;
        let mut changed = false;
        let mut add_item: Option<FxChooserItem> = None;
        let mut replace_item: Option<(usize, FxChooserItem)> = None;
        let mut op: Option<(usize, &str)> = None;
        let mut apply_saved_chain: Option<usize> = None;
        let mut delete_saved_chain: Option<usize> = None;
        let mut export_chain_file = false;
        let mut import_chain_file = false;
        let mut confirm_save_chain: Option<String> = None;
        let mut confirm_save_preset: Option<(FxInstance, String)> = None;
        let mut open_color_grading = false;
        let mut chooser_ok = false;
        let mut chooser_cancel = false;
        let saved_chains_snapshot = self.prefs.fx_chains.clone();
        let probed_ofx = if !audio {
            crate::plugin_manager::probed_ofx_plugins(ctx)
        } else {
            Vec::new()
        };
        let probed_vst3 = if audio {
            crate::plugin_manager::probed_vst3_plugins(ctx)
        } else {
            Vec::new()
        };
        let Some(chain) = self.fx_chain_mut(target) else {
            return;
        };
        let mut chain_copy = chain.clone();
        let mut chooser_open = self.dlg.fx_chooser_open;
        let mut chooser_cat = self.dlg.fx_chooser_cat;
        let mut chooser_filter = self.dlg.fx_chooser_filter.clone();
        let mut chooser_selected = self.dlg.fx_chooser_selected.clone();
        let mut sel_slot = self.dlg.fx_selected_slot;
        let mut fx_seek: Option<Ticks> = None;
        let win_title = if chooser_open {
            tr_args(lang, "Escolha de Plug-in — {title}", &[("title", &title)])
        } else {
            title
        };
        crate::dialog_window::DialogWindow::new(win_title)
            .id(egui::Id::new("fx_chain_win"))
            .open(&mut open)
            .default_size([740.0, 560.0])
            .min_size([560.0, 400.0])
            .resizable(true)
            .show(ctx, |ui| {
                // Faixa superior estilo VEGAS Pro: pílulas da cadeia + botão Cadeia de Plug-ins
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new("●").weak());
                    if chain_copy.is_empty() {
                        ui.label(
                            egui::RichText::new(tr(lang, "Nenhum plug-in na cadeia"))
                                .small()
                                .weak(),
                        );
                    } else {
                        for (i, fx) in chain_copy.iter_mut().enumerate() {
                            ui.label(egui::RichText::new("—").weak());
                            let is_sel = sel_slot == Some(i);
                            if ui.checkbox(&mut fx.enabled, "").changed() {
                                changed = true;
                            }
                            let pill_name = if matches!(fx.kind, FxKind::Ofx | FxKind::Vst3) {
                                fx.display_name()
                            } else {
                                fx.kind.name_in(lang).to_string()
                            };
                            if ui.selectable_label(is_sel, pill_name).clicked() {
                                sel_slot = Some(i);
                            }
                        }
                    }
                    ui.label(egui::RichText::new("—●").weak());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if icons::icon_button(
                            ui,
                            Icon::PluginPlug,
                            Some(tr(lang, "Cadeia de Plug-ins...")),
                            chooser_open,
                            true,
                            &self.theme,
                        )
                        .on_hover_text(tr(
                            lang,
                            "Abrir seletor de plug-ins (Escolha de Plug-in) para adicionar, substituir ou remover efeitos",
                        ))
                        .clicked()
                        {
                            if !chooser_open {
                                self.dlg.fx_chooser_snapshot = Some(chain_copy.clone());
                            }
                            chooser_open = !chooser_open;
                        }
                    });
                });
                ui.separator();

                if chooser_open {
                    // Seletor estilo VEGAS Pro Plug-In Chooser (manual pp. 488-489):
                    // pastas à esquerda, lista + prévia no centro, botões OK/Cancelar/Adicionar/Substituir/Remover à direita.
                    ui.horizontal(|ui| {
                        ui.strong(tr(lang, "Escolha de Plug-in"));
                        ui.add(
                            egui::TextEdit::singleline(&mut chooser_filter)
                                .desired_width((ui.available_width() - 120.0).clamp(160.0, 320.0))
                                .hint_text(tr(lang, "Filtrar plug-ins...")),
                        );
                        if !chooser_filter.is_empty() && ui.small_button("×").clicked() {
                            chooser_filter.clear();
                        }
                    });
                    ui.add_space(4.0);
                    let q = chooser_filter.trim().to_lowercase();
                    let native_list: &[FxKind] = if audio {
                        &FxKind::AUDIO
                    } else {
                        &FxKind::VIDEO
                    };
                    let mut folder_names: Vec<String> = vec![
                        tr(lang, "Todos").to_string(),
                        tr(lang, "Favoritos").to_string(),
                        tr(lang, "Cadeias salvas").to_string(),
                        if audio {
                            tr(lang, "Terceiros (VST3)").to_string()
                        } else {
                            tr(lang, "Terceiros (OFX)").to_string()
                        },
                    ];
                    if !audio {
                        for cat in FxCategory::ALL {
                            folder_names.push(cat.name_in(lang).to_string());
                        }
                    }
                    if chooser_cat >= folder_names.len() {
                        chooser_cat = 0;
                    }
                    let favs = self.prefs.fx_favorites.clone();

                    // Constrói os itens visíveis na pasta selecionada
                    let mut visible_items: Vec<(String, FxChooserItem)> = Vec::new();
                    match chooser_cat {
                        0 => {
                            // Todos: nativos + cadeias salvas + terceiros consultados
                            for &k in native_list {
                                let nm = k.name_in(lang).to_string();
                                if q.is_empty()
                                    || nm.to_lowercase().contains(&q)
                                    || k.name().to_lowercase().contains(&q)
                                {
                                    visible_items.push((nm, FxChooserItem::Native(k)));
                                }
                            }
                            if !audio {
                                for (bin, info) in &probed_ofx {
                                    if q.is_empty() || info.identifier.to_lowercase().contains(&q) {
                                        let label = info
                                            .identifier
                                            .rsplit('.')
                                            .next()
                                            .filter(|s| !s.is_empty())
                                            .unwrap_or(&info.identifier)
                                            .to_string();
                                        visible_items.push((
                                            format!("{label} [OFX]"),
                                            FxChooserItem::Ofx {
                                                binary: bin.to_string_lossy().to_string(),
                                                identifier: info.identifier.clone(),
                                                label,
                                            },
                                        ));
                                    }
                                }
                            } else {
                                for (bin, info) in &probed_vst3 {
                                    if q.is_empty() || info.name.to_lowercase().contains(&q) {
                                        visible_items.push((
                                            format!("{} [VST3]", info.name),
                                            FxChooserItem::Vst3 {
                                                binary: bin.to_string_lossy().to_string(),
                                                class_id: info.class_id.clone(),
                                                name: info.name.clone(),
                                                is_instrument: info.is_instrument(),
                                            },
                                        ));
                                    }
                                }
                            }
                        }
                        1 => {
                            // Favoritos
                            for &k in native_list {
                                if !favs.iter().any(|f| f == &format!("{k:?}")) {
                                    continue;
                                }
                                let nm = k.name_in(lang).to_string();
                                if q.is_empty()
                                    || nm.to_lowercase().contains(&q)
                                    || k.name().to_lowercase().contains(&q)
                                {
                                    visible_items.push((nm, FxChooserItem::Native(k)));
                                }
                            }
                        }
                        2 => {
                            // Cadeias salvas (Filter Packages)
                            for (ci, c) in saved_chains_snapshot.iter().enumerate() {
                                if c.audio != audio {
                                    continue;
                                }
                                if q.is_empty() || c.name.to_lowercase().contains(&q) {
                                    visible_items.push((
                                        format!("{} ({})", c.name, c.items.len()),
                                        FxChooserItem::SavedChain(ci),
                                    ));
                                }
                            }
                        }
                        3 => {
                            // Terceiros (OFX / VST3)
                            if !audio {
                                for (bin, info) in &probed_ofx {
                                    if q.is_empty() || info.identifier.to_lowercase().contains(&q) {
                                        let label = info
                                            .identifier
                                            .rsplit('.')
                                            .next()
                                            .filter(|s| !s.is_empty())
                                            .unwrap_or(&info.identifier)
                                            .to_string();
                                        visible_items.push((
                                            info.identifier.clone(),
                                            FxChooserItem::Ofx {
                                                binary: bin.to_string_lossy().to_string(),
                                                identifier: info.identifier.clone(),
                                                label,
                                            },
                                        ));
                                    }
                                }
                            } else {
                                for (bin, info) in &probed_vst3 {
                                    if q.is_empty() || info.name.to_lowercase().contains(&q) {
                                        visible_items.push((
                                            info.name.clone(),
                                            FxChooserItem::Vst3 {
                                                binary: bin.to_string_lossy().to_string(),
                                                class_id: info.class_id.clone(),
                                                name: info.name.clone(),
                                                is_instrument: info.is_instrument(),
                                            },
                                        ));
                                    }
                                }
                            }
                        }
                        cat_idx => {
                            let video_cat = FxCategory::ALL.get(cat_idx.saturating_sub(4)).copied();
                            for &k in native_list {
                                if k.category() != video_cat {
                                    continue;
                                }
                                let nm = k.name_in(lang).to_string();
                                if q.is_empty()
                                    || nm.to_lowercase().contains(&q)
                                    || k.name().to_lowercase().contains(&q)
                                {
                                    visible_items.push((nm, FxChooserItem::Native(k)));
                                }
                            }
                        }
                    }

                    let avail_w = ui.available_width().max(480.0);
                    let left_w = 155.0_f32;
                    let right_w = 104.0_f32;
                    let mid_w = (avail_w - left_w - right_w - 28.0).max(200.0);
                    let chooser_h = (ui.available_height() - 16.0).clamp(240.0, 420.0);

                    ui.horizontal_top(|ui| {
                        // Coluna 1: Pastas de plug-ins
                        ui.vertical(|ui| {
                            ui.set_width(left_w);
                            ui.strong(tr(lang, "Pastas"));
                            egui::Frame::NONE
                                .fill(self.theme.extreme_bg)
                                .stroke(Stroke::new(1.0_f32, self.theme.border))
                                .inner_margin(4.0)
                                .show(ui, |ui| {
                                    ui.set_width(left_w - 8.0);
                                    egui::ScrollArea::vertical()
                                        .id_salt("fx_chooser_folders")
                                        .max_height(chooser_h - 24.0)
                                        .auto_shrink([false, false])
                                        .show(ui, |ui| {
                                            for (ci, cname) in folder_names.iter().enumerate() {
                                                ui.horizontal(|ui| {
                                                    icons::paint_inline(
                                                        ui,
                                                        Icon::FolderItem,
                                                        13.0,
                                                        &self.theme,
                                                    );
                                                    if ui
                                                        .selectable_label(chooser_cat == ci, cname)
                                                        .clicked()
                                                    {
                                                        chooser_cat = ci;
                                                    }
                                                });
                                            }
                                        });
                                });
                        });

                        // Coluna 2: Lista de plug-ins + prévia do efeito selecionado
                        ui.vertical(|ui| {
                            ui.set_width(mid_w);
                            ui.strong(tr(lang, "Plug-ins disponíveis"));
                            let preview_h = if !audio { 104.0 } else { 0.0 };
                            let list_h = (chooser_h - preview_h - 28.0).max(120.0);
                            egui::Frame::NONE
                                .fill(self.theme.extreme_bg)
                                .stroke(Stroke::new(1.0_f32, self.theme.border))
                                .inner_margin(4.0)
                                .show(ui, |ui| {
                                    ui.set_width(mid_w - 8.0);
                                    egui::ScrollArea::vertical()
                                        .id_salt("fx_chooser_list")
                                        .max_height(list_h)
                                        .auto_shrink([false, false])
                                        .show(ui, |ui| {
                                            if visible_items.is_empty() {
                                                ui.label(
                                                    egui::RichText::new(tr(
                                                        lang,
                                                        "Nenhum plug-in disponível nesta pasta.",
                                                    ))
                                                    .small()
                                                    .weak(),
                                                );
                                            }
                                            for (label, item) in &visible_items {
                                                let is_sel =
                                                    chooser_selected.as_ref() == Some(item);
                                                let resp = ui.selectable_label(is_sel, label);
                                                if resp.clicked() {
                                                    chooser_selected = Some(item.clone());
                                                }
                                                if resp.double_clicked() {
                                                    chooser_selected = Some(item.clone());
                                                    add_item = Some(item.clone());
                                                }
                                            }
                                        });
                                });
                            if !audio {
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    let thumb_sz = vec2(148.0, 84.0);
                                    let (rect, _) =
                                        ui.allocate_exact_size(thumb_sz, Sense::hover());
                                    let hovered = ui.rect_contains_pointer(rect);
                                    let painted = match chooser_selected.as_ref() {
                                        Some(FxChooserItem::Native(k)) => {
                                            let ctx2 = ui.ctx().clone();
                                            self.fx_browser
                                                .preview_texture(&ctx2, *k, hovered)
                                                .map(|tex| {
                                                    egui::Image::new((tex.id(), thumb_sz))
                                                        .paint_at(ui, rect);
                                                })
                                                .is_some()
                                        }
                                        Some(FxChooserItem::Ofx {
                                            binary, identifier, ..
                                        }) => {
                                            let ctx2 = ui.ctx().clone();
                                            match self.fx_browser.ofx.get(&ctx2, binary, identifier)
                                            {
                                                crate::fx_browser::OfxThumb::Ready(tex) => {
                                                    egui::Image::new((tex.id(), thumb_sz))
                                                        .paint_at(ui, rect);
                                                    true
                                                }
                                                _ => false,
                                            }
                                        }
                                        _ => false,
                                    };
                                    if !painted {
                                        ui.painter().rect_filled(rect, 2.0, self.theme.widget_bg);
                                    }
                                    ui.painter().rect_stroke(
                                        rect,
                                        2.0,
                                        Stroke::new(1.0_f32, self.theme.border),
                                        StrokeKind::Inside,
                                    );
                                    ui.vertical(|ui| {
                                        let hint = match chooser_selected.as_ref() {
                                            Some(FxChooserItem::Native(k)) => {
                                                k.name_in(lang).to_string()
                                            }
                                            Some(FxChooserItem::Ofx { label, .. }) => label.clone(),
                                            Some(FxChooserItem::SavedChain(ci)) => saved_chains_snapshot
                                                .get(*ci)
                                                .map(|c| c.name.clone())
                                                .unwrap_or_default(),
                                            _ => tr(
                                                lang,
                                                "Clique em um efeito para ver a prévia; duplo clique adiciona à cadeia.",
                                            )
                                            .to_string(),
                                        };
                                        ui.add(egui::Label::new(egui::RichText::new(hint).small()).wrap());
                                    });
                                });
                            }
                        });

                        // Coluna 3: Botões de ação verticais no estilo do VEGAS Pro
                        ui.vertical(|ui| {
                            ui.set_width(right_w);
                            ui.add_space(18.0);
                            let bw = right_w - 4.0;
                            if ui
                                .add_sized([bw, 24.0], egui::Button::new(tr(lang, "OK")))
                                .clicked()
                            {
                                chooser_ok = true;
                            }
                            if ui
                                .add_sized([bw, 24.0], egui::Button::new(tr(lang, "Cancelar")))
                                .clicked()
                            {
                                chooser_cancel = true;
                            }
                            ui.add_space(10.0);
                            let has_pick = chooser_selected.is_some();
                            if ui
                                .add_enabled_ui(has_pick, |ui| {
                                    ui.add_sized(
                                        [bw, 24.0],
                                        egui::Button::new(tr(lang, "Adicionar")),
                                    )
                                })
                                .inner
                                .clicked()
                            {
                                add_item = chooser_selected.clone();
                            }
                            let valid_slot = sel_slot.filter(|&s| s < chain_copy.len());
                            if ui
                                .add_enabled_ui(has_pick && valid_slot.is_some(), |ui| {
                                    ui.add_sized(
                                        [bw, 24.0],
                                        egui::Button::new(tr(lang, "Substituir")),
                                    )
                                })
                                .inner
                                .clicked()
                            {
                                if let (Some(slot), Some(item)) =
                                    (valid_slot, chooser_selected.clone())
                                {
                                    replace_item = Some((slot, item));
                                }
                            }
                            if ui
                                .add_enabled_ui(valid_slot.is_some(), |ui| {
                                    ui.add_sized(
                                        [bw, 24.0],
                                        egui::Button::new(tr(lang, "Remover")),
                                    )
                                })
                                .inner
                                .clicked()
                            {
                                if let Some(slot) = valid_slot {
                                    op = Some((slot, "del"));
                                }
                            }
                            ui.add_space(10.0);
                            let has_saveable = chain_copy
                                .iter()
                                .any(|fx| !matches!(fx.kind, FxKind::Ofx | FxKind::Vst3));
                            if ui
                                .add_enabled_ui(has_saveable, |ui| {
                                    ui.add_sized(
                                        [bw, 24.0],
                                        egui::Button::new(tr(lang, "Salvar cadeia...")),
                                    )
                                })
                                .inner
                                .on_hover_text(tr(
                                    lang,
                                    "Salvar esta sequência de efeitos como pacote reutilizável (Filter Package)",
                                ))
                                .clicked()
                            {
                                self.dlg.save_chain_target = Some(target);
                                if self.dlg.save_chain_name.trim().is_empty() {
                                    self.dlg.save_chain_name = if audio {
                                        tr(lang, "Cadeia de áudio").into()
                                    } else {
                                        tr(lang, "Cadeia de vídeo").into()
                                    };
                                }
                            }
                        });
                    });
                    if self.dlg.save_chain_target == Some(target) {
                        ui.separator();
                        ui.horizontal(|ui| {
                            ui.label(tr(lang, "Nome da cadeia:"));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.dlg.save_chain_name)
                                    .desired_width(180.0),
                            );
                            let valid = !self.dlg.save_chain_name.trim().is_empty();
                            if ui
                                .add_enabled(valid, egui::Button::new(tr(lang, "Salvar")))
                                .clicked()
                            {
                                confirm_save_chain =
                                    Some(self.dlg.save_chain_name.trim().to_string());
                            }
                            if ui.button(tr(lang, "Fechar")).clicked() {
                                self.dlg.save_chain_target = None;
                            }
                        });
                    }
                    return;
                }

                ui.horizontal_wrapped(|ui| {
                    egui::ComboBox::from_id_salt("fx_add")
                        .selected_text(tr(lang, "+ Adicionar efeito..."))
                        .show_ui(ui, |ui| {
                            let list: &[FxKind] = if audio {
                                &FxKind::AUDIO
                            } else {
                                &FxKind::VIDEO
                            };
                            for k in list {
                                if ui.selectable_label(false, k.name_in(lang)).clicked() {
                                    add_item = Some(FxChooserItem::Native(*k));
                                }
                            }
                        });
                    egui::ComboBox::from_id_salt("fx_saved_chains")
                        .selected_text(tr(lang, "Cadeias salvas..."))
                        .show_ui(ui, |ui| {
                            let mut any_match = false;
                            for (ci, c) in saved_chains_snapshot.iter().enumerate() {
                                if c.audio != audio {
                                    continue;
                                }
                                any_match = true;
                                ui.horizontal(|ui| {
                                    if ui
                                        .selectable_label(
                                            false,
                                            format!("{} ({})", c.name, c.items.len()),
                                        )
                                        .clicked()
                                    {
                                        apply_saved_chain = Some(ci);
                                    }
                                    if ui.small_button("×").on_hover_text(tr(lang, "Excluir cadeia")).clicked() {
                                        delete_saved_chain = Some(ci);
                                    }
                                });
                            }
                            if !any_match {
                                ui.label(egui::RichText::new(tr(lang, "Nenhuma cadeia salva ainda.")).small().weak());
                            }
                            ui.separator();
                            if ui.button(tr(lang, "Exportar cadeia (.neovegfxchain)...")).clicked() {
                                export_chain_file = true;
                            }
                            if ui.button(tr(lang, "Importar cadeia (.neovegfxchain)...")).clicked() {
                                import_chain_file = true;
                            }
                        });
                    let has_saveable = chain_copy
                        .iter()
                        .any(|fx| !matches!(fx.kind, FxKind::Ofx | FxKind::Vst3));
                    if ui
                        .add_enabled(has_saveable, egui::Button::new(tr(lang, "Salvar cadeia...")))
                        .on_hover_text(tr(lang, "Salvar esta sequência de efeitos como pacote reutilizável (Filter Package)"))
                        .clicked()
                    {
                        self.dlg.save_chain_target = Some(target);
                        if self.dlg.save_chain_name.trim().is_empty() {
                            self.dlg.save_chain_name = if audio {
                                tr(lang, "Cadeia de áudio").into()
                            } else {
                                tr(lang, "Cadeia de vídeo").into()
                            };
                        }
                    }
                    ui.label(
                        egui::RichText::new(tr_args(
                            lang,
                            "tempo local: {time}",
                            &[("time", &fmt_local)],
                        ))
                        .small(),
                    );
                });
                if self.dlg.save_chain_target == Some(target) {
                    ui.horizontal(|ui| {
                        ui.label(tr(lang, "Nome da cadeia:"));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.dlg.save_chain_name)
                                .desired_width(160.0),
                        );
                        let valid = !self.dlg.save_chain_name.trim().is_empty();
                        if ui.add_enabled(valid, egui::Button::new(tr(lang, "Salvar"))).clicked() {
                            confirm_save_chain = Some(self.dlg.save_chain_name.trim().to_string());
                        }
                        if ui.button(tr(lang, "Cancelar")).clicked() {
                            self.dlg.save_chain_target = None;
                        }
                    });
                }
                ui.separator();
                if chain_copy.is_empty() {
                    ui.label(tr(lang, "Nenhum efeito na cadeia."));
                }
                // a faixa de quadros-chave do efeito selecionado fica embaixo,
                // com a altura que ela precisa (gráfico incluído)
                let strip_slot = fx_strip_slot(sel_slot, chain_copy.len());
                let strip_h = strip_slot
                    .and_then(|s| chain_copy.get(s))
                    .map(|fx| {
                        let rows = fx_animated_params(fx).len() + fx_animated_ofx_params(fx).len();
                        if rows == 0 {
                            0.0
                        } else {
                            crate::kf_window::keyframe_strip_height(
                                ui.ctx(),
                                egui::Id::new(("fx_strip", fx.id)),
                                rows,
                                true,
                                120.0,
                            )
                        }
                    })
                    .unwrap_or(0.0);
                egui::ScrollArea::vertical()
                    .max_height((ui.available_height() - strip_h - 8.0).max(120.0))
                    .show(ui, |ui| {
                        let n = chain_copy.len();
                        for (i, fx) in chain_copy.iter_mut().enumerate() {
                            ui.push_id(fx.id, |ui| {
                                ui.horizontal(|ui| {
                                    changed |= ui
                                        .checkbox(&mut fx.enabled, "")
                                        .on_hover_text(tr(lang, "Ativar/ignorar (bypass)"))
                                        .changed();
                                    let fx_title = if matches!(fx.kind, FxKind::Ofx | FxKind::Vst3)
                                    {
                                        fx.display_name()
                                    } else {
                                        fx.kind.name_in(lang).to_string()
                                    };
                                    ui.label(egui::RichText::new(fx_title).strong());
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if icons::small_icon_button(
                                                ui,
                                                Icon::CloseX,
                                                None,
                                                false,
                                                &self.theme,
                                            )
                                            .on_hover_text(tr(lang, "Remover"))
                                            .clicked()
                                            {
                                                op = Some((i, "del"));
                                            }
                                            if i + 1 < n
                                                && icons::small_icon_button(
                                                    ui,
                                                    Icon::MoveDown,
                                                    None,
                                                    false,
                                                    &self.theme,
                                                )
                                                .on_hover_text(tr(lang, "Mover para baixo"))
                                                .clicked()
                                            {
                                                op = Some((i, "down"));
                                            }
                                            if i > 0
                                                && icons::small_icon_button(
                                                    ui,
                                                    Icon::MoveUp,
                                                    None,
                                                    false,
                                                    &self.theme,
                                                )
                                                .on_hover_text(tr(lang, "Mover para cima"))
                                                .clicked()
                                            {
                                                op = Some((i, "up"));
                                            }
                                            if icons::small_icon_button(
                                                ui,
                                                Icon::ResetSpin,
                                                None,
                                                false,
                                                &self.theme,
                                            )
                                            .on_hover_text(tr(lang, "Valores padrão"))
                                            .clicked()
                                            {
                                                op = Some((i, "reset"));
                                            }
                                            if !matches!(fx.kind, FxKind::Ofx | FxKind::Vst3)
                                                && ui
                                                    .small_button("Salvar preset")
                                                    .on_hover_text("Salvar parâmetros atuais como preset próprio no navegador")
                                                    .clicked()
                                            {
                                                self.dlg.save_preset_for = Some((target, i));
                                                self.dlg.save_preset_name =
                                                    format!("{} personalizado", fx.kind.name());
                                            }
                                        },
                                    );
                                });
                                if self.dlg.save_preset_for == Some((target, i)) {
                                    ui.horizontal(|ui| {
                                        ui.label("Preset:");
                                        ui.add(
                                            egui::TextEdit::singleline(
                                                &mut self.dlg.save_preset_name,
                                            )
                                            .desired_width(150.0),
                                        );
                                        let valid = !self.dlg.save_preset_name.trim().is_empty();
                                        if ui.add_enabled(valid, egui::Button::new("Salvar")).clicked()
                                        {
                                            confirm_save_preset = Some((
                                                fx.clone(),
                                                self.dlg.save_preset_name.trim().to_string(),
                                            ));
                                        }
                                        if ui.button("Cancelar").clicked() {
                                            self.dlg.save_preset_for = None;
                                        }
                                    });
                                }
                                if fx.kind == FxKind::ColorCorrector
                                    && ui
                                        .small_button(
                                            "Editar LUT (.cube) e Curvas RGB/HSL no Color Grading",
                                        )
                                        .clicked()
                                {
                                    open_color_grading = true;
                                }
                                if fx.kind == FxKind::Ofx {
                                    changed |= crate::plugin_manager::ofx_params_editor(
                                        ui,
                                        lang,
                                        fx,
                                        &self.theme,
                                        local_t,
                                        tol,
                                    );
                                }
                                if fx.kind == FxKind::Vst3 {
                                    changed |= crate::plugin_manager::vst3_params_editor(
                                        ui,
                                        lang,
                                        fx,
                                        &self.theme,
                                        local_t,
                                        tol,
                                    );
                                }
                                let specs = fx.kind.params();
                                let fx_id = fx.id;
                                if fx.kind == FxKind::ParametricEq {
                                    changed |= parametric_eq_graph_ui(
                                        ui,
                                        fx,
                                        specs,
                                        local_t,
                                        tol,
                                        &self.theme,
                                        lang,
                                    );
                                    ui.add_space(4.0);
                                }
                                egui::Grid::new("params").num_columns(3).show(ui, |ui| {
                                    for (pi, spec) in specs.iter().enumerate() {
                                        let Some(p) = fx.params.get_mut(pi) else {
                                            continue;
                                        };
                                        ui.label(spec.name_in(lang));
                                        let mut v = p.eval(local_t);
                                        let r = if spec.toggle {
                                            let mut b = v > 0.5;
                                            let r = ui.checkbox(&mut b, "");
                                            v = if b { 1.0 } else { 0.0 };
                                            r
                                        } else {
                                            let mut sl =
                                                egui::Slider::new(&mut v, spec.min..=spec.max);
                                            if spec.max > 1000.0
                                                || (spec.min > 0.0
                                                    && spec.max / spec.min.max(1e-3) > 100.0)
                                            {
                                                sl = sl.logarithmic(true);
                                            }
                                            ui.add(sl)
                                        };
                                        if r.changed() {
                                            p.edit_at(local_t, v, tol);
                                            changed = true;
                                        }
                                        ui.horizontal(|ui| {
                                            let has_key_here =
                                                p.keys.iter().any(|k| k.0.abs_diff(local_t) <= tol);
                                            if icons::small_icon_button(
                                                ui,
                                                if has_key_here {
                                                    Icon::KeyframeFilled
                                                } else {
                                                    Icon::KeyframeEmpty
                                                },
                                                None,
                                                has_key_here,
                                                &self.theme,
                                            )
                                            .on_hover_text(tr(lang, "Criar keyframe neste tempo"))
                                            .clicked()
                                            {
                                                if p.keys.is_empty() && local_t > tol {
                                                    p.keys.push((Ticks::ZERO, p.value));
                                                }
                                                p.set_key(local_t, v, tol);
                                                changed = true;
                                            }
                                            if !p.keys.is_empty() {
                                                ui.label(
                                                    egui::RichText::new(format!(
                                                        "{}",
                                                        p.keys.len()
                                                    ))
                                                    .small(),
                                                );
                                                if icons::small_icon_button(
                                                    ui,
                                                    Icon::Backspace,
                                                    None,
                                                    false,
                                                    &self.theme,
                                                )
                                                .on_hover_text(tr(lang, "Remover keyframes"))
                                                .clicked()
                                                {
                                                    p.value = v;
                                                    p.clear_keys();
                                                    changed = true;
                                                }
                                            }
                                            if p.keys.len() >= 2 {
                                                let gid = egui::Id::new(("fx_vgraph", fx_id, pi));
                                                let on: bool =
                                                    ui.data(|d| d.get_temp(gid)).unwrap_or(false);
                                                if icons::small_icon_button(
                                                    ui,
                                                    Icon::VelocityEnvelope,
                                                    None,
                                                    on,
                                                    &self.theme,
                                                )
                                                .on_hover_text(tr(
                                                    lang,
                                                    "Gráfico de velocidade: arraste as alças para ajustar a interpolação Bézier",
                                                ))
                                                .clicked()
                                                {
                                                    ui.data_mut(|d| d.insert_temp(gid, !on));
                                                }
                                            }
                                        });
                                        ui.end_row();
                                    }
                                });
                                changed |= crate::velocity_graph::fx_param_graphs(
                                    ui,
                                    fx,
                                    specs,
                                    fx_id,
                                    local_t,
                                    span,
                                    tol,
                                    &self.theme,
                                    lang,
                                );
                                ui.separator();
                            });
                        }
                    });
                if let Some(fx) = strip_slot.and_then(|s| chain_copy.get_mut(s)) {
                    let idx = fx_animated_params(fx);
                    // parâmetros OFX animados ganham pista própria, depois dos nativos
                    let oidx = fx_animated_ofx_params(fx);
                    let n_rows = idx.len() + oidx.len();
                    if n_rows > 0 {
                        ui.separator();
                        let specs = fx.kind.params();
                        let row_id = egui::Id::new(("fx_strip_row", fx.id));
                        let active: usize = ui
                            .data(|d| d.get_temp(row_id))
                            .unwrap_or(0usize)
                            .min(n_rows - 1);
                        let ofx_params = fx.ofx.as_ref().map_or(&[][..], |o| &o.params[..]);
                        let names: Vec<String> = idx
                            .iter()
                            .map(|&pi| {
                                specs
                                    .get(pi)
                                    .map(|s| s.name_in(lang).to_string())
                                    .unwrap_or_default()
                            })
                            .chain(
                                oidx.iter()
                                    .map(|&oi| ofx_params.get(oi).map_or_else(String::new, |p| p.name.clone())),
                            )
                            .collect();
                        let rows: Vec<crate::kf_window::KfRow<'_>> = idx
                            .iter()
                            .enumerate()
                            .filter_map(|(ri, &pi)| {
                                let p = fx.params.get(pi)?;
                                Some(crate::kf_window::KfRow {
                                    label: names.get(ri).map_or("", String::as_str),
                                    keys: p
                                        .keys
                                        .iter()
                                        .enumerate()
                                        .map(|(k, (kt, _))| {
                                            (*kt, p.curves.get(k).copied().unwrap_or_default())
                                        })
                                        .collect(),
                                    eases: (0..p.keys.len()).map(|k| p.ease_index(k)).collect(),
                                    values: p.keys.iter().map(|k| k.1).collect(),
                                    removable: true,
                                    bypassed: p.bypassed,
                                    bezier: true,
                                    checked: None,
                                    selected: ri == active,
                                })
                            })
                            .chain(oidx.iter().enumerate().filter_map(|(oi_row, &oi)| {
                                let p = ofx_params.get(oi)?;
                                let ri = idx.len() + oi_row;
                                Some(crate::kf_window::KfRow {
                                    label: names.get(ri).map_or("", String::as_str),
                                    keys: p.keys.iter().map(|k| (k.0, Curve::default())).collect(),
                                    eases: vec![None; p.keys.len()],
                                    values: Vec::new(),
                                    // OFX: interpolação linear (ou segura), sem Bézier nem desativar
                                    removable: false,
                                    bypassed: false,
                                    bezier: false,
                                    checked: None,
                                    selected: ri == active,
                                })
                            }))
                            .collect();
                        let last_key = fx
                            .params
                            .iter()
                            .flat_map(|p| p.keys.iter().map(|k| k.0))
                            .chain(ofx_params.iter().flat_map(|p| p.keys.iter().map(|k| k.0)))
                            .max()
                            .unwrap_or(Ticks::ZERO);
                        let len = span.unwrap_or_else(|| {
                            (last_key + Ticks::from_secs_f64_clamped(10.0))
                                .max(local_t + Ticks::from_secs_f64_clamped(10.0))
                                .max(Ticks::from_secs_f64_clamped(30.0))
                        });
                        let mut sync = true;
                        let fmt = |x: Ticks| self.fmt_time(x);
                        let out = crate::kf_window::keyframe_strip(
                            ui,
                            egui::Id::new(("fx_strip", fx.id)),
                            &rows,
                            len,
                            local_t.clamp_safe(Ticks::ZERO, len),
                            &mut sync,
                            &fmt,
                            &self.theme,
                            lang,
                        );
                        let active = out.select_row.unwrap_or(active).min(n_rows - 1);
                        ui.data_mut(|d| d.insert_temp(row_id, active));
                        if let Some(s) = out.seek {
                            fx_seek = Some(s);
                        }
                        changed |= apply_fx_strip(fx, &idx, active, &out, local_t, tol, &mut fx_seek);
                        changed |= apply_ofx_strip(
                            fx,
                            &oidx,
                            idx.len(),
                            active,
                            &out,
                            local_t,
                            tol,
                            &mut fx_seek,
                        );
                    }
                }
            });
        self.dlg.fx_chooser_open = chooser_open;
        self.dlg.fx_chooser_cat = chooser_cat;
        self.dlg.fx_chooser_filter = chooser_filter;
        self.dlg.fx_chooser_selected = chooser_selected;
        self.dlg.fx_selected_slot = sel_slot;
        if let Some(lt) = fx_seek {
            // o tempo da faixa é local ao evento; nos outros alvos, o da linha do tempo
            let at = match target {
                FxTarget::Event(id) => self.project.event(id).map(|e| e.start + lt),
                _ => Some(lt),
            };
            if let Some(at) = at {
                self.set_cursor(at);
            }
        }
        let make_instances = |item: FxChooserItem| -> Vec<FxInstance> {
            match item {
                FxChooserItem::Native(k) => vec![FxInstance::new(k)],
                FxChooserItem::SavedChain(ci) => self
                    .prefs
                    .fx_chains
                    .get(ci)
                    .map(EditorSession::instantiate_saved_fx_chain)
                    .unwrap_or_default(),
                FxChooserItem::Ofx {
                    binary,
                    identifier,
                    label,
                } => vec![FxInstance::new_ofx(&binary, &identifier, &label)],
                FxChooserItem::Vst3 {
                    binary,
                    class_id,
                    name,
                    is_instrument,
                } => vec![FxInstance::new_vst3_with_kind(
                    &binary,
                    &class_id,
                    &name,
                    is_instrument,
                )],
            }
        };
        if let Some((slot, item)) = replace_item {
            if slot < chain_copy.len() {
                let insts = make_instances(item);
                if let Some(first) = insts.into_iter().next() {
                    chain_copy[slot] = first;
                    self.dlg.fx_selected_slot = Some(slot);
                    changed = true;
                }
            }
        }
        if let Some(item) = add_item {
            let insts = make_instances(item);
            if !insts.is_empty() {
                chain_copy.extend(insts);
                self.dlg.fx_selected_slot = Some(chain_copy.len().saturating_sub(1));
                changed = true;
            }
        }
        if chooser_ok {
            self.dlg.fx_chooser_open = false;
            self.dlg.fx_chooser_snapshot = None;
            if chain_copy.is_empty() {
                open = false;
            }
        }
        if chooser_cancel {
            if let Some(snap) = self.dlg.fx_chooser_snapshot.take() {
                let was_empty = snap.is_empty();
                chain_copy = snap;
                changed = true;
                if was_empty {
                    open = false;
                }
            }
            self.dlg.fx_chooser_open = false;
        }
        if let Some((i, what)) = op {
            match what {
                "del" => {
                    chain_copy.remove(i);
                }
                "up" => chain_copy.swap(i, i - 1),
                "down" => chain_copy.swap(i, i + 1),
                "reset" => {
                    let id = chain_copy[i].id;
                    // OFX/VST3: mantém o plug-in e volta só os valores ao padrão dele
                    let ofx = chain_copy[i].ofx.take().map(|mut o| {
                        o.params.clear();
                        o
                    });
                    let vst3 = chain_copy[i].vst3.take().map(|mut v| {
                        v.params.clear();
                        v.state = None;
                        v
                    });
                    chain_copy[i] = FxInstance::new(chain_copy[i].kind);
                    chain_copy[i].id = id;
                    chain_copy[i].ofx = ofx;
                    chain_copy[i].vst3 = vst3;
                }
                _ => {}
            }
            changed = true;
        }
        if let Some(ci) = apply_saved_chain {
            if let Some(saved) = self.prefs.fx_chains.get(ci).cloned() {
                let items = EditorSession::instantiate_saved_fx_chain(&saved);
                if !items.is_empty() {
                    self.checkpoint();
                    chain_copy.extend(items);
                    changed = true;
                    self.set_status(format!("Cadeia \"{}\" aplicada.", saved.name));
                }
            }
        }
        if let Some(ci) = delete_saved_chain {
            if ci < self.prefs.fx_chains.len() {
                self.prefs.fx_chains.remove(ci);
                let _ = self.prefs.save();
            }
        }
        if let Some(name) = confirm_save_chain {
            if let Some(chain_pref) =
                EditorSession::capture_saved_fx_chain(&name, audio, &chain_copy)
            {
                self.prefs
                    .fx_chains
                    .retain(|c| !(c.audio == audio && c.name == chain_pref.name));
                self.prefs.fx_chains.push(chain_pref);
                self.prefs.sanitize();
                let _ = self.prefs.save();
                self.dlg.save_chain_target = None;
                self.set_status(format!("Cadeia \"{name}\" salva nas Preferências."));
            }
        }
        if let Some((fx, name)) = confirm_save_preset {
            let mut preset = neoveg_common::prefs::UserFxPresetPref {
                name: name.clone(),
                fx_kind: fx.kind.id().to_string(),
                values: fx.values(local_t),
            };
            if preset.sanitize() {
                self.prefs
                    .user_fx_presets
                    .retain(|p| !(p.fx_kind == preset.fx_kind && p.name == preset.name));
                self.prefs.user_fx_presets.push(preset);
                self.prefs.sanitize();
                let _ = self.prefs.save();
                self.dlg.save_preset_for = None;
                self.set_status(format!("Preset \"{name}\" salvo para {}.", fx.kind.name()));
            }
        }
        if export_chain_file {
            if let Some(chain_pref) =
                EditorSession::capture_saved_fx_chain("Cadeia exportada", audio, &chain_copy)
            {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Cadeia Neoveg FX", &["neovegfxchain", "json"])
                    .set_file_name("cadeia.neovegfxchain")
                    .save_file()
                {
                    match serde_json::to_string_pretty(&chain_pref) {
                        Ok(json) => {
                            if let Err(e) = std::fs::write(&path, json) {
                                self.set_status(format!("Erro exportando cadeia: {e}"));
                            } else {
                                self.set_status("Cadeia de efeitos exportada.");
                            }
                        }
                        Err(e) => self.set_status(format!("Erro serializando cadeia: {e}")),
                    }
                }
            }
        }
        if import_chain_file {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("Cadeia Neoveg FX", &["neovegfxchain", "json"])
                .pick_file()
            {
                match std::fs::read_to_string(&path).ok().and_then(|s| {
                    serde_json::from_str::<neoveg_common::prefs::SavedFxChainPref>(&s).ok()
                }) {
                    Some(mut pref) => {
                        if pref.sanitize() && pref.audio == audio {
                            let items = EditorSession::instantiate_saved_fx_chain(&pref);
                            if !items.is_empty() {
                                self.checkpoint();
                                chain_copy.extend(items);
                                changed = true;
                                self.prefs
                                    .fx_chains
                                    .retain(|c| !(c.audio == audio && c.name == pref.name));
                                self.prefs.fx_chains.push(pref);
                                self.prefs.sanitize();
                                let _ = self.prefs.save();
                                self.set_status("Cadeia de efeitos importada e aplicada.");
                            }
                        } else {
                            self.set_status(
                                "Arquivo de cadeia incompatível (áudio/vídeo) ou inválido.",
                            );
                        }
                    }
                    None => self.set_status("Não foi possível ler a cadeia .neovegfxchain."),
                }
            }
        }
        if open_color_grading {
            self.exec_cmd(Some(ctx), "view.tab.color_grading");
        }
        if changed {
            if let Some(chain) = self.fx_chain_mut(target) {
                *chain = chain_copy;
            }
            self.dialog_change();
        }
        if !open {
            self.dlg.fx_target = None;
        }
    }

    // -----------------------------------------------------------------
    // Mídia gerada
    // -----------------------------------------------------------------

    fn gen_editor_window(&mut self, ctx: &egui::Context) {
        let Some(mid) = self.dlg.gen_editor else {
            return;
        };
        let Some(mi) = self.project.media.iter().position(|m| m.id == mid) else {
            self.dlg.gen_editor = None;
            return;
        };
        let MediaSource::Generated(mut spec) = self.project.media[mi].source.clone() else {
            self.dlg.gen_editor = None;
            return;
        };
        if self.gen_fonts.is_empty() {
            self.gen_fonts = crate::media::generate::list_system_fonts();
            if self.gen_fonts.is_empty() {
                self.gen_fonts.push(String::new());
            }
        }
        let lang = self.lang();
        let fonts = self.gen_fonts.clone();
        let mut open = true;
        let before = spec.clone();
        // centralizada: sem posição, o egui a punha no primeiro espaço livre,
        // por cima dos cabeçalhos de faixa
        crate::dialog_window::DialogWindow::new(tr(lang, "Mídia gerada"))
            .id(egui::Id::new("gen_editor_win"))
            .open(&mut open)
            .default_width(480.0)
            .min_width(440.0)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.screen_rect().center())
            .show(ctx, |ui| match &mut spec {
                GenSpec::Text(t) => {
                    ui.label(tr(lang, "Texto:"));
                    ui.add(
                        egui::TextEdit::multiline(&mut t.text)
                            .desired_rows(4)
                            .desired_width(f32::INFINITY),
                    );
                    egui::Grid::new("gen_txt").num_columns(2).show(ui, |ui| {
                        ui.label(tr(lang, "Fonte"));
                        let cur = if t.font_path.is_empty() {
                            tr(lang, "Padrão").to_string()
                        } else {
                            Path::new(&t.font_path)
                                .file_name()
                                .map(|s| s.to_string_lossy().to_string())
                                .unwrap_or_default()
                        };
                        egui::ComboBox::from_id_salt("font")
                            .selected_text(cur)
                            .height(300.0)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut t.font_path,
                                    String::new(),
                                    tr(lang, "Padrão"),
                                );
                                for f in &fonts {
                                    let n = Path::new(f)
                                        .file_name()
                                        .map(|s| s.to_string_lossy().to_string())
                                        .unwrap_or_default();
                                    ui.selectable_value(&mut t.font_path, f.clone(), n);
                                }
                            });
                        ui.end_row();
                        ui.label(tr(lang, "Tamanho (% altura)"));
                        ui.add(egui::Slider::new(&mut t.size, 1.0..=40.0));
                        ui.end_row();
                        ui.label(tr(lang, "Cor do texto"));
                        ui.color_edit_button_rgba_unmultiplied(&mut t.color);
                        ui.end_row();
                        ui.label(tr(lang, "Contorno"));
                        ui.horizontal(|ui| {
                            ui.add(egui::Slider::new(&mut t.outline, 0.0..=3.0));
                            ui.color_edit_button_rgba_unmultiplied(&mut t.outline_color);
                        });
                        ui.end_row();
                        ui.label(tr(lang, "Sombra"));
                        ui.checkbox(&mut t.shadow, "");
                        ui.end_row();
                        ui.label(tr(lang, "Fundo"));
                        ui.color_edit_button_rgba_unmultiplied(&mut t.background);
                        ui.end_row();
                        ui.label(tr(lang, "Alinhamento"));
                        ui.horizontal(|ui| {
                            ui.selectable_value(
                                &mut t.align,
                                TextAlign::Left,
                                tr(lang, "Esquerda"),
                            );
                            ui.selectable_value(
                                &mut t.align,
                                TextAlign::Center,
                                tr(lang, "Centro"),
                            );
                            ui.selectable_value(
                                &mut t.align,
                                TextAlign::Right,
                                tr(lang, "Direita"),
                            );
                        });
                        ui.end_row();
                        ui.label(tr(lang, "Direção do texto"));
                        let dir_label = match t.direction {
                            TextDirection::Auto => tr(lang, "Automática"),
                            TextDirection::Ltr => tr(lang, "Esquerda para direita (LTR)"),
                            TextDirection::Rtl => tr(lang, "Direita para esquerda (RTL)"),
                        };
                        egui::ComboBox::from_id_salt("gen_text_dir")
                            .selected_text(dir_label)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut t.direction,
                                    TextDirection::Auto,
                                    tr(lang, "Automática"),
                                );
                                ui.selectable_value(
                                    &mut t.direction,
                                    TextDirection::Ltr,
                                    tr(lang, "Esquerda para direita (LTR)"),
                                );
                                ui.selectable_value(
                                    &mut t.direction,
                                    TextDirection::Rtl,
                                    tr(lang, "Direita para esquerda (RTL)"),
                                );
                            });
                        ui.end_row();
                        ui.label(tr(lang, "Posição X / Y"));
                        ui.horizontal(|ui| {
                            ui.add(egui::Slider::new(&mut t.x, 0.0..=1.0));
                            ui.add(egui::Slider::new(&mut t.y, 0.0..=1.0));
                        });
                        ui.end_row();
                        ui.label(tr(lang, "Espaçamento de linha"));
                        ui.add(egui::Slider::new(&mut t.line_spacing, 0.6..=3.0));
                        ui.end_row();
                        ui.label(tr(lang, "Espaçamento de caracteres (Tracking)"));
                        ui.add(egui::Slider::new(&mut t.tracking, -0.2..=1.0).step_by(0.01));
                        ui.end_row();
                        ui.label(tr(lang, "Quebra automática de linha"));
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut t.wrap, "");
                            if t.wrap {
                                ui.add(
                                    egui::Slider::new(&mut t.wrap_width, 10.0..=100.0).suffix("%"),
                                );
                            }
                        });
                        ui.end_row();
                        ui.label(tr(lang, "Animação"));
                        egui::ComboBox::from_id_salt("anim")
                            .selected_text(t.anim.name_in(lang))
                            .show_ui(ui, |ui| {
                                for a in TextAnim::ALL {
                                    ui.selectable_value(&mut t.anim, a, a.name_in(lang));
                                }
                            });
                        ui.end_row();
                        ui.label(tr(lang, "Duração da animação (s)"));
                        ui.add(egui::Slider::new(&mut t.anim_duration, 0.5..=60.0));
                        ui.end_row();
                    });
                }
                GenSpec::SolidColor { color } => {
                    ui.horizontal(|ui| {
                        ui.label(tr(lang, "Cor"));
                        ui.color_edit_button_rgba_unmultiplied(color);
                    });
                }
                GenSpec::Gradient {
                    a,
                    b,
                    angle,
                    radial,
                } => {
                    ui.horizontal(|ui| {
                        ui.label(tr(lang, "Cor inicial"));
                        ui.color_edit_button_rgba_unmultiplied(a);
                        ui.label(tr(lang, "Cor final"));
                        ui.color_edit_button_rgba_unmultiplied(b);
                    });
                    ui.checkbox(radial, tr(lang, "Radial"));
                    ui.add(egui::Slider::new(angle, -180.0..=180.0).text(tr(lang, "Ângulo")));
                }
                GenSpec::Checkerboard { a, b, cells } => {
                    ui.horizontal(|ui| {
                        ui.color_edit_button_rgba_unmultiplied(a);
                        ui.color_edit_button_rgba_unmultiplied(b);
                    });
                    ui.add(egui::Slider::new(cells, 1..=64).text(tr(lang, "Células (vertical)")));
                }
                GenSpec::ColorBars => {
                    ui.label(tr(lang, "Barras de cor SMPTE (sem parâmetros)."));
                }
                GenSpec::Noise { mono, animated } => {
                    ui.checkbox(mono, tr(lang, "Monocromático"));
                    ui.checkbox(animated, tr(lang, "Animado"));
                }
                GenSpec::TestPattern { pattern } => {
                    let names = [
                        "Grade de convergência",
                        "Rampa de cinza",
                        "Placa de zona",
                        "Grade de pixels",
                    ];
                    let cur = names.get(*pattern as usize).copied().unwrap_or(names[0]);
                    egui::ComboBox::from_label(tr(lang, "Padrão"))
                        .selected_text(tr(lang, cur))
                        .show_ui(ui, |ui| {
                            for (i, n) in names.iter().enumerate() {
                                ui.selectable_value(pattern, i as u32, tr(lang, n));
                            }
                        });
                }
                GenSpec::NoiseTexture {
                    a,
                    b,
                    scale,
                    octaves,
                    animated,
                } => {
                    ui.horizontal(|ui| {
                        ui.label(tr(lang, "Cor inicial"));
                        ui.color_edit_button_rgba_unmultiplied(a);
                        ui.label(tr(lang, "Cor final"));
                        ui.color_edit_button_rgba_unmultiplied(b);
                    });
                    ui.add(egui::Slider::new(scale, 0.01..=1.0).text(tr(lang, "Escala")));
                    ui.add(egui::Slider::new(octaves, 1..=8).text(tr(lang, "Detalhe")));
                    ui.checkbox(animated, tr(lang, "Animado"));
                }
                GenSpec::CreditRoll(cr) => {
                    ui.horizontal(|ui| {
                        ui.label(tr(lang, "Título:"));
                        ui.text_edit_singleline(&mut cr.title);
                    });
                    ui.label(tr(
                        lang,
                        "Linhas (use # para cabeçalho e Função | Nome para duas colunas):",
                    ));
                    ui.add(
                        egui::TextEdit::multiline(&mut cr.lines)
                            .desired_rows(6)
                            .desired_width(f32::INFINITY),
                    );
                    ui.add(
                        egui::Slider::new(&mut cr.font_size, 1.5..=20.0)
                            .text(tr(lang, "Tamanho (%)")),
                    );
                    ui.add(
                        egui::Slider::new(&mut cr.scroll_duration, 1.0..=120.0)
                            .text(tr(lang, "Duração da rolagem (s)")),
                    );
                    ui.add(
                        egui::Slider::new(&mut cr.line_spacing, 0.9..=3.0)
                            .text(tr(lang, "Espaçamento entre linhas")),
                    );
                    ui.checkbox(
                        &mut cr.crawl_horizontal,
                        tr(lang, "Letreiro horizontal (crawl)"),
                    );
                    ui.horizontal(|ui| {
                        ui.label(tr(lang, "Cor do texto"));
                        ui.color_edit_button_rgba_unmultiplied(&mut cr.color);
                        ui.label(tr(lang, "Cabeçalhos"));
                        ui.color_edit_button_rgba_unmultiplied(&mut cr.header_color);
                        ui.label(tr(lang, "Fundo"));
                        ui.color_edit_button_rgba_unmultiplied(&mut cr.background);
                    });
                }
                GenSpec::Ofx(ofx_ref) => {
                    let mut tmp_fx = crate::model::FxInstance::new(FxKind::Ofx);
                    tmp_fx.id = mid;
                    tmp_fx.ofx = Some(ofx_ref.clone());
                    let tol = Ticks((self.project.settings.frame_dur().0 / 2).max(1));
                    let local_t = self.cursor;
                    if crate::plugin_manager::ofx_params_editor(
                        ui,
                        lang,
                        &mut tmp_fx,
                        &self.theme,
                        local_t,
                        tol,
                    ) {
                        if let Some(updated) = tmp_fx.ofx {
                            *ofx_ref = updated;
                        }
                    }
                }
            });
        if spec != before {
            self.dlg.edit_in_progress = self.dlg.edit_in_progress && true;
            let label = spec.label_in(lang);
            let m = &mut self.project.media[mi];
            m.source = MediaSource::Generated(spec);
            m.name = label.clone();
            for t in &mut self.project.tracks {
                for e in &mut t.events {
                    if e.media_id == mid {
                        e.name = label.clone();
                    }
                }
            }
            self.media.invalidate_generated(mid);
            self.thumbs.remove(&mid);
            self.dialog_change();
        }
        if !open {
            self.dlg.gen_editor = None;
        }
    }

    // -----------------------------------------------------------------
    // Renderização
    // -----------------------------------------------------------------

    fn render_window(&mut self, ctx: &egui::Context) {
        if self.dlg.render.is_none() {
            return;
        }
        let lang = self.lang();
        let mut open = true;
        let mut start = false;
        let mut send_encoder = false;
        let has_loop = self.project.loop_region.is_some();
        let pw = self.project.settings.width;
        let ph = self.project.settings.height;
        let fps = self.project.settings.fps;
        let sr = self.project.settings.sample_rate;
        let dur = self.project.duration();
        let loop_r = self.project.loop_region;
        let fmt_dur = self.fmt_time(dur);
        let fmt_loop = loop_r.map(|(a, b)| format!("{} → {}", self.fmt_time(a), self.fmt_time(b)));
        let mut use_loop = self.dlg.render_use_loop;
        let mut toggle_fav: Option<String> = None;
        let mut apply_tmpl: Option<TemplateView> = None;
        let mut save_tmpl = false;
        let mut delete_tmpl: Option<String> = None;
        let mut cancel_btn = false;
        let favs = self.prefs.render_favorites.clone();
        let (range_a, range_b) = match (use_loop && has_loop, loop_r) {
            (true, Some(lr)) => lr,
            _ => (Ticks::ZERO, dur),
        };
        let range_ticks = (range_b - range_a).max(Ticks::ZERO);
        let est_frames = fps.ticks_to_frame_round(range_ticks).max(0);
        let est_len_fmt = self.fmt_time(range_ticks);
        // lidos antes de emprestar o diálogo
        let customs = self.dlg.render_custom.clone();
        let render_recent = self.prefs.render_recent_folders.clone();
        let project_dir = self
            .path
            .as_deref()
            .and_then(Path::parent)
            .filter(|d| !d.as_os_str().is_empty())
            .map(|d| d.to_string_lossy().to_string());
        let rotated =
            self.project.settings.output_rotation != neoveg_engine::model::OutputRotation::Deg0;
        let mut open_dest_folder: Option<PathBuf> = None;
        let Some(r) = self.dlg.render.as_mut() else {
            return;
        };

        let free_disk = PathBuf::from(&r.path)
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .and_then(neoveg_engine::media::free_disk_bytes)
            .or_else(|| neoveg_engine::media::free_disk_bytes(&self.explorer_dir));
        let est_secs = range_ticks.as_secs_f64().max(0.0);

        crate::dialog_window::DialogWindow::new(tr(lang, "Renderizar como"))
            .id(egui::Id::new("render_as_win"))
            .open(&mut open)
            .resizable(true)
            .default_size([780.0, 500.0])
            .min_width(580.0)
            .show(ctx, |ui| {
                // Topo estilo VEGAS Pro: Pasta (recentes, Procurar, local do
                // projeto) e Nome, depois filtro e favoritos
                let cur = PathBuf::from(&r.path);
                let mut folder = cur
                    .parent()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default();
                let mut name = cur
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                let mut dest_changed = false;
                ui.horizontal(|ui| {
                    ui.label(tr(lang, "Pasta"));
                    dest_changed |= ui
                        .add(
                            egui::TextEdit::singleline(&mut folder)
                                .desired_width((ui.available_width() - 150.0).max(200.0)),
                        )
                        .changed();
                    egui::ComboBox::from_id_salt("render_recent_folders")
                        .selected_text("")
                        .width(18.0)
                        .show_ui(ui, |ui| {
                            if render_recent.is_empty() {
                                ui.label(tr(lang, "Nenhuma pasta recente"));
                            }
                            for f in &render_recent {
                                if ui.selectable_label(false, f).clicked() {
                                    folder = f.clone();
                                    dest_changed = true;
                                }
                            }
                        });
                    if ui
                        .add_enabled(project_dir.is_some(), egui::Button::new(tr(lang, "Projeto")))
                        .on_hover_text(tr(lang, "Pasta onde o projeto está salvo"))
                        .clicked()
                    {
                        if let Some(d) = &project_dir {
                            folder = d.clone();
                            dest_changed = true;
                        }
                    }
                    if ui.button(tr(lang, "Procurar...")).clicked() {
                        if let Some(d) = rfd::FileDialog::new().set_directory(&folder).pick_folder() {
                            folder = d.to_string_lossy().to_string();
                            dest_changed = true;
                        }
                    }
                    if icons::small_icon_button(ui, Icon::OpenFolder, None, false, &self.theme)
                        .on_hover_text(tr(lang, "Abrir pasta de destino no gerenciador de arquivos"))
                        .clicked()
                    {
                        let target_dir = if folder.trim().is_empty() {
                            self.explorer_dir.clone()
                        } else {
                            PathBuf::from(folder.trim())
                        };
                        open_dest_folder = Some(target_dir);
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(tr(lang, "Nome"));
                    dest_changed |= ui
                        .add(
                            egui::TextEdit::singleline(&mut name)
                                .desired_width((ui.available_width() - 96.0).max(200.0)),
                        )
                        .changed();
                    if ui
                        .button("...")
                        .on_hover_text(tr(lang, "Procurar destino"))
                        .clicked()
                    {
                        let ext = r.format.ext();
                        if let Some(p) = rfd::FileDialog::new()
                            .add_filter(ext.to_uppercase(), &[ext])
                            .set_file_name(
                                PathBuf::from(&r.path)
                                    .file_name()
                                    .map(|s| s.to_string_lossy().to_string())
                                    .unwrap_or_default(),
                            )
                            .save_file()
                        {
                            r.path = p.to_string_lossy().to_string();
                            dest_changed = false;
                        }
                    }
                });
                if dest_changed {
                    r.path = PathBuf::from(folder.trim())
                        .join(name.trim())
                        .to_string_lossy()
                        .to_string();
                }
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut r.filter)
                            .hint_text(tr(lang, "Filtrar formatos ou modelos..."))
                            .desired_width(220.0),
                    );
                    ui.checkbox(&mut r.only_favorites, tr(lang, "★ Favoritos"));
                    ui.checkbox(&mut r.match_project, tr(lang, "Igual ao projeto"))
                        .on_hover_text(tr(
                            lang,
                            "Só modelos com o tamanho e a taxa de quadros do projeto (marcados com =).",
                        ));
                    ui.checkbox(&mut r.show_all_formats, tr(lang, "Mostrar todos os formatos"))
                        .on_hover_text(tr(
                            lang,
                            "Lista os modelos de todos os formatos juntos na coluna da direita",
                        ));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.toggle_value(&mut r.customizing, tr(lang, "Personalizar modelo..."));
                    });
                });
                ui.separator();

                let query = r.filter.trim().to_lowercase();
                let proj_key = (pw, ph, fps);
                let views: Vec<TemplateView> = RENDER_TEMPLATES
                    .iter()
                    .map(|t| TemplateView::builtin(t, lang, proj_key))
                    .chain(customs.iter().map(|c| TemplateView::custom(c, proj_key)))
                    .collect();
                let (only_fav, match_proj) = (r.only_favorites, r.match_project);
                let passes = |t: &TemplateView| {
                    if only_fav && !favs.contains(&t.id) {
                        return false;
                    }
                    if match_proj && !t.matches {
                        return false;
                    }
                    query.is_empty()
                        || t.title.to_lowercase().contains(&query)
                        || t.summary.to_lowercase().contains(&query)
                        || t.format.name_in(lang).to_lowercase().contains(&query)
                };
                let list_h = render_template_list_height(if r.customizing {
                    (ui.available_height() - 160.0).max(160.0)
                } else {
                    (ui.available_height() - 96.0).max(180.0)
                })
                .min(250.0);

                // Painéis separados de Formatos (esquerda) e Modelos (direita), como no VEGAS Pro
                ui.columns(2, |cols| {
                    let left = &mut cols[0];
                    left.label(egui::RichText::new(tr(lang, "Formatos")).strong());
                    left.add_space(2.0);
                    egui::ScrollArea::vertical()
                        .id_salt("render_formats_scroll")
                        .max_height(list_h)
                        .show(left, |ui| {
                            let scroll_key = egui::Id::new("render_fmt_last_scrolled");
                            let last_fmt =
                                ui.ctx().data(|d| d.get_temp::<RenderFormat>(scroll_key));
                            let want_scroll = last_fmt != Some(r.format);
                            let mut any_fmt = false;
                            for fmt in RenderFormat::ALL {
                                let has_match =
                                    views.iter().any(|t| t.format == fmt && passes(t));
                                if !has_match {
                                    continue;
                                }
                                any_fmt = true;
                                let sel_fmt = r.format == fmt;
                                let lbl = format!("{} (.{})", fmt.name_in(lang), fmt.ext());
                                let resp = ui.selectable_label(sel_fmt, lbl);
                                if sel_fmt && want_scroll {
                                    resp.scroll_to_me(Some(egui::Align::Center));
                                    ui.ctx().data_mut(|d| d.insert_temp(scroll_key, r.format));
                                }
                                if resp.clicked() && !sel_fmt {
                                    r.format = fmt;
                                    r.path = PathBuf::from(&r.path)
                                        .with_extension(r.format.ext())
                                        .to_string_lossy()
                                        .to_string();
                                    if let Some(first_t) =
                                        views.iter().find(|t| t.format == r.format)
                                    {
                                        apply_tmpl = Some(first_t.clone());
                                    }
                                }
                            }
                            if !any_fmt {
                                ui.label(
                                    egui::RichText::new(tr(
                                        lang,
                                        "Nenhum modelo corresponde ao filtro atual.",
                                    ))
                                    .small()
                                    .weak(),
                                );
                            }
                        });

                    let right = &mut cols[1];
                    right.label(egui::RichText::new(tr(lang, "Modelos")).strong());
                    right.add_space(2.0);
                    egui::ScrollArea::vertical()
                        .id_salt("render_templates_scroll")
                        .max_height(list_h)
                        .show(right, |ui| {
                            let show_all_fmts =
                                r.show_all_formats || !query.is_empty() || r.only_favorites;
                            let matching: Vec<&TemplateView> = views
                                .iter()
                                .filter(|t| show_all_fmts || t.format == r.format)
                                .filter(|t| passes(t))
                                .collect();
                            if matching.is_empty() {
                                ui.label(
                                    egui::RichText::new(tr(
                                        lang,
                                        "Nenhum modelo corresponde ao filtro atual.",
                                    ))
                                    .small()
                                    .weak(),
                                );
                            } else {
                                for t in matching {
                                    let is_fav = favs.contains(&t.id);
                                    let selected = r.template_id == t.id && r.format == t.format;
                                    ui.horizontal(|ui| {
                                        if ui
                                            .small_button(if is_fav { "★" } else { "☆" })
                                            .on_hover_text(tr(lang, "Alternar favorito"))
                                            .clicked()
                                        {
                                            toggle_fav = Some(t.id.clone());
                                        }
                                        // "=": mesmo tamanho e taxa do projeto, como no VEGAS
                                        let label = if t.matches {
                                            format!("= {}", t.title)
                                        } else {
                                            t.title.clone()
                                        };
                                        let resp = ui.selectable_label(selected, label);
                                        let resp = if t.custom {
                                            resp.on_hover_text(tr(lang, "Modelo personalizado"))
                                        } else {
                                            resp
                                        };
                                        if resp.clicked() {
                                            apply_tmpl = Some(t.clone());
                                        }
                                    });
                                }
                            }
                        });
                });

                if let Some(tmpl) = apply_tmpl {
                    r.format = tmpl.format;
                    r.template_id = tmpl.id.clone();
                    r.fps = tmpl.fps;
                    if tmpl.custom {
                        r.template_name = tmpl.title.clone();
                        r.template_notes = tmpl.notes.clone();
                    }
                    if tmpl.half_project {
                        r.width = ((pw / 2) / 2).max(8) * 2;
                        r.height = ((ph / 2) / 2).max(8) * 2;
                    } else if let Some((tw, th)) = tmpl.resolution {
                        r.width = tw;
                        r.height = th;
                    } else {
                        r.width = pw;
                        r.height = ph;
                    }
                    r.quality = tmpl.quality;
                    r.include_audio = tmpl.include_audio;
                    r.wav_bits = tmpl.wav_bits;
                    if tmpl.video_bitrate_kbps > 0 {
                        r.video_bitrate_kbps = tmpl.video_bitrate_kbps;
                    }
                    if tmpl.audio_bitrate_kbps > 0 {
                        r.audio_bitrate_kbps = tmpl.audio_bitrate_kbps;
                    }
                    if tmpl.format.uses_video_bitrate() {
                        r.rate_control = tmpl.rate_control;
                        if tmpl.video_max_bitrate_kbps > 0 {
                            r.video_max_bitrate_kbps = tmpl.video_max_bitrate_kbps;
                        }
                        if tmpl.video_quality > 0 {
                            r.video_quality = tmpl.video_quality;
                        }
                    }
                    r.path = PathBuf::from(&r.path)
                        .with_extension(r.format.ext())
                        .to_string_lossy()
                        .to_string();
                }

                if let Some(active_t) = views.iter().find(|t| t.id == r.template_id) {
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        ui.label(egui::RichText::new(&active_t.title).small().strong());
                        if !active_t.summary.is_empty() {
                            ui.label(
                                egui::RichText::new(format!("— {}", active_t.summary))
                                    .small()
                                    .weak(),
                            );
                        }
                    });
                }

                if r.customizing {
                    ui.separator();
                    egui::Grid::new("rg_custom").num_columns(2).show(ui, |ui| {
                        if !r.format.is_audio_only() {
                            ui.label(tr(lang, "Resolução"));
                            ui.horizontal(|ui| {
                                ui.add(egui::DragValue::new(&mut r.width).range(16..=8192));
                                ui.label("x");
                                ui.add(egui::DragValue::new(&mut r.height).range(16..=8192));
                                if ui.small_button(tr(lang, "Projeto")).clicked() {
                                    r.width = pw;
                                    r.height = ph;
                                }
                                if ui.small_button("1/2").clicked() {
                                    r.width = pw / 2;
                                    r.height = ph / 2;
                                }
                            });
                            r.width = (r.width / 2).max(8) * 2;
                            r.height = (r.height / 2).max(8) * 2;
                            ui.end_row();
                            ui.label(tr(lang, "Taxa de quadros"));
                            let proj_l = tr_args(
                                lang,
                                "Projeto ({fps})",
                                &[("fps", &fps.label_in(lang))],
                            );
                            egui::ComboBox::from_id_salt("render_fps")
                                .selected_text(match r.fps {
                                    Some(f) => f.label_in(lang),
                                    None => proj_l.clone(),
                                })
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(&mut r.fps, None, proj_l);
                                    for f in RENDER_FPS_CHOICES {
                                        ui.selectable_value(&mut r.fps, Some(f), f.label_in(lang));
                                    }
                                });
                            ui.end_row();
                        }
                        if r.format.uses_jpeg_quality() {
                            ui.label(tr(lang, "Qualidade JPEG"));
                            ui.add(egui::Slider::new(&mut r.quality, 30..=100));
                            ui.end_row();
                        }
                        if r.format.uses_video_bitrate() {
                            ui.label(tr(lang, "Modo da taxa de bits"));
                            ui.horizontal_wrapped(|ui| {
                                ui.radio_value(
                                    &mut r.rate_control,
                                    RateControl::Variable,
                                    tr(lang, "Variável"),
                                );
                                ui.radio_value(
                                    &mut r.rate_control,
                                    RateControl::Constant,
                                    tr(lang, "Constante"),
                                );
                                ui.radio_value(
                                    &mut r.rate_control,
                                    RateControl::Quality,
                                    tr(lang, "Qualidade constante"),
                                );
                            });
                            ui.end_row();
                            match r.rate_control {
                                RateControl::Constant => {
                                    ui.label(tr(lang, "Taxa de bits vídeo"));
                                    ui.add(
                                        egui::DragValue::new(&mut r.video_bitrate_kbps)
                                            .range(500..=100_000)
                                            .suffix(" kbps"),
                                    );
                                    ui.end_row();
                                }
                                RateControl::Variable => {
                                    ui.label(tr(lang, "Média"));
                                    ui.add(
                                        egui::DragValue::new(&mut r.video_bitrate_kbps)
                                            .range(500..=100_000)
                                            .suffix(" kbps"),
                                    );
                                    ui.end_row();
                                    ui.label(tr(lang, "Máxima"));
                                    ui.add(
                                        egui::DragValue::new(&mut r.video_max_bitrate_kbps)
                                            .range(500..=200_000)
                                            .suffix(" kbps"),
                                    );
                                    ui.end_row();
                                    r.video_max_bitrate_kbps =
                                        r.video_max_bitrate_kbps.max(r.video_bitrate_kbps);
                                }
                                RateControl::Quality => {
                                    ui.label(tr(lang, "Qualidade"));
                                    ui.add(egui::Slider::new(&mut r.video_quality, 1..=100))
                                        .on_hover_text(tr(
                                            lang,
                                            "Mais alto: imagem melhor e arquivo maior. O tamanho acompanha o conteúdo.",
                                        ));
                                    ui.end_row();
                                }
                            }
                        }
                        if r.format.uses_audio_bitrate() {
                            ui.label(tr(lang, "Taxa de bits áudio"));
                            ui.add(
                                egui::DragValue::new(&mut r.audio_bitrate_kbps)
                                    .range(64..=512)
                                    .suffix(" kbps"),
                            );
                            ui.end_row();
                        }
                        if !r.format.is_audio_only() {
                            ui.label(tr(lang, "Áudio"));
                            ui.checkbox(
                                &mut r.include_audio,
                                if r.format.has_embedded_audio() {
                                    tr(lang, "Incluir áudio no arquivo")
                                } else {
                                    tr(lang, "Gerar WAV ao lado")
                                },
                            );
                            ui.end_row();
                        }
                        ui.label(tr(lang, "Modelo"));
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut r.template_name)
                                    .hint_text(tr(lang, "Nome do modelo"))
                                    .desired_width(180.0),
                            );
                            let named = !r.template_name.trim().is_empty();
                            if ui
                                .add_enabled(named, egui::Button::new(tr(lang, "Salvar modelo")))
                                .clicked()
                            {
                                save_tmpl = true;
                            }
                            let is_custom = r
                                .template_id
                                .starts_with(crate::render_templates::CUSTOM_PREFIX);
                            if ui
                                .add_enabled(is_custom, egui::Button::new(tr(lang, "Excluir modelo")))
                                .on_disabled_hover_text(tr(
                                    lang,
                                    "Os modelos de fábrica não podem ser excluídos.",
                                ))
                                .clicked()
                            {
                                delete_tmpl = Some(r.template_id.clone());
                            }
                        });
                        ui.end_row();
                        ui.label(tr(lang, "Notas"));
                        ui.add(
                            egui::TextEdit::singleline(&mut r.template_notes)
                                .desired_width(320.0),
                        );
                        ui.end_row();
                        if r.format.uses_wav_bits() {
                            ui.label(tr(lang, "Profundidade PCM"));
                            ui.horizontal(|ui| {
                                ui.selectable_value(
                                    &mut r.wav_bits,
                                    WavBits::Pcm16,
                                    tr(lang, "16 bits"),
                                );
                                ui.selectable_value(
                                    &mut r.wav_bits,
                                    WavBits::Pcm24,
                                    tr(lang, "24 bits"),
                                );
                                ui.selectable_value(
                                    &mut r.wav_bits,
                                    WavBits::Float32,
                                    tr(lang, "32 bits float"),
                                );
                            });
                            ui.end_row();
                        }
                    });
                }

                ui.separator();
                let est_bytes = estimate_render_bytes(
                    r.format,
                    est_secs,
                    r.width,
                    r.height,
                    fps.as_f64(),
                    sr,
                    r.video_bitrate_kbps,
                    r.audio_bitrate_kbps,
                    r.include_audio,
                    r.wav_bits,
                    r.quality,
                    r.rate_control,
                );
                let human = neoveg_engine::media::format_bytes_human;
                egui::CollapsingHeader::new(tr(lang, "Opções de renderização"))
                    .id_salt("render_options")
                    .default_open(true)
                    .show(ui, |ui| {
                        let loop_str = fmt_loop.clone().unwrap_or_default();
                        ui.add_enabled(
                            has_loop,
                            egui::Checkbox::new(
                                &mut use_loop,
                                tr_args(
                                    lang,
                                    "Renderizar somente a região de loop {range}",
                                    &[("range", &loop_str)],
                                ),
                            ),
                        )
                        .on_disabled_hover_text(tr(
                            lang,
                            "Crie uma seleção de tempo na timeline para usar esta opção.",
                        ));
                        if !use_loop {
                            ui.label(
                                egui::RichText::new(tr_args(
                                    lang,
                                    "Projeto inteiro ({dur})",
                                    &[("dur", &fmt_dur)],
                                ))
                                .small()
                                .weak(),
                            );
                        }
                        if !r.format.is_audio_only() {
                            ui.checkbox(
                                &mut r.stretch_to_fill,
                                tr(
                                    lang,
                                    "Esticar o vídeo para preencher o tamanho de saída (sem faixas pretas)",
                                ),
                            );
                            ui.add_enabled(
                                rotated,
                                egui::Checkbox::new(
                                    &mut r.use_output_rotation,
                                    tr(lang, "Usar a rotação de saída do projeto"),
                                ),
                            )
                            .on_disabled_hover_text(tr(
                                lang,
                                "O projeto não tem rotação de saída.",
                            ));
                        }
                        ui.add_enabled(
                            r.format.is_audio_only() || r.include_audio,
                            egui::Checkbox::new(
                                &mut r.loudness_log,
                                tr(lang, "Salvar log de loudness ao lado do arquivo"),
                            ),
                        )
                        .on_hover_text(tr(
                            lang,
                            "Mede a loudness da mixagem e grava <nome>_loud.txt na mesma pasta.",
                        ));
                    });
                ui.group(|ui| {
                    let video_line = if r.format.is_audio_only() {
                        tr_args(lang, "Somente áudio • {sr} Hz", &[("sr", &sr)])
                    } else {
                        let fps_l = fps.label_in(lang);
                        tr_args(
                            lang,
                            "{w}×{h} • {fps} • {frames} quadro(s) • {sr} Hz",
                            &[
                                ("w", &r.width),
                                ("h", &r.height),
                                ("fps", &fps_l),
                                ("frames", &est_frames),
                                ("sr", &sr),
                            ],
                        )
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui.label(egui::RichText::new(video_line).small());
                        ui.separator();
                        ui.label(
                            egui::RichText::new(tr_args(
                                lang,
                                "Duração selecionada: {dur}",
                                &[("dur", &est_len_fmt)],
                            ))
                            .small()
                            .weak(),
                        );
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            egui::RichText::new(tr(lang, "Tamanho estimado:"))
                                .small()
                                .weak(),
                        );
                        let by_content = r.format.uses_video_bitrate()
                            && r.rate_control == RateControl::Quality;
                        ui.label(
                            egui::RichText::new(if by_content {
                                tr(lang, "depende do conteúdo (qualidade constante)").to_string()
                            } else {
                                human(est_bytes)
                            })
                            .small()
                            .monospace()
                            .strong(),
                        );
                        ui.separator();
                        ui.label(
                            egui::RichText::new(tr(lang, "Espaço livre em disco:"))
                                .small()
                                .weak(),
                        );
                        let low_disk = free_disk.is_some_and(|fb| est_bytes > fb);
                        let free_s = free_disk.map(human).unwrap_or_else(|| "—".to_string());
                        ui.label(egui::RichText::new(free_s).small().monospace().color(
                            if low_disk {
                                self.theme.offline_fg
                            } else {
                                self.theme.text_primary
                            },
                        ));
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            egui::RichText::new(tr(lang, "Tempo estimado:"))
                                .small()
                                .weak(),
                        );
                        let frames = r
                            .fps
                            .map_or(est_frames, |f| f.ticks_to_frame_round(range_ticks).max(0));
                        let est = crate::render::estimate_render_secs(
                            r.format,
                            frames as u64,
                            r.width,
                            r.height,
                        );
                        match est {
                            Some(secs) => {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "~{}",
                                        crate::render::format_duration_estimate(secs)
                                    ))
                                    .small()
                                    .monospace()
                                    .strong(),
                                )
                                .on_hover_text(tr(
                                    lang,
                                    "Pela velocidade das últimas renderizações neste formato; efeitos e mídia pesada mudam o tempo.",
                                ));
                            }
                            None => {
                                ui.label(
                                    egui::RichText::new(tr(
                                        lang,
                                        "— (aparece depois da primeira renderização neste formato)",
                                    ))
                                    .small()
                                    .weak(),
                                );
                            }
                        }
                    });
                });

                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if icons::icon_button(
                        ui,
                        Icon::RenderClapper,
                        Some(tr(lang, "Renderizar")),
                        false,
                        true,
                        &self.theme,
                    )
                    .clicked()
                    {
                        start = true;
                    }
                    if icons::icon_button(
                        ui,
                        Icon::EncoderQueue,
                        Some(tr(lang, "Enviar para o Encoder")),
                        false,
                        true,
                        &self.theme,
                    )
                    .on_hover_text(tr(
                        lang,
                        "Adiciona a timeline à fila em lote do Neoveg Encoder",
                    ))
                    .clicked()
                    {
                        send_encoder = true;
                    }
                    if ui.button(tr(lang, "Cancelar")).clicked() {
                        cancel_btn = true;
                    }
                });
            });

        if let Some(dir) = open_dest_folder {
            if let Err(e) = crate::crash_report::open_folder(&dir) {
                self.set_status(e);
            }
        }
        if cancel_btn {
            open = false;
        }
        if send_encoder {
            self.send_timeline_to_encoder();
            open = false;
        }

        if save_tmpl {
            self.save_render_template();
        }
        if let Some(id) = delete_tmpl {
            self.dlg.render_custom.retain(|c| c.id() != id);
            if let Err(e) = crate::render_templates::save(&self.dlg.render_custom) {
                self.set_status(tr_args(
                    lang,
                    "Erro ao salvar modelos: {err}",
                    &[("err", &e)],
                ));
            } else if let Some(r) = self.dlg.render.as_mut() {
                r.template_id.clear();
            }
        }
        if let Some(fav_id) = toggle_fav {
            if let Some(pos) = self
                .prefs
                .render_favorites
                .iter()
                .position(|x| x == &fav_id)
            {
                self.prefs.render_favorites.remove(pos);
            } else {
                self.prefs.render_favorites.push(fav_id);
            }
            if let Err(e) = self.prefs.save() {
                let err_s = e.to_string();
                self.set_status(tr_args(
                    lang,
                    "Aviso ao salvar favoritos de renderização: {err}",
                    &[("err", &err_s)],
                ));
            }
        }
        self.dlg.render_use_loop = use_loop && has_loop;
        if start {
            let Some(r) = self.dlg.render.as_ref() else {
                return;
            };
            let (a, b) = match (self.dlg.render_use_loop, loop_r) {
                (true, Some(lr)) => lr,
                _ => (Ticks::ZERO, dur),
            };
            if b - a <= Ticks::ZERO {
                self.set_status(tr(lang, "Nada para renderizar (projeto vazio)"));
            } else if self.render_job.is_some() {
                self.set_status(tr(lang, "Já existe uma renderização em andamento"));
            } else {
                let settings = RenderSettings {
                    format: r.format,
                    path: PathBuf::from(&r.path),
                    width: r.width,
                    height: r.height,
                    start: a,
                    end: b,
                    jpeg_quality: r.quality,
                    include_audio: r.include_audio,
                    wav_bits: r.wav_bits,
                    video_bitrate_kbps: r.video_bitrate_kbps,
                    audio_bitrate_kbps: r.audio_bitrate_kbps,
                    rate_control: r.rate_control,
                    video_max_bitrate_kbps: r.video_max_bitrate_kbps,
                    video_quality: r.video_quality,
                    stretch_to_fill: r.stretch_to_fill,
                    use_output_rotation: r.use_output_rotation,
                    loudness_log: r.loudness_log,
                    fps: r.fps,
                };
                if let Some(dir) = settings.path.parent().filter(|d| !d.as_os_str().is_empty()) {
                    self.prefs.push_render_recent_folder(&dir.to_string_lossy());
                    let _ = self.prefs.save();
                }
                self.project.sort_events();
                let progress = crate::render::spawn(
                    self.project.clone(),
                    self.media.clone(),
                    settings.clone(),
                );
                self.render_job = Some(RenderJob { progress, settings });
                self.extension_event(neoveg_scripting::ExtensionEvent::RenderStarted);
                open = false;
            }
        }
        if !open {
            self.dlg.render = None;
        }
    }

    fn render_progress_window(&mut self, ctx: &egui::Context) {
        let lang = self.lang();
        let Some(job) = &self.render_job else {
            self.dlg.render_speed = RenderSpeed::default();
            return;
        };
        let p = &job.progress;
        let frac = p.fraction();
        let started = p
            .started
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .unwrap_or_else(std::time::Instant::now);
        let el = started.elapsed().as_secs_f64();
        let done_n = p.done.load(std::sync::atomic::Ordering::Relaxed);
        let out_path = job.settings.path.clone();
        let video = !job.settings.format.is_audio_only();
        let written = std::fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0);
        let est = render_estimates(frac, el, written);
        let cur_fps = self
            .dlg
            .render_speed
            .sample(std::time::Instant::now(), done_n);
        let avg_fps = if el > 0.05 { done_n as f64 / el } else { 0.0 };
        let free = out_path
            .parent()
            .and_then(neoveg_engine::media::free_disk_bytes);
        let human = neoveg_engine::media::format_bytes_human;
        let pct_s = format!("{:.0}", (frac * 100.0).clamp(0.0, 100.0));
        let mut cancel = false;
        let theme = self.theme.clone();
        let mut open_folder = self.dlg.render_open_folder_when_done;
        let mut close_when_done = self.dlg.render_close_when_done;
        let mut shutdown_when_done = self.dlg.render_shutdown_when_done;
        crate::dialog_window::DialogWindow::new(tr_args(
            lang,
            "Renderizando: {pct}%",
            &[("pct", &pct_s)],
        ))
        .id(egui::Id::new("render_prog_win"))
        .collapsible(true)
        .resizable(false)
        .show(ctx, |ui| {
            ui.set_width(380.0);
            ui.horizontal(|ui| {
                crate::splash::spinner_inline(ui, 20.0, el, &theme);
                ui.add(egui::Label::new(out_path.display().to_string()).truncate());
            });
            ui.add(egui::ProgressBar::new(frac).desired_width(380.0));
            let muted = theme.text_muted;
            egui::Grid::new("render_prog_head")
                .num_columns(2)
                .spacing([24.0, 2.0])
                .show(ui, |ui| {
                    let total_s = est
                        .final_bytes
                        .map(human)
                        .unwrap_or_else(|| "—".to_string());
                    ui.label(
                        egui::RichText::new(tr_args(
                            lang,
                            "{pct}% de {size}",
                            &[("pct", &pct_s), ("size", &total_s)],
                        ))
                        .color(muted),
                    );
                    let rem_s = est
                        .remaining_secs
                        .map(fmt_clock)
                        .unwrap_or_else(|| "—".to_string());
                    ui.label(
                        egui::RichText::new(tr_args(lang, "Restante: {t}", &[("t", &rem_s)]))
                            .color(muted),
                    );
                    ui.end_row();
                    let w_s = human(written);
                    ui.label(
                        egui::RichText::new(tr_args(
                            lang,
                            "Renderizado: {size}",
                            &[("size", &w_s)],
                        ))
                        .color(muted),
                    );
                    let el_s = fmt_clock(el);
                    ui.label(
                        egui::RichText::new(tr_args(lang, "Decorrido: {t}", &[("t", &el_s)]))
                            .color(muted),
                    );
                    ui.end_row();
                });
            ui.add_space(4.0);
            egui::CollapsingHeader::new(tr(lang, "Propriedades estimadas"))
                .id_salt("render_prog_est")
                .default_open(true)
                .show(ui, |ui| {
                    egui::Grid::new("render_prog_est_grid")
                        .num_columns(2)
                        .spacing([24.0, 2.0])
                        .show(ui, |ui| {
                            ui.label(tr(lang, "Espaço livre em disco:"));
                            ui.label(free.map(human).unwrap_or_else(|| "—".to_string()));
                            ui.end_row();
                            ui.label(tr(lang, "Duração da renderização:"));
                            ui.label(
                                est.total_secs
                                    .map(fmt_clock)
                                    .unwrap_or_else(|| "—".to_string()),
                            );
                            ui.end_row();
                            ui.label(tr(lang, "Horário de término:"));
                            ui.label(
                                est.remaining_secs
                                    .and_then(neoveg_common::util::local_time_after_secs)
                                    .unwrap_or_else(|| "—".to_string()),
                            );
                            ui.end_row();
                        });
                });
            if video {
                egui::CollapsingHeader::new(tr(lang, "Desempenho"))
                    .id_salt("render_prog_perf")
                    .default_open(true)
                    .show(ui, |ui| {
                        egui::Grid::new("render_prog_perf_grid")
                            .num_columns(2)
                            .spacing([24.0, 2.0])
                            .show(ui, |ui| {
                                ui.label(tr(lang, "Velocidade média:"));
                                ui.label(format!("{avg_fps:.2} fps"));
                                ui.end_row();
                                ui.label(tr(lang, "Velocidade atual:"));
                                ui.label(format!("{cur_fps:.2} fps"));
                                ui.end_row();
                            });
                    });
            }
            egui::CollapsingHeader::new(tr(lang, "Opções"))
                .id_salt("render_prog_opts")
                .default_open(true)
                .show(ui, |ui| {
                    ui.checkbox(
                        &mut open_folder,
                        tr(lang, "Abrir a pasta ao terminar a renderização"),
                    );
                    ui.checkbox(
                        &mut close_when_done,
                        tr(lang, "Fechar esta janela ao terminar a renderização"),
                    );
                    ui.checkbox(
                        &mut shutdown_when_done,
                        tr(lang, "Desligar o computador ao terminar a renderização"),
                    )
                    .on_hover_text(tr(
                        lang,
                        "Grava a cópia de recuperação do projeto e desliga 60 s depois de terminar, se a renderização der certo.",
                    ));
                });
            ui.add_space(4.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(tr(lang, "Cancelar")).clicked() {
                    cancel = true;
                }
                let _ = ui.add_enabled(false, egui::Button::new(tr(lang, "Abrir")));
                let _ = ui.add_enabled(false, egui::Button::new(tr(lang, "Abrir pasta")));
            });
        });
        self.dlg.render_open_folder_when_done = open_folder;
        self.dlg.render_close_when_done = close_when_done;
        self.dlg.render_shutdown_when_done = shutdown_when_done;
        if cancel {
            p.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(33));
    }

    fn misc_windows(&mut self, ctx: &egui::Context) {
        let lang = self.lang();
        if let Some(msg) = self.dlg.render_done.clone() {
            let mut close = false;
            // o fechar da janela é o mesmo que OK
            let mut keep = true;
            let done_path = self.dlg.render_done_path.clone();
            let mut open_err: Option<String> = None;
            crate::dialog_window::DialogWindow::new(tr(lang, "Renderização"))
                .id(egui::Id::new("render_done_win"))
                .open(&mut keep)
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label(msg);
                    ui.horizontal(|ui| {
                        if let Some(path) = &done_path {
                            if ui.button(tr(lang, "Abrir pasta")).clicked() {
                                if let Some(dir) = path.parent() {
                                    open_err = crate::crash_report::open_folder(dir).err();
                                }
                            }
                            if ui.button(tr(lang, "Abrir")).clicked() {
                                open_err = crate::crash_report::open_folder(path).err();
                            }
                        }
                        if ui.button(tr(lang, "OK")).clicked() {
                            close = true;
                        }
                    });
                });
            if let Some(e) = open_err {
                self.set_status(e);
            }
            if close || !keep {
                self.dlg.render_done = None;
                self.dlg.render_done_path = None;
            }
        }
        if self.dlg.goto_open {
            let mut open = true;
            let mut go = None;
            crate::dialog_window::DialogWindow::new(tr(lang, "Ir para"))
                .id(egui::Id::new("goto_win"))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label(tr(
                        lang,
                        "Tempo (hh:mm:ss;ff, segundos ou Nf para quadros):",
                    ));
                    let r = ui.text_edit_singleline(&mut self.dlg.goto_text);
                    r.request_focus();
                    if ui.button(tr(lang, "Ir")).clicked()
                        || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                    {
                        let s = &self.project.settings;
                        go = parse_time(
                            &self.dlg.goto_text,
                            s.fps,
                            s.sample_rate,
                            s.effective_time_format(self.opts.time_format),
                        );
                    }
                });
            if let Some(t) = go {
                self.set_cursor(t);
                self.tl.center_on(t);
                open = false;
            }
            self.dlg.goto_open = open;
        }
        if self.dlg.shortcuts {
            self.shortcuts_window(ctx);
        }
        if self.dlg.prefs_open {
            self.prefs_window(ctx);
        }
        if self.dlg.edit_layout_open {
            self.edit_layout_window(ctx);
        }
        if self.dlg.save_layout_open {
            self.save_layout_window(ctx);
        }
        if self.dlg.about {
            let mut open = true;
            crate::dialog_window::DialogWindow::new(tr(lang, "Sobre o Neoveg"))
                .id(egui::Id::new("about_win"))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.heading("Neoveg");
                    ui.label(tr_args(
                        lang,
                        "Versão {ver}",
                        &[("ver", &env!("CARGO_PKG_VERSION"))],
                    ));
                    ui.label(tr(
                        lang,
                        "Editor de vídeo não-linear escrito em Rust puro (eframe + wgpu, cpal, claxon, lewton, puremp3, fundsp, rubato, netcorehost, image).",
                    ));
                    ui.label(tr(
                        lang,
                        "Fluxo de trabalho e atalhos baseados na semântica do VEGAS Pro.",
                    ));
                    ui.separator();
                    ui.label(
                        egui::RichText::new(tr(
                            lang,
                            "Formatos de vídeo: AVI (MJPEG/RGB), Y4M, GIF, sequências de imagens e MP4/MOV/MKV/WMV no Windows via Media Foundation. Áudio: WAV/AIFF, FLAC, Ogg Vorbis, MP3 e M4A/AAC (via Media Foundation no Windows).",
                        ))
                        .small(),
                    );
                });
            self.dlg.about = open;
        }
    }

    fn shortcuts_window(&mut self, ctx: &egui::Context) {
        let lang = self.lang();
        if let Some(cmd_id) = self.dlg.capturing_shortcut {
            if let Some(captured) = capture_shortcut(ctx) {
                self.dlg.capturing_shortcut = None;
                if let Some(sc) = captured {
                    let formatted = sc.format_canonical();
                    let disp = sc.format_in(lang);
                    self.prefs
                        .shortcuts
                        .insert(cmd_id.to_string(), Some(formatted));
                    if let Err(e) = self.prefs.save() {
                        let err_s = e.to_string();
                        self.set_status(tr_args(
                            lang,
                            "Aviso ao salvar atalho: {err}",
                            &[("err", &err_s)],
                        ));
                    } else {
                        self.set_status(tr_args(
                            lang,
                            "Atalho '{id}' definido para {sc}",
                            &[("id", &cmd_id), ("sc", &disp)],
                        ));
                    }
                }
            }
        }
        let mut open = true;
        crate::dialog_window::DialogWindow::new(tr(lang, "Atalhos de teclado"))
            .id(egui::Id::new("shortcuts_win"))
            .open(&mut open)
            .default_width(720.0)
            .min_width(640.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(tr(lang, "Filtrar:"));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.dlg.shortcut_filter)
                            .hint_text(tr(lang, "comando, menu ou tecla..."))
                            .desired_width(240.0),
                    );
                    if ui.button(tr(lang, "Restaurar padrões")).clicked() {
                        self.prefs.shortcuts.clear();
                        self.dlg.capturing_shortcut = None;
                        let _ = self.prefs.save();
                        self.set_status(tr(lang, "Atalhos restaurados para os padrões."));
                    }
                });
                if let Some(cap) = self.dlg.capturing_shortcut {
                    ui.colored_label(
                        self.theme.accent,
                        tr_args(
                            lang,
                            "Pressione a nova combinação para '{id}' (Esc para cancelar)...",
                            &[("id", &cap)],
                        ),
                    );
                }
                ui.separator();
                let filter = self.dlg.shortcut_filter.trim().to_lowercase();
                egui::ScrollArea::both().max_height(400.0).show(ui, |ui| {
                    egui::Grid::new("sc_dyn")
                        .striped(true)
                        .num_columns(4)
                        .show(ui, |ui| {
                            ui.label(egui::RichText::new(tr(lang, "Menu / Comando")).strong());
                            ui.label(egui::RichText::new(tr(lang, "Atalho ativo")).strong());
                            ui.label("");
                            ui.label("");
                            ui.end_row();
                            for cmd in COMMANDS {
                                let sc_text = resolved_shortcut(cmd, &self.prefs.shortcuts)
                                    .map(|s| s.format_in(lang))
                                    .unwrap_or_else(|| "-".into());
                                let menu_l = cmd.menu_path_in(lang);
                                let lbl_l = cmd.label_in(lang);
                                if !filter.is_empty() {
                                    let m_loc = menu_l.to_lowercase();
                                    let l_loc = lbl_l.to_lowercase();
                                    let m = cmd.menu_path.to_lowercase();
                                    let l = cmd.label.to_lowercase();
                                    let id_l = cmd.id.to_lowercase();
                                    let s = sc_text.to_lowercase();
                                    if !m_loc.contains(&filter)
                                        && !l_loc.contains(&filter)
                                        && !m.contains(&filter)
                                        && !l.contains(&filter)
                                        && !id_l.contains(&filter)
                                        && !s.contains(&filter)
                                    {
                                        continue;
                                    }
                                }
                                ui.label(&menu_l)
                                    .on_hover_text(format!("{} ({})", lbl_l, cmd.id));
                                ui.label(egui::RichText::new(sc_text).monospace());
                                let waiting = self.dlg.capturing_shortcut == Some(cmd.id);
                                if ui
                                    .small_button(if waiting {
                                        tr(lang, "Aguardando...")
                                    } else {
                                        tr(lang, "Gravar")
                                    })
                                    .clicked()
                                {
                                    self.dlg.capturing_shortcut = Some(cmd.id);
                                }
                                if ui.small_button(tr(lang, "Limpar")).clicked() {
                                    self.dlg.capturing_shortcut = None;
                                    self.prefs.shortcuts.insert(cmd.id.to_string(), None);
                                    let _ = self.prefs.save();
                                }
                                ui.end_row();
                            }
                        });
                    ui.separator();
                    ui.label(
                        egui::RichText::new(tr(lang, "Gestos de mouse na timeline:")).strong(),
                    );
                    egui::Grid::new("sc_mouse")
                        .striped(true)
                        .num_columns(2)
                        .show(ui, |ui| {
                            for (k, d) in MOUSE_HINTS {
                                ui.label(egui::RichText::new(tr(lang, k)).monospace());
                                ui.label(tr(lang, d));
                                ui.end_row();
                            }
                        });
                });
            });
        if !open {
            self.dlg.capturing_shortcut = None;
        }
        self.dlg.shortcuts = open;
    }

    fn prefs_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.dlg.prefs_draft.take() else {
            self.dlg.prefs_open = false;
            return;
        };
        let lang = self.lang();
        let mut open = true;
        let mut apply_and_keep = false;
        let mut save_and_close = false;
        let mut cancel_close = false;
        let mut reset_defaults = false;
        let mut clear_cache_now = false;
        let mut clear_recents_now = false;
        let mut open_shortcuts = false;
        let mut apply_defaults_to_session = false;
        let mut live_layout_preview = false;

        let screen = ctx.screen_rect().size();
        let max_w = if screen.x.is_finite() {
            (screen.x - 36.0).clamp(300.0, 960.0)
        } else {
            780.0
        };
        let max_h = if screen.y.is_finite() {
            (screen.y - 40.0).clamp(240.0, 680.0)
        } else {
            540.0
        };
        let def_w = 780.0_f32.min(max_w);
        let def_h = 520.0_f32.min(max_h);
        let footer_wrap_extra = if def_w < 460.0 { 28.0 } else { 0.0 };
        let body_h = (def_h - 76.0 - footer_wrap_extra).max(110.0);

        self.dlg
            .prefs_orig_metrics
            .get_or_insert((self.dock_height, self.preview_ratio));
        let rec_workers = recommended_worker_threads();
        let active_sr = self.project.settings.sample_rate;
        let audio_device = self.audio.device_name.clone();
        let audio_sr = self.audio.sr;
        let audio_error = self.audio.error.clone();
        let render_favs_count = self.prefs.render_favorites.len();
        let pref_path_text = Preferences::file_path().display().to_string();
        let layout_dir_text = Preferences::layouts_dir().display().to_string();
        let theme = self.theme.clone();
        let sel_bg = theme.selection_bg;
        let sel_fg = crate::theme::contrast_on(sel_bg);
        let mut live_theme: Option<ThemeId> = None;
        let mut live_language: Option<Language> = None;

        let mut win = crate::dialog_window::DialogWindow::new(tr(lang, "Preferências"))
            .id(egui::Id::new("prefs_win"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .constrain_to(ctx.screen_rect())
            .default_size([def_w, def_h])
            .max_size([max_w, max_h]);
        if screen.x.is_finite() && screen.y.is_finite() {
            win = win.default_pos([
                ((screen.x - def_w) * 0.5).max(8.0),
                ((screen.y - def_h) * 0.5).max(8.0),
            ]);
        }
        win.show(ctx, |ui| {
            // Lista lateral de categorias à esquerda (estilo Premiere Pro) e
            // conteúdo da categoria selecionada à direita.
            let avail_w = ui.available_width().max(260.0);
            let footer_h = if avail_w < 440.0 { 66.0 } else { 38.0 };
            // altura real da janela (a padrão só vale na primeira abertura):
            // com a janela maior, os dois painéis acompanham sem deixar faixa vazia embaixo
            let body_h = prefs_body_height(ui.available_height(), footer_h, body_h);
            let sidebar_w = prefs_sidebar_width(avail_w);
            let gap = 8.0_f32;
            let right_outer_w = (avail_w - sidebar_w - gap).max(140.0);
            let left_inner_w = (sidebar_w - 2.0).max(96.0);
            let right_inner_w = (right_outer_w - 12.0).max(128.0);
            let left_scroll_h = (body_h - 8.0).max(90.0);
            let right_scroll_h = (body_h - 12.0).max(90.0);

            ui.allocate_ui_with_layout(
                vec2(avail_w, body_h),
                egui::Layout::left_to_right(egui::Align::Min),
                |ui| {
                    ui.spacing_mut().item_spacing.x = gap;

                    // Coluna esquerda: lista vertical de categorias em moldura própria.
                    ui.allocate_ui_with_layout(
                        vec2(sidebar_w, body_h),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            egui::Frame::NONE
                                .fill(theme.panel_fill)
                                .stroke(Stroke::new(1.0_f32, theme.border))
                                .corner_radius(2.0)
                                .inner_margin(egui::Margin::symmetric(1, 4))
                                .show(ui, |ui| {
                                    ui.set_width(left_inner_w);
                                    ui.set_min_height(left_scroll_h);
                                    ui.set_max_height(left_scroll_h);
                                    egui::ScrollArea::vertical()
                                        .id_salt("prefs_sidebar_scroll")
                                        .max_height(left_scroll_h)
                                        .auto_shrink([false, false])
                                        .show(ui, |ui| {
                                            ui.spacing_mut().item_spacing.y = 1.0;
                                            let row_w = ui.available_width().max(80.0);
                                            let row_h = 24.0_f32;
                                            let font_id = egui::TextStyle::Body.resolve(ui.style());
                                            for cat in PrefsCategory::ALL {
                                                let selected = self.dlg.prefs_tab == cat;
                                                let label = cat.label_in(lang);
                                                let (rect, resp) = ui.allocate_exact_size(
                                                    vec2(row_w, row_h),
                                                    Sense::click(),
                                                );
                                                resp.widget_info(|| {
                                                    egui::WidgetInfo::selected(
                                                        egui::WidgetType::SelectableLabel,
                                                        true,
                                                        selected,
                                                        label,
                                                    )
                                                });
                                                let hovered = resp.hovered();
                                                let fg = if selected {
                                                    sel_fg
                                                } else {
                                                    theme.text_primary
                                                };
                                                let mut elided = false;
                                                if ui.is_rect_visible(rect) {
                                                    let p = ui.painter();
                                                    if selected {
                                                        p.rect_filled(rect, 0.0, sel_bg);
                                                        if theme.high_contrast {
                                                            p.rect_stroke(
                                                                rect,
                                                                0.0,
                                                                Stroke::new(1.0_f32, theme.accent),
                                                                egui::StrokeKind::Inside,
                                                            );
                                                        }
                                                    } else if hovered {
                                                        p.rect_filled(
                                                            rect,
                                                            0.0,
                                                            theme.widget_hover_bg,
                                                        );
                                                    }
                                                    let max_text_w =
                                                        (rect.width() - 16.0).max(24.0);
                                                    let mut job =
                                                        egui::text::LayoutJob::single_section(
                                                            label.to_string(),
                                                            egui::TextFormat::simple(
                                                                font_id.clone(),
                                                                fg,
                                                            ),
                                                        );
                                                    job.wrap =
                                                        egui::text::TextWrapping::truncate_at_width(
                                                            max_text_w,
                                                        );
                                                    let galley = ui.fonts(|f| f.layout_job(job));
                                                    elided = galley.elided;
                                                    let ty =
                                                        rect.center().y - galley.size().y * 0.5;
                                                    p.galley(
                                                        pos2(rect.left() + 10.0, ty),
                                                        galley,
                                                        fg,
                                                    );
                                                }
                                                if elided {
                                                    let _ = resp.clone().on_hover_text(label);
                                                }
                                                if resp.clicked() {
                                                    self.dlg.prefs_tab = cat;
                                                }
                                            }
                                        });
                                });
                        },
                    );

                    // Coluna direita: painel da categoria ativa com rolagem própria.
                    ui.allocate_ui_with_layout(
                        vec2(right_outer_w, body_h),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            egui::Frame::NONE
                                .fill(theme.window_fill)
                                .stroke(Stroke::new(1.0_f32, theme.border))
                                .corner_radius(2.0)
                                .inner_margin(egui::Margin::same(6))
                                .show(ui, |ui| {
                                    ui.set_width(right_inner_w);
                                    ui.set_min_height(right_scroll_h);
                                    ui.set_max_height(right_scroll_h);
                                    egui::ScrollArea::vertical()
                                        .id_salt(("prefs_body_scroll", self.dlg.prefs_tab as u8))
                                        .max_height(right_scroll_h)
                                        .auto_shrink([false, false])
                                        .show(ui, |ui| {
                                            ui.style_mut().wrap_mode =
                                                Some(egui::TextWrapMode::Wrap);
                                            let form_w = (right_inner_w - 16.0).max(120.0);
                                            ui.set_min_width(form_w);
                                            ui.set_max_width(form_w);
                                            let ctx_refs = PrefsFormContext {
                                                lang,
                                                theme: &theme,
                                                tab: self.dlg.prefs_tab,
                                                rec_workers,
                                                active_sr,
                                                audio_device: &audio_device,
                                                audio_sr,
                                                audio_error: audio_error.as_deref(),
                                                render_favs_count,
                                                pref_path: &pref_path_text,
                                                layout_dir: &layout_dir_text,
                                                label_w: if form_w >= 390.0 {
                                                    (form_w * 0.34).clamp(130.0, 185.0)
                                                } else {
                                                    0.0
                                                },
                                            };
                                            render_prefs_category(
                                                ui,
                                                &ctx_refs,
                                                &mut draft,
                                                &mut PrefsActions {
                                                    live_theme: &mut live_theme,
                                                    live_language: &mut live_language,
                                                    live_layout_preview: &mut live_layout_preview,
                                                    clear_cache_now: &mut clear_cache_now,
                                                    clear_recents_now: &mut clear_recents_now,
                                                    open_shortcuts: &mut open_shortcuts,
                                                    apply_defaults_to_session:
                                                        &mut apply_defaults_to_session,
                                                },
                                            );
                                        });
                                });
                        },
                    );
                },
            );

            ui.separator();
            ui.horizontal(|ui| {
                if ui
                    .button(tr(lang, "Restaurar padrões"))
                    .on_hover_text(tr(
                        lang,
                        "Repõe as preferências padrão (preserva projetos recentes e favoritos)",
                    ))
                    .clicked()
                {
                    reset_defaults = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(4.0);
                    if ui.button(tr(lang, "Cancelar")).clicked() {
                        cancel_close = true;
                    }
                    if ui.button(tr(lang, "Aplicar")).clicked() {
                        apply_and_keep = true;
                    }
                    if ui.button(tr(lang, "OK")).clicked() {
                        save_and_close = true;
                    }
                });
            });
        });

        if let Some(tid) = live_theme {
            self.preview_theme_overrides(ctx, tid, &draft.theme_overrides);
        }
        if let Some(new_lang) = live_language {
            self.apply_language(Some(ctx), new_lang, false);
        }
        if live_layout_preview {
            self.apply_edit_layout(Some(ctx), draft.edit_layout.clone(), true, false);
        }

        if reset_defaults {
            let keep_recents = draft.recent_projects.clone();
            let keep_favs = draft.render_favorites.clone();
            draft = Preferences {
                recent_projects: keep_recents,
                render_favorites: keep_favs,
                ..Default::default()
            };
            let tid = ThemeId::from_pref(&draft.theme);
            self.set_theme(ctx, tid, false);
            let def_lang = draft.lang();
            self.apply_language(Some(ctx), def_lang, false);
            self.apply_edit_layout(Some(ctx), draft.edit_layout.clone(), true, false);
            self.set_status(tr(
                def_lang,
                "Rascunho restaurado para as preferências padrão.",
            ));
        }

        if clear_cache_now {
            self.media.clear_frame_caches();
            self.thumbs.clear();
            self.project_media.clear_thumbs();
            self.set_status(tr(self.lang(), "Cache de quadros e miniaturas liberado."));
        }

        if clear_recents_now {
            let cur_lang = self.lang();
            draft.clear_recent_projects();
            self.prefs.clear_recent_projects();
            if let Err(e) = self.prefs.save() {
                let err_s = e.to_string();
                self.set_status(tr_args(
                    cur_lang,
                    "Aviso ao limpar projetos recentes: {err}",
                    &[("err", &err_s)],
                ));
            } else {
                self.set_status(tr(cur_lang, "Histórico de projetos recentes limpo."));
            }
        }

        if open_shortcuts {
            self.dlg.shortcuts = true;
        }

        if cancel_close || (!open && !save_and_close) {
            if let Some((orig_theme, orig_layout, orig_lang)) = self.dlg.prefs_orig.take() {
                let tid = ThemeId::from_pref(&orig_theme);
                self.set_theme(ctx, tid, false);
                let olang = Language::from_pref(&orig_lang);
                self.apply_language(Some(ctx), olang, false);
                self.apply_edit_layout(Some(ctx), orig_layout, false, false);
            }
            if let Some((orig_dock_h, orig_prev_r)) = self.dlg.prefs_orig_metrics.take() {
                self.dock_height = orig_dock_h;
                self.preview_ratio = orig_prev_r;
            }
            self.dlg.prefs_open = false;
            self.dlg.prefs_draft = None;
            return;
        }

        if apply_defaults_to_session {
            apply_pref_defaults(&mut self.session.opts, &draft);
            self.set_status(tr(self.lang(), "Opções padrão aplicadas à sessão aberta."));
        }

        if apply_and_keep || save_and_close {
            draft.sanitize();
            self.apply_saved_prefs(ctx, &draft);
            let cur_lang = self.lang();
            if save_and_close {
                self.dlg.prefs_orig = None;
                self.dlg.prefs_orig_metrics = None;
                self.dlg.prefs_open = false;
                self.dlg.prefs_draft = None;
                self.set_status(tr(cur_lang, "Preferências salvas."));
            } else {
                self.dlg.prefs_orig = Some((
                    draft.theme.clone(),
                    draft.edit_layout.clone(),
                    draft.language.clone(),
                ));
                self.dlg.prefs_orig_metrics = Some((self.dock_height, self.preview_ratio));
                self.dlg.prefs_draft = Some(draft);
                self.set_status(tr(cur_lang, "Preferências aplicadas."));
            }
        } else {
            self.dlg.prefs_draft = Some(draft);
        }
    }

    fn apply_saved_prefs(&mut self, ctx: &egui::Context, draft: &Preferences) {
        let prev = self.prefs.clone();
        if draft.audio_device.preferred_device != prev.audio_device.preferred_device {
            self.stop(true);
            self.audio.reopen(&draft.audio_device.preferred_device);
            if let Some(e) = self.audio.error.clone() {
                self.set_status(e);
            }
        }
        self.media
            .configure_limits(draft.frame_cache_cap, draft.ram_preview_mb);
        neoveg_engine::media::set_hardware_accel(
            draft.file_io.hardware_accel_decode,
            draft.file_io.hardware_accel_encode,
        );
        neoveg_engine::engine::gpu::set_gpu_compositing_enabled(draft.file_io.gpu_compositing);

        let opts = &mut self.session.opts;
        if draft.default_snapping != prev.default_snapping {
            opts.snapping = draft.default_snapping;
        }
        if draft.default_auto_crossfades != prev.default_auto_crossfades {
            opts.auto_crossfades = draft.default_auto_crossfades;
        }
        opts.cut_to_overlap_ticks =
            Ticks::from_secs_f64_clamped(f64::from(draft.cut_to_overlap_secs.clamp(0.05, 30.0)));
        opts.cut_to_overlap_align = draft.cut_to_overlap_align;
        opts.auto_overlap_multiple_media = draft.auto_overlap_multiple_media;
        opts.default_audio_crossfade_curve = draft.default_audio_crossfade_curve;
        opts.default_video_crossfade_curve = draft.default_video_crossfade_curve;
        if draft.default_quantize != prev.default_quantize {
            opts.quantize = draft.default_quantize;
        }
        if draft.default_show_waveforms != prev.default_show_waveforms {
            opts.show_waveforms = draft.default_show_waveforms;
        }
        if draft.default_show_thumbs != prev.default_show_thumbs {
            opts.show_thumbs = draft.default_show_thumbs;
        }
        if draft.default_show_envelopes != prev.default_show_envelopes {
            opts.show_envelopes = draft.default_show_envelopes;
        }
        if draft.default_loop_playback != prev.default_loop_playback {
            opts.loop_playback = draft.default_loop_playback;
        }
        if draft.default_preview_quality != prev.default_preview_quality {
            opts.preview_quality = draft.default_preview_quality;
        }
        if draft.default_time_format != prev.default_time_format {
            opts.time_format = draft.default_time_format;
        }

        let next_theme = ThemeId::from_pref(&draft.theme);
        if draft.edit_layout != prev.edit_layout {
            let layout_type_changed = draft.edit_layout.layout_type != prev.edit_layout.layout_type;
            self.apply_edit_layout(
                Some(ctx),
                draft.edit_layout.clone(),
                layout_type_changed,
                false,
            );
        }
        if next_theme != self.theme_id || draft.theme_overrides != prev.theme_overrides {
            self.preview_theme_overrides(ctx, next_theme, &draft.theme_overrides);
        }

        let next_lang = draft.lang();
        self.apply_language(Some(ctx), next_lang, false);
        if draft.system_ui_font != prev.system_ui_font {
            crate::fonts::configure_fonts(ctx, draft.system_ui_font && !cfg!(test));
        }

        let mut next = draft.clone();
        next.recent_projects = prev.recent_projects;
        next.render_favorites = prev.render_favorites;
        next.sanitize();
        self.prefs = next;
        if let Err(e) = self.prefs.save() {
            let err_s = e.to_string();
            self.set_status(tr_args(
                next_lang,
                "Aviso ao salvar preferências: {err}",
                &[("err", &err_s)],
            ));
        }
    }

    fn edit_layout_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.dlg.edit_layout_draft.take() else {
            self.dlg.edit_layout_open = false;
            return;
        };
        let lang = self.lang();
        let mut open = true;
        let mut apply_type_live: Option<LayoutType> = None;
        let mut live_tweak = false;
        let mut restore_default = false;
        let mut save_and_close = false;
        let mut apply_and_keep = false;
        let mut cancel_close = false;

        let screen = ctx.screen_rect().size();
        let max_w = if screen.x.is_finite() {
            (screen.x - 24.0).clamp(260.0, 760.0)
        } else {
            580.0
        };
        let max_h = if screen.y.is_finite() {
            (screen.y - 36.0).clamp(220.0, 620.0)
        } else {
            460.0
        };
        let def_w = 560.0_f32.min(max_w);
        let def_h = 460.0_f32.min(max_h);

        crate::dialog_window::DialogWindow::new(tr(lang, "Editar > Propriedades > Layout"))
            .id(egui::Id::new("edit_layout_win"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .constrain_to(ctx.screen_rect())
            .default_size([def_w, def_h])
            .max_size([max_w, max_h])
            .show(ctx, |ui| {
                let scroll_max_h = (ui.available_height() - 38.0).max(120.0);
                egui::ScrollArea::vertical()
                    .id_salt("edit_layout_scroll")
                    .max_height(scroll_max_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let avail_w = ui.available_width().max(220.0);
                        let wide = avail_w >= 460.0;
                        let mut render_types = |ui: &mut egui::Ui| {
                            ui.heading(tr(lang, "Tipos de layout"));
                            ui.add_space(4.0);
                            for lt in LayoutType::ALL {
                                let selected = draft.layout_type == lt;
                                if ui
                                    .radio(
                                        selected,
                                        egui::RichText::new(format!(
                                            "{}  ({})",
                                            lt.label_in(lang),
                                            lt.era_in(lang)
                                        ))
                                        .strong(),
                                    )
                                    .clicked()
                                    && !selected
                                {
                                    apply_type_live = Some(lt);
                                }
                            }
                            ui.add_space(6.0);
                            ui.label(
                                egui::RichText::new(draft.layout_type.description_in(lang))
                                    .small()
                                    .weak(),
                            );
                        };
                        if wide {
                            let left_w = (avail_w * 0.52).clamp(210.0, 290.0);
                            let schem_w = (avail_w - left_w - 22.0).clamp(170.0, 270.0);
                            ui.horizontal_top(|ui| {
                                ui.vertical(|ui| {
                                    ui.set_width(left_w);
                                    render_types(ui);
                                });
                                ui.separator();
                                ui.vertical(|ui| {
                                    ui.label(
                                        egui::RichText::new(tr(
                                            lang,
                                            "Pré-visualização da janela",
                                        ))
                                        .strong(),
                                    );
                                    ui.add_space(4.0);
                                    draw_layout_schematic(ui, lang, &draft, &self.theme, schem_w);
                                });
                            });
                        } else {
                            render_types(ui);
                            ui.add_space(6.0);
                            ui.label(
                                egui::RichText::new(tr(lang, "Pré-visualização da janela"))
                                    .strong(),
                            );
                            ui.add_space(4.0);
                            draw_layout_schematic(ui, lang, &draft, &self.theme, avail_w);
                        }

                        ui.separator();
                        ui.heading(tr(lang, "Opções da área de trabalho"));
                        live_tweak |= edit_layout_checkboxes(ui, lang, &mut draft, None);
                        if self.theme_id.is_high_contrast() {
                            ui.label(
                                egui::RichText::new(tr(
                                    lang,
                                    "Tema Alto Contraste AAA ativo: a paleta de acessibilidade é preservada ao alternar tipos de layout.",
                                ))
                                .small()
                                .color(self.theme.accent),
                            );
                        }
                    });

                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    if ui.button(tr(lang, "OK")).clicked() {
                        save_and_close = true;
                    }
                    if ui.button(tr(lang, "Aplicar")).clicked() {
                        apply_and_keep = true;
                    }
                    if ui.button(tr(lang, "Cancelar")).clicked() {
                        cancel_close = true;
                    }
                    if ui
                        .button(tr(lang, "Restaurar padrão do tipo"))
                        .on_hover_text(tr(
                            lang,
                            "Repõe a disposição clássica padrão do tipo selecionado",
                        ))
                        .clicked()
                    {
                        restore_default = true;
                    }
                });
            });

        if cancel_close || (!open && !save_and_close) {
            if let Some((orig_el, orig_theme, orig_dock_h, orig_prev_r)) =
                self.dlg.edit_layout_orig.take()
            {
                self.prefs.edit_layout = orig_el;
                self.dock_height = orig_dock_h;
                self.preview_ratio = orig_prev_r;
                self.dock_tree = crate::dock::build_dock_tree_with(
                    self.preview_ratio,
                    self.dock_tab,
                    self.prefs.edit_layout.preview_on_left,
                    self.prefs.edit_layout.master_bus_placement,
                );
                let tid = ThemeId::from_pref(&orig_theme);
                self.set_theme(ctx, tid, false);
            }
            self.dlg.edit_layout_open = false;
            self.dlg.edit_layout_draft = None;
            return;
        }

        if let Some(lt) = apply_type_live {
            draft.apply_type(lt);
            self.apply_edit_layout(Some(ctx), draft.clone(), true, false);
        } else if restore_default {
            draft.apply_type(draft.layout_type);
            self.apply_edit_layout(Some(ctx), draft.clone(), true, false);
        } else if live_tweak {
            self.apply_edit_layout(Some(ctx), draft.clone(), false, false);
        }

        if apply_and_keep || save_and_close {
            self.apply_edit_layout(Some(ctx), draft.clone(), false, true);
            if save_and_close {
                self.dlg.edit_layout_orig = None;
                self.dlg.edit_layout_open = false;
                self.dlg.edit_layout_draft = None;
                let lt_name = draft.layout_type.label_in(lang);
                let lt_era = draft.layout_type.era_in(lang);
                self.set_status(tr_args(
                    lang,
                    "Layout {name} ({era}) salvo.",
                    &[("name", &lt_name), ("era", &lt_era)],
                ));
            } else {
                self.dlg.edit_layout_orig = Some((
                    draft.clone(),
                    self.prefs.theme.clone(),
                    self.dock_height,
                    self.preview_ratio,
                ));
                self.dlg.edit_layout_draft = Some(draft);
                self.set_status(tr(lang, "Propriedades de layout aplicadas."));
            }
        } else {
            self.dlg.edit_layout_draft = Some(draft);
        }
    }

    fn save_layout_window(&mut self, ctx: &egui::Context) {
        let lang = self.lang();
        let mut open = true;
        let mut commit = false;
        crate::dialog_window::DialogWindow::new(tr(
            lang,
            "Salvar layout de janela (.neoveglayout)",
        ))
        .id(egui::Id::new("save_layout_win"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            ui.label(tr(lang, "Nome do layout:"));
            ui.text_edit_singleline(&mut self.dlg.save_layout_name);
            ui.horizontal(|ui| {
                if ui.button(tr(lang, "Salvar")).clicked() {
                    commit = true;
                }
                if ui.button(tr(lang, "Cancelar")).clicked() {
                    self.dlg.save_layout_open = false;
                }
            });
        });
        if commit {
            let name = self.dlg.save_layout_name.clone();
            self.save_named_layout(&name);
            open = false;
        }
        self.dlg.save_layout_open = open;
    }
}

fn capture_shortcut(ctx: &egui::Context) -> Option<Option<Shortcut>> {
    let mods = ctx.input(|i| i.modifiers);
    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        return Some(None);
    }
    const KEYS: &[(Key, ShortcutKey)] = &[
        (Key::A, ShortcutKey::A),
        (Key::B, ShortcutKey::B),
        (Key::C, ShortcutKey::C),
        (Key::D, ShortcutKey::D),
        (Key::E, ShortcutKey::E),
        (Key::F, ShortcutKey::F),
        (Key::G, ShortcutKey::G),
        (Key::H, ShortcutKey::H),
        (Key::I, ShortcutKey::I),
        (Key::J, ShortcutKey::J),
        (Key::K, ShortcutKey::K),
        (Key::L, ShortcutKey::L),
        (Key::M, ShortcutKey::M),
        (Key::N, ShortcutKey::N),
        (Key::O, ShortcutKey::O),
        (Key::P, ShortcutKey::P),
        (Key::Q, ShortcutKey::Q),
        (Key::R, ShortcutKey::R),
        (Key::S, ShortcutKey::S),
        (Key::T, ShortcutKey::T),
        (Key::U, ShortcutKey::U),
        (Key::V, ShortcutKey::V),
        (Key::W, ShortcutKey::W),
        (Key::X, ShortcutKey::X),
        (Key::Y, ShortcutKey::Y),
        (Key::Z, ShortcutKey::Z),
        (Key::Num0, ShortcutKey::Num0),
        (Key::Num1, ShortcutKey::Num1),
        (Key::Num2, ShortcutKey::Num2),
        (Key::Num3, ShortcutKey::Num3),
        (Key::Num4, ShortcutKey::Num4),
        (Key::Num5, ShortcutKey::Num5),
        (Key::Num6, ShortcutKey::Num6),
        (Key::Num7, ShortcutKey::Num7),
        (Key::Num8, ShortcutKey::Num8),
        (Key::Num9, ShortcutKey::Num9),
        (Key::Space, ShortcutKey::Space),
        (Key::Enter, ShortcutKey::Enter),
        (Key::Delete, ShortcutKey::Delete),
        (Key::F2, ShortcutKey::F2),
        (Key::F8, ShortcutKey::F8),
        (Key::F11, ShortcutKey::F11),
        (Key::Backtick, ShortcutKey::Backtick),
        (Key::ArrowLeft, ShortcutKey::ArrowLeft),
        (Key::ArrowRight, ShortcutKey::ArrowRight),
        (Key::ArrowUp, ShortcutKey::ArrowUp),
        (Key::ArrowDown, ShortcutKey::ArrowDown),
        (Key::Home, ShortcutKey::Home),
        (Key::End, ShortcutKey::End),
        (Key::OpenBracket, ShortcutKey::OpenBracket),
        (Key::CloseBracket, ShortcutKey::CloseBracket),
        (Key::Backslash, ShortcutKey::Backslash),
        (Key::Equals, ShortcutKey::Equals),
        (Key::Minus, ShortcutKey::Minus),
        (Key::Backspace, ShortcutKey::Backspace),
        (Key::PageUp, ShortcutKey::PageUp),
        (Key::PageDown, ShortcutKey::PageDown),
        (Key::F4, ShortcutKey::F4),
        (Key::F5, ShortcutKey::F5),
        (Key::F12, ShortcutKey::F12),
    ];
    for &(ek, sk) in KEYS {
        if ctx.input(|i| i.key_pressed(ek)) {
            return Some(Some(Shortcut {
                ctrl: mods.command,
                shift: mods.shift,
                alt: mods.alt,
                key: sk,
            }));
        }
    }
    None
}

const MOUSE_HINTS: &[(&str, &str)] = &[
    (
        "Roda / Shift+roda / Ctrl+roda",
        "Zoom / rolar horizontal / rolar vertical",
    ),
    ("Shift+arrastar", "Ignorar encaixe temporariamente"),
    ("Ctrl+arrastar evento", "Copiar evento"),
    (
        "Alt+arrastar evento",
        "Slip (mover a mídia dentro do evento)",
    ),
    ("Alt+arrastar borda", "Slip-trim"),
    (
        "Arrastar linha superior (áudio)",
        "Ajustar ganho do evento em dB",
    ),
    ("Duplo clique no envelope", "Adicionar ponto"),
    ("Botão do meio", "Mover a vista (pan)"),
];

fn draw_layout_schematic(
    ui: &mut egui::Ui,
    lang: Language,
    cfg: &EditLayoutPrefs,
    theme: &crate::theme::ThemeColors,
    max_width: f32,
) {
    let w = max_width.clamp(170.0, 270.0);
    let h = (w * 0.54).clamp(112.0, 146.0);
    let size = vec2(w, h);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 4.0, theme.extreme_bg);
    p.rect_stroke(
        rect,
        4.0,
        Stroke::new(1.0_f32, theme.border),
        StrokeKind::Outside,
    );

    let inner = rect.shrink(5.0);
    let mut top_y = inner.top();
    let mut bot_y = inner.bottom();
    let bar_h = (h * 0.10).clamp(11.0, 15.0);
    let tr_h = (h * 0.11).clamp(12.0, 16.0);
    let font_sz = (w / 27.0).clamp(8.0, 10.0);

    let box_labeled = |r: Rect, fill: Color32, stroke: Color32, text: &str| {
        p.rect_filled(r, 2.0, fill);
        p.rect_stroke(r, 2.0, Stroke::new(1.0_f32, stroke), StrokeKind::Inside);
        p.text(
            r.center(),
            egui::Align2::CENTER_CENTER,
            text,
            egui::FontId::proportional(font_sz),
            crate::theme::contrast_on(fill),
        );
    };

    // Menu + Toolbar no topo
    let menu_r = Rect::from_min_max(
        pos2(inner.left(), top_y),
        pos2(inner.right(), top_y + bar_h),
    );
    top_y += bar_h + 2.5;
    box_labeled(
        menu_r,
        theme.tl_header_bg,
        theme.border,
        tr(lang, "Menu / Toolbar"),
    );

    // Status no rodapé
    let status_r = Rect::from_min_max(
        pos2(inner.left(), bot_y - (bar_h - 1.5)),
        pos2(inner.right(), bot_y),
    );
    bot_y -= bar_h + 1.0;
    box_labeled(
        status_r,
        theme.tl_header_bg,
        theme.border,
        tr(lang, "Barra de estado"),
    );

    let transport_fill = theme.widget_bg;
    if cfg.transport_at_bottom {
        let tr_r = Rect::from_min_max(pos2(inner.left(), bot_y - tr_h), pos2(inner.right(), bot_y));
        bot_y -= tr_h + 2.5;
        box_labeled(
            tr_r,
            transport_fill,
            theme.accent,
            tr(lang, "Barra de transporte"),
        );
    }

    let dock_h = ((bot_y - top_y) * 0.44).clamp(24.0, 56.0);
    let (dock_r, tl_r, tr_r_opt) = if cfg.timeline_at_bottom {
        let dr = Rect::from_min_max(
            pos2(inner.left(), top_y),
            pos2(inner.right(), top_y + dock_h),
        );
        let mut tl_top = dr.bottom() + 2.5;
        let tr_mid = if !cfg.transport_at_bottom {
            let r = Rect::from_min_max(
                pos2(inner.left(), tl_top),
                pos2(inner.right(), tl_top + tr_h),
            );
            tl_top += tr_h + 2.5;
            Some(r)
        } else {
            None
        };
        let tl = Rect::from_min_max(pos2(inner.left(), tl_top), pos2(inner.right(), bot_y));
        (dr, tl, tr_mid)
    } else {
        let dr = Rect::from_min_max(
            pos2(inner.left(), bot_y - dock_h),
            pos2(inner.right(), bot_y),
        );
        let mut tl_bot = dr.top() - 2.5;
        let tr_mid = if !cfg.transport_at_bottom {
            let r = Rect::from_min_max(
                pos2(inner.left(), tl_bot - tr_h),
                pos2(inner.right(), tl_bot),
            );
            tl_bot -= tr_h + 2.5;
            Some(r)
        } else {
            None
        };
        let tl = Rect::from_min_max(pos2(inner.left(), top_y), pos2(inner.right(), tl_bot));
        (dr, tl, tr_mid)
    };

    if let Some(tr_r) = tr_r_opt {
        box_labeled(
            tr_r,
            transport_fill,
            theme.accent,
            tr(lang, "Barra de transporte"),
        );
    }

    // Timeline (track list + faixas)
    box_labeled(
        tl_r,
        theme.tl_lane_even,
        theme.border,
        tr(lang, "Timeline (Track View)"),
    );
    let split_x = tl_r.left() + tl_r.width() * 0.25;
    p.line_segment(
        [pos2(split_x, tl_r.top()), pos2(split_x, tl_r.bottom())],
        Stroke::new(1.0_f32, theme.border),
    );

    // Área acoplável (Painéis + Prévia + Master Bus opcional + barra de abas no topo/base)
    let master_w = if cfg.master_bus_docked {
        (dock_r.width() * 0.14).clamp(26.0, 38.0)
    } else {
        0.0
    };
    let main_dock_w =
        (dock_r.width() - if master_w > 0.0 { master_w + 2.0 } else { 0.0 }).max(40.0);
    let split = main_dock_w * if cfg.preview_on_left { 0.42 } else { 0.58 };
    let left_sub = Rect::from_min_max(
        dock_r.min,
        pos2(dock_r.left() + split - 2.0, dock_r.bottom()),
    );
    let right_sub = Rect::from_min_max(
        pos2(dock_r.left() + split + 1.0, dock_r.top()),
        pos2(dock_r.left() + main_dock_w, dock_r.bottom()),
    );
    let (tabs_sub, prev_sub) = if cfg.preview_on_left {
        (right_sub, left_sub)
    } else {
        (left_sub, right_sub)
    };
    box_labeled(
        tabs_sub,
        theme.panel_fill,
        theme.border,
        tr(lang, "Painéis"),
    );
    box_labeled(
        prev_sub,
        theme.tl_preview_bg,
        theme.accent,
        tr(lang, "Prévia"),
    );
    let strip_span = if master_w > 0.0 {
        let master_sub =
            Rect::from_min_max(pos2(dock_r.right() - master_w, dock_r.top()), dock_r.max);
        box_labeled(
            master_sub,
            theme.panel_fill,
            theme.border,
            tr(lang, "Master"),
        );
        dock_r
    } else {
        tabs_sub
    };
    let strip_r = if cfg.tabs_at_top {
        Rect::from_min_max(
            strip_span.min,
            pos2(strip_span.right(), strip_span.top() + 5.0),
        )
    } else {
        Rect::from_min_max(
            pos2(strip_span.left(), strip_span.bottom() - 5.0),
            strip_span.max,
        )
    };
    p.rect_filled(strip_r, 1.0, theme.accent);
}

fn edit_layout_checkboxes(
    ui: &mut egui::Ui,
    lang: Language,
    cfg: &mut EditLayoutPrefs,
    sync_theme: Option<&mut String>,
) -> bool {
    let mut changed = false;
    // a geração "Moderno" não tem timeline no topo: a opção fica travada
    let top_allowed = cfg.layout_type.allows_timeline_on_top();
    if !top_allowed && !cfg.timeline_at_bottom {
        cfg.timeline_at_bottom = true;
        changed = true;
    }
    changed |= ui
        .add_enabled(
            top_allowed,
            egui::Checkbox::new(
                &mut cfg.timeline_at_bottom,
                tr(
                    lang,
                    "Exibir timeline na parte inferior da janela principal (área acoplável no topo)",
                ),
            ),
        )
        .on_disabled_hover_text(tr(
            lang,
            "No layout Moderno a timeline fica sempre na parte inferior.",
        ))
        .changed();
    changed |= ui
        .checkbox(
            &mut cfg.tabs_at_top,
            tr(lang, "Posicionar abas no topo das janelas acopladas"),
        )
        .changed();
    changed |= ui
        .checkbox(
            &mut cfg.transport_at_bottom,
            tr(lang, "Fixar barra de transporte no rodapé da janela"),
        )
        .changed();
    changed |= ui
        .checkbox(
            &mut cfg.preview_on_left,
            tr(
                lang,
                "Posicionar Prévia de Vídeo à esquerda na área acoplável",
            ),
        )
        .changed();
    changed |= ui
        .checkbox(
            &mut cfg.master_bus_docked,
            tr(lang, "Exibir Master Bus acoplado na área de janelas"),
        )
        .changed();
    ui.add_enabled_ui(cfg.master_bus_docked, |ui| {
        ui.horizontal(|ui| {
            ui.label(tr(lang, "Posição do Master Bus:"));
            egui::ComboBox::from_id_salt("edit_layout_master_place")
                .selected_text(cfg.master_bus_placement.label_in(lang))
                .show_ui(ui, |ui| {
                    for m in neoveg_common::prefs::MasterBusPlacement::ALL {
                        if ui
                            .selectable_value(&mut cfg.master_bus_placement, m, m.label_in(lang))
                            .changed()
                        {
                            changed = true;
                        }
                    }
                });
        });
    });
    if ui
        .checkbox(
            &mut cfg.sync_theme_with_layout,
            tr(
                lang,
                "Aplicar tema visual da era ao selecionar tipo de layout",
            ),
        )
        .changed()
    {
        if cfg.sync_theme_with_layout {
            if let Some(theme_pref) = sync_theme {
                if !ThemeId::from_pref(theme_pref).is_high_contrast() {
                    *theme_pref = cfg.layout_type.default_theme_id().to_string();
                }
            }
        }
        changed = true;
    }
    changed
}

struct PrefsFormContext<'a> {
    lang: Language,
    theme: &'a crate::theme::ThemeColors,
    tab: PrefsCategory,
    rec_workers: usize,
    active_sr: u32,
    audio_device: &'a str,
    audio_sr: u32,
    audio_error: Option<&'a str>,
    render_favs_count: usize,
    pref_path: &'a str,
    layout_dir: &'a str,
    label_w: f32,
}

struct PrefsActions<'a> {
    live_theme: &'a mut Option<ThemeId>,
    live_language: &'a mut Option<Language>,
    live_layout_preview: &'a mut bool,
    clear_cache_now: &'a mut bool,
    clear_recents_now: &'a mut bool,
    open_shortcuts: &'a mut bool,
    apply_defaults_to_session: &'a mut bool,
}

fn inner_label_w(label_w: f32) -> f32 {
    if label_w > 1.0 {
        (label_w - 11.0).max(110.0)
    } else {
        0.0
    }
}

fn prefs_row(
    ui: &mut egui::Ui,
    label_w: f32,
    label: &str,
    add_control: impl FnOnce(&mut egui::Ui),
) {
    if label_w > 1.0 {
        ui.horizontal(|ui| {
            ui.allocate_ui_with_layout(
                vec2(label_w, 20.0),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    ui.add(egui::Label::new(label).wrap());
                },
            );
            add_control(ui);
        });
    } else {
        ui.vertical(|ui| {
            ui.add(egui::Label::new(label).wrap());
            ui.horizontal(|ui| {
                add_control(ui);
            });
        });
    }
}

fn prefs_ro_row(
    ui: &mut egui::Ui,
    theme: &crate::theme::ThemeColors,
    label_w: f32,
    label: &str,
    value: &str,
    monospace: bool,
) {
    prefs_row(ui, label_w, label, |ui| {
        let mut rt = egui::RichText::new(value).color(theme.text_muted);
        if monospace {
            rt = rt.monospace().size(11.5);
            ui.add(egui::Label::new(rt).truncate()).on_hover_text(value);
        } else {
            ui.add(egui::Label::new(rt).wrap());
        }
    });
}

fn prefs_indented(ui: &mut egui::Ui, label_w: f32, add_contents: impl FnOnce(&mut egui::Ui)) {
    let indent = if label_w > 1.0 { 12.0 } else { 0.0 };
    let max_inner = (ui.available_width() - indent).max(120.0);
    ui.horizontal(|ui| {
        if indent > 0.0 {
            ui.add_space(indent);
        }
        ui.vertical(|ui| {
            ui.set_max_width(max_inner);
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            add_contents(ui);
        });
    });
}

fn prefs_group_box(
    ui: &mut egui::Ui,
    theme: &crate::theme::ThemeColors,
    title: &str,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    ui.add_space(4.0);
    egui::Frame::NONE
        .fill(theme.panel_fill)
        .stroke(Stroke::new(1.0_f32, theme.border))
        .corner_radius(2.0)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(
                egui::RichText::new(title)
                    .strong()
                    .color(theme.text_primary),
            );
            ui.add_space(4.0);
            add_contents(ui);
        });
    ui.add_space(3.0);
}

fn render_prefs_category(
    ui: &mut egui::Ui,
    cx: &PrefsFormContext<'_>,
    draft: &mut Preferences,
    act: &mut PrefsActions<'_>,
) {
    ui.spacing_mut().item_spacing.y = 4.0;
    match cx.tab {
        PrefsCategory::General => prefs_general(ui, cx, draft, act),
        PrefsCategory::Appearance => prefs_appearance(ui, cx, draft, act),
        PrefsCategory::Editing => prefs_editing(ui, cx, draft, act),
        PrefsCategory::VideoPreview => prefs_video_preview(ui, cx, draft, act),
        PrefsCategory::PreviewDevice => prefs_preview_device(ui, cx, draft),
        PrefsCategory::Audio => prefs_audio(ui, cx, draft, act),
        PrefsCategory::AudioDevice => prefs_audio_device(ui, cx, draft),
        PrefsCategory::MidiSyncControl => prefs_midi_sync(ui, cx, draft),
        PrefsCategory::FileIo => prefs_file_io(ui, cx, draft),
        PrefsCategory::Memory => prefs_memory(ui, cx, draft, act),
        PrefsCategory::AutoSave => prefs_autosave(ui, cx, draft),
        PrefsCategory::Shortcuts => prefs_shortcuts(ui, cx, draft, act),
        PrefsCategory::Integrations => prefs_integrations(ui, cx, draft),
    }
}

fn prefs_general(
    ui: &mut egui::Ui,
    cx: &PrefsFormContext<'_>,
    draft: &mut Preferences,
    act: &mut PrefsActions<'_>,
) {
    let lang = cx.lang;
    prefs_row(
        ui,
        cx.label_w,
        tr(lang, "Duração padrão de imagem estática:"),
        |ui| {
            ui.add_sized(
                [74.0, 20.0],
                egui::DragValue::new(&mut draft.still_image_secs)
                    .range(0.5..=60.0)
                    .speed(0.1)
                    .max_decimals(2),
            );
            ui.label(tr(lang, "segundos"));
        },
    );
    prefs_row(
        ui,
        cx.label_w,
        tr(lang, "Vídeo grande ao importar:"),
        |ui| {
            // duas linhas: numa só, a linha alargava o formulário e tirava o rodapé da janela
            ui.vertical(|ui| {
                ui.checkbox(
                    &mut draft.large_import_offer,
                    tr(lang, "Oferecer cópia comprimida e proxy"),
                );
                ui.horizontal(|ui| {
                    ui.label(tr(lang, "a partir de"));
                    ui.add_enabled(
                        draft.large_import_offer,
                        egui::DragValue::new(&mut draft.large_import_mb)
                            .range(100..=100_000)
                            .speed(10.0)
                            .suffix(" MB"),
                    );
                });
            });
        },
    );

    prefs_row(
        ui,
        cx.label_w,
        tr(lang, "Rolagem automática na reprodução:"),
        |ui| {
            egui::ComboBox::from_id_salt("prefs_playback_scroll")
                .selected_text(draft.playback_scroll.label_in(lang))
                .show_ui(ui, |ui| {
                    for mode in PlaybackScrollMode::ALL {
                        ui.selectable_value(&mut draft.playback_scroll, mode, mode.label_in(lang));
                    }
                });
        },
    );

    prefs_row(
        ui,
        cx.label_w,
        tr(lang, "Roda do mouse na timeline:"),
        |ui| {
            egui::ComboBox::from_id_salt("prefs_mouse_scroll")
                .selected_text(draft.timeline_mouse_scroll.label_in(lang))
                .show_ui(ui, |ui| {
                    for mode in TimelineMouseScroll::ALL {
                        ui.selectable_value(
                            &mut draft.timeline_mouse_scroll,
                            mode,
                            mode.label_in(lang),
                        );
                    }
                });
        },
    );

    ui.add_space(2.0);
    prefs_indented(ui, cx.label_w, |ui| {
        ui.checkbox(
            &mut draft.show_splash,
            tr(lang, "Exibir tela de abertura (Splash) ao iniciar"),
        );
        ui.horizontal(|ui| {
            ui.label(tr(lang, "Escala da interface:"));
            ui.add(
                egui::DragValue::new(&mut draft.ui_scale_pct)
                    .range(neoveg_common::prefs::UI_SCALE_MIN..=neoveg_common::prefs::UI_SCALE_MAX)
                    .speed(1.0)
                    .suffix(" %"),
            )
            .on_hover_text(tr(
                lang,
                "Aumenta ou diminui textos, botões e painéis (também em Exibir > Escala da interface)",
            ));
            if ui.small_button("100%").clicked() {
                draft.ui_scale_pct = 100;
            }
        });
        ui.checkbox(
            &mut draft.system_ui_font,
            tr(
                lang,
                "Usar as fontes do sistema na interface (Segoe UI no Windows)",
            ),
        )
        .on_hover_text(tr(
            lang,
            "Desligado, a interface usa as fontes embutidas do programa",
        ));
        ui.checkbox(
            &mut draft.show_welcome,
            tr(
                lang,
                "Exibir tela de boas-vindas com projetos recentes ao iniciar",
            ),
        );
        ui.checkbox(
            &mut draft.reopen_last_project,
            tr(lang, "Abrir automaticamente o último projeto ao iniciar"),
        )
        .on_hover_text(tr(
            lang,
            "Reabre o projeto que estava aberto quando o programa foi fechado",
        ));
        ui.checkbox(
            &mut draft.double_click_loads_trimmer,
            tr(
                lang,
                "Duplo clique no arquivo de mídia carrega no Trimmer em vez das trilhas",
            ),
        );
        ui.checkbox(
            &mut draft.always_draw_marker_lines,
            tr(lang, "Desenhar sempre as linhas de marcadores na timeline"),
        );
        ui.checkbox(
            &mut draft.show_tooltips,
            tr(lang, "Exibir dicas flutuantes (Tool Tips) nos controles"),
        );
        ui.checkbox(
            &mut draft.custom_cursors,
            tr(lang, "Usar ponteiros personalizados de edição"),
        );
    });

    let inner_lw = inner_label_w(cx.label_w);
    prefs_group_box(
        ui,
        cx.theme,
        tr(lang, "Histórico e Projetos Recentes"),
        |ui| {
            prefs_row(
                ui,
                inner_lw,
                tr(lang, "Máximo de projetos recentes:"),
                |ui| {
                    ui.add_sized(
                        [64.0, 20.0],
                        egui::DragValue::new(&mut draft.max_recent_projects).range(1..=20),
                    );
                    ui.label(tr(lang, "itens  (1–20)"));
                },
            );
            prefs_indented(ui, inner_lw, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.button(tr(lang, "Limpar projetos recentes")).clicked() {
                        *act.clear_recents_now = true;
                    }
                    let recents_n = draft.recent_projects.len();
                    ui.label(
                        egui::RichText::new(tr_args(
                            lang,
                            "{projects} projeto(s) no histórico • {favs} modelo(s) favorito(s)",
                            &[("projects", &recents_n), ("favs", &cx.render_favs_count)],
                        ))
                        .color(cx.theme.text_muted),
                    );
                });
            });
        },
    );

    prefs_group_box(
        ui,
        cx.theme,
        tr(lang, "Idioma e Arquivos de Configuração"),
        |ui| {
            let mut cur_lang = draft.lang();
            prefs_row(ui, inner_lw, tr(lang, "Idioma ativo:"), |ui| {
                egui::ComboBox::from_id_salt("prefs_language_combo")
                    .height(280.0)
                    .selected_text(cur_lang.display_option(lang))
                    .show_ui(ui, |ui| {
                        for l in Language::ALL {
                            if ui
                                .selectable_value(&mut cur_lang, l, l.display_option(lang))
                                .changed()
                            {
                                draft.set_lang(l);
                                *act.live_language = Some(l);
                            }
                        }
                    });
            });
            prefs_ro_row(
                ui,
                cx.theme,
                inner_lw,
                tr(lang, "Arquivo de preferências:"),
                cx.pref_path,
                true,
            );
            prefs_ro_row(
                ui,
                cx.theme,
                inner_lw,
                tr(lang, "Pasta de layouts (.neoveglayout):"),
                cx.layout_dir,
                true,
            );
        },
    );
}

fn prefs_appearance(
    ui: &mut egui::Ui,
    cx: &PrefsFormContext<'_>,
    draft: &mut Preferences,
    act: &mut PrefsActions<'_>,
) {
    let lang = cx.lang;
    ui.checkbox(
        &mut draft.allow_floating_dock,
        tr(lang, "Permitir que janelas flutuantes acoplem"),
    )
    .on_hover_text(tr(
        lang,
        "Ligado: arrastar uma janela destacada para a área de janelas a acopla (segure Ctrl para não acoplar). Desligado: só acopla segurando Ctrl.",
    ));
    let mut active_theme = ThemeId::from_pref(&draft.theme);
    prefs_row(ui, cx.label_w, tr(lang, "Tema visual:"), |ui| {
        egui::ComboBox::from_id_salt("prefs_theme_combo")
            .selected_text(active_theme.label_in(lang))
            .show_ui(ui, |ui| {
                for t in ThemeId::ALL {
                    if ui
                        .selectable_value(&mut active_theme, t, t.label_in(lang))
                        .changed()
                    {
                        draft.theme = t.id().to_string();
                        *act.live_theme = Some(t);
                    }
                }
            });
    });

    let inner_lw = inner_label_w(cx.label_w);
    prefs_group_box(ui, cx.theme, tr(lang, "Personalizar tema do VEGAS"), |ui| {
        let base_pal = crate::theme::palette(active_theme);
        if active_theme.is_high_contrast() {
            ui.label(
                egui::RichText::new(tr(
                    lang,
                    "Temas de Alto Contraste AAA mantêm a paleta fixa para garantir contraste >= 7:1.",
                ))
                .small()
                .color(cx.theme.text_muted),
            );
        } else {
            let mut ov_changed = false;
            prefs_row(ui, inner_lw, tr(lang, "Brilho da interface:"), |ui| {
                if ui
                    .add(
                        egui::Slider::new(
                            &mut draft.theme_overrides.brightness_pct,
                            neoveg_common::ThemeOverrides::MIN_BRIGHTNESS
                                ..=neoveg_common::ThemeOverrides::MAX_BRIGHTNESS,
                        )
                        .suffix(" %"),
                    )
                    .changed()
                {
                    ov_changed = true;
                }
            });
            prefs_row(ui, inner_lw, tr(lang, "Arredondamento:"), |ui| {
                let mut r_val = draft
                    .theme_overrides
                    .corner_radius
                    .unwrap_or(if base_pal.classic_bevel { 0 } else { 2 });
                if ui
                    .add(
                        egui::Slider::new(
                            &mut r_val,
                            0..=neoveg_common::ThemeOverrides::MAX_CORNER_RADIUS,
                        )
                        .suffix(" px"),
                    )
                    .changed()
                {
                    draft.theme_overrides.corner_radius = Some(r_val);
                    ov_changed = true;
                }
                let mut bevel = draft
                    .theme_overrides
                    .classic_bevel
                    .unwrap_or(base_pal.classic_bevel);
                if ui
                    .checkbox(&mut bevel, tr(lang, "Chanfros 3D clássicos"))
                    .changed()
                {
                    draft.theme_overrides.classic_bevel = Some(bevel);
                    ov_changed = true;
                }
            });

            egui::CollapsingHeader::new(tr(lang, "Cores personalizadas do tema"))
                .id_salt("prefs_theme_custom_colors")
                .default_open(!draft.theme_overrides.is_empty())
                .show(ui, |ui| {
                    let mut color_item =
                        |ui: &mut egui::Ui,
                         lbl: &str,
                         slot: &mut Option<[u8; 3]>,
                         def: egui::Color32| {
                            let before = *slot;
                            prefs_row(ui, inner_lw, tr(lang, lbl), |ui| {
                                display_color_row(ui, lang, slot, rgb_of(def));
                            });
                            if *slot != before {
                                ov_changed = true;
                            }
                        };
                    color_item(
                        ui,
                        "Fundo dos painéis:",
                        &mut draft.theme_overrides.panel_fill,
                        base_pal.panel_fill,
                    );
                    color_item(
                        ui,
                        "Fundo das janelas:",
                        &mut draft.theme_overrides.window_fill,
                        base_pal.window_fill,
                    );
                    color_item(
                        ui,
                        "Fundo dos botões/controles:",
                        &mut draft.theme_overrides.widget_bg,
                        base_pal.widget_bg,
                    );
                    color_item(
                        ui,
                        "Cor de destaque (Accent):",
                        &mut draft.theme_overrides.accent,
                        base_pal.accent,
                    );
                    color_item(
                        ui,
                        "Cor de seleção:",
                        &mut draft.theme_overrides.selection_bg,
                        base_pal.selection_bg,
                    );
                    color_item(
                        ui,
                        "Texto principal:",
                        &mut draft.theme_overrides.text_primary,
                        base_pal.text_primary,
                    );
                    color_item(
                        ui,
                        "Bordas:",
                        &mut draft.theme_overrides.border,
                        base_pal.border,
                    );
                    color_item(
                        ui,
                        "Fundo da timeline:",
                        &mut draft.theme_overrides.tl_bg,
                        base_pal.tl_bg,
                    );
                    color_item(
                        ui,
                        "Régua de tempo (SMPTE):",
                        &mut draft.theme_overrides.tl_ruler_bg,
                        base_pal.tl_ruler_bg,
                    );
                    color_item(
                        ui,
                        "Cursor (Playhead):",
                        &mut draft.theme_overrides.tl_playhead,
                        base_pal.tl_playhead_edit,
                    );
                    color_item(
                        ui,
                        "Fundo da Prévia de Vídeo:",
                        &mut draft.theme_overrides.tl_preview_bg,
                        base_pal.tl_preview_bg,
                    );
                });

            // Salvar e carregar temas personalizados do usuário
            let name_id = egui::Id::new("prefs_custom_theme_name");
            let mut preset_name: String = ui.data(|d| d.get_temp(name_id)).unwrap_or_default();
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut preset_name)
                        .hint_text(tr(lang, "Nome do tema personalizado..."))
                        .desired_width(180.0),
                );
                if ui
                    .add_enabled(
                        !preset_name.trim().is_empty(),
                        egui::Button::new(tr(lang, "Salvar tema")),
                    )
                    .clicked()
                {
                    let clean = preset_name.trim().to_string();
                    let entry = neoveg_common::CustomThemePreset {
                        name: clean.clone(),
                        base_theme: draft.theme.clone(),
                        overrides: draft.theme_overrides.clone(),
                    };
                    if let Some(pos) = draft
                        .custom_themes
                        .iter()
                        .position(|c| c.name.eq_ignore_ascii_case(&clean))
                    {
                        draft.custom_themes[pos] = entry;
                    } else if draft.custom_themes.len() < neoveg_common::prefs::MAX_CUSTOM_THEMES {
                        draft.custom_themes.push(entry);
                    }
                    preset_name.clear();
                }
                if !draft.theme_overrides.is_empty()
                    && ui.button(tr(lang, "Restaurar tema base")).clicked()
                {
                    draft.theme_overrides = neoveg_common::ThemeOverrides::default();
                    ov_changed = true;
                }
            });
            ui.data_mut(|d| d.insert_temp(name_id, preset_name));

            if !draft.custom_themes.is_empty() {
                let mut apply_idx: Option<usize> = None;
                let mut remove_idx: Option<usize> = None;
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(tr(lang, "Temas salvos:")).small());
                    for (ci, ct) in draft.custom_themes.iter().enumerate() {
                        if ui.small_button(&ct.name).clicked() {
                            apply_idx = Some(ci);
                        }
                        if ui
                            .small_button("×")
                            .on_hover_text(tr(lang, "Excluir tema personalizado"))
                            .clicked()
                        {
                            remove_idx = Some(ci);
                        }
                    }
                });
                if let Some(ci) = apply_idx {
                    if let Some(ct) = draft.custom_themes.get(ci).cloned() {
                        draft.theme = ct.base_theme;
                        draft.theme_overrides = ct.overrides;
                        active_theme = ThemeId::from_pref(&draft.theme);
                        ov_changed = true;
                    }
                }
                if let Some(ci) = remove_idx {
                    if ci < draft.custom_themes.len() {
                        draft.custom_themes.remove(ci);
                    }
                }
            }
            if ov_changed {
                *act.live_theme = Some(active_theme);
            }
        }
    });
    prefs_group_box(ui, cx.theme, tr(lang, "Botões e ícones (VEGAS)"), |ui| {
        let cur_style = draft.display.icon_style;
        let resolved_style = cur_style.resolve_for(draft.edit_layout.layout_type, &draft.theme);
        ui.horizontal_wrapped(|ui| {
            for st in neoveg_common::IconStyle::VEGAS_PRIMARY {
                ui.radio_value(&mut draft.display.icon_style, st, st.label_in(lang));
            }
        });
        if cur_style == neoveg_common::IconStyle::Auto {
            let resolved_lbl = resolved_style.label_in(lang);
            ui.label(
                egui::RichText::new(tr_args(
                    lang,
                    "Estilo ativo neste tema e layout: {style}",
                    &[("style", &resolved_lbl)],
                ))
                .small()
                .color(cx.theme.text_muted),
            );
        }
        // Prévia ao vivo dos botões com o estilo selecionado
        let prev_code = icons::current_icon_style_code();
        icons::set_icon_style(resolved_style);
        let preview_theme = crate::theme::palette_with_overrides(
            ThemeId::from_pref(&draft.theme),
            &draft.theme_overrides,
        );
        egui::Frame::new()
            .fill(preview_theme.panel_fill)
            .stroke(Stroke::new(1.0_f32, preview_theme.border))
            .corner_radius(3.0)
            .inner_margin(egui::Margin::symmetric(6, 4))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    for (ic, active) in [
                        (Icon::NewFile, false),
                        (Icon::OpenFolder, false),
                        (Icon::SaveDisk, false),
                        (Icon::Cut, false),
                        (Icon::Split, false),
                        (Icon::Play, true),
                        (Icon::RecordDot, false),
                        (Icon::FxSparkle, false),
                        (Icon::ColorWheels, false),
                    ] {
                        let _ = icons::icon_button(ui, ic, None, active, true, &preview_theme);
                    }
                });
            });
        icons::restore_icon_style_code(prev_code);
    });
    prefs_group_box(ui, cx.theme, tr(lang, "Fluxo de trabalho"), |ui| {
        for mode in neoveg_common::WorkflowMode::ALL {
            ui.radio_value(&mut draft.workflow_mode, mode, mode.label_in(lang));
            ui.indent(("prefs_workflow_desc", mode as u8), |ui| {
                ui.label(
                    egui::RichText::new(mode.description_in(lang))
                        .small()
                        .color(cx.theme.text_muted),
                );
            });
            ui.add_space(2.0);
        }
    });
    prefs_group_box(
        ui,
        cx.theme,
        tr(lang, "Disposição Clássica da Área de Trabalho (Layout)"),
        |ui| {
            let cur_lt = draft.edit_layout.layout_type;
            prefs_row(ui, inner_lw, tr(lang, "Tipo de layout:"), |ui| {
                egui::ComboBox::from_id_salt("prefs_layout_type_combo")
                    .selected_text(format!(
                        "{} ({})",
                        cur_lt.label_in(lang),
                        cur_lt.era_in(lang)
                    ))
                    .show_ui(ui, |ui| {
                        for lt in LayoutType::ALL {
                            if ui
                                .selectable_label(
                                    cur_lt == lt,
                                    format!("{} — {}", lt.label_in(lang), lt.era_in(lang)),
                                )
                                .clicked()
                            {
                                draft.edit_layout.apply_type(lt);
                                if draft.edit_layout.sync_theme_with_layout
                                    && !ThemeId::from_pref(&draft.theme).is_high_contrast()
                                {
                                    draft.theme = lt.default_theme_id().to_string();
                                }
                                *act.live_layout_preview = true;
                            }
                        }
                    });
            });

            prefs_indented(ui, inner_lw, |ui| {
                if edit_layout_checkboxes(ui, lang, &mut draft.edit_layout, Some(&mut draft.theme))
                {
                    *act.live_layout_preview = true;
                }
            });
        },
    );
    prefs_display_group(ui, cx, draft, inner_lw);
}

fn rgb_of(c: egui::Color32) -> [u8; 3] {
    [c.r(), c.g(), c.b()]
}

/// Botão de cor com "Padrão": `None` volta à cor `def`.
fn display_color_row(ui: &mut egui::Ui, lang: Language, slot: &mut Option<[u8; 3]>, def: [u8; 3]) {
    let mut c = slot.unwrap_or(def);
    if ui.color_edit_button_srgb(&mut c).changed() {
        *slot = Some(c);
    }
    if ui
        .add_enabled(
            slot.is_some(),
            egui::Button::new(tr(lang, "Padrão")).small(),
        )
        .clicked()
    {
        *slot = None;
    }
}

/// Opções da aba Exibição (manual do VEGAS Pro 21, pp. 1101–1103; ajuda do
/// VEGAS Pro 2026, *Display Tab*).
fn prefs_display_group(
    ui: &mut egui::Ui,
    cx: &PrefsFormContext<'_>,
    draft: &mut Preferences,
    inner_lw: f32,
) {
    let lang = cx.lang;
    let theme = cx.theme;
    prefs_group_box(ui, theme, tr(lang, "Cores e exibição"), |ui| {
        let d = &mut draft.display;
        let n_of = |i: usize| tr_args(lang, "Cor {n}", &[("n", &(i + 1).to_string())]);
        prefs_row(ui, inner_lw, tr(lang, "Cores das trilhas:"), |ui| {
            let id = egui::Id::new("prefs_display_track_idx");
            let mut idx: usize = ui.data_mut(|m| *m.get_temp_mut_or(id, 0usize));
            idx = idx.min(neoveg_common::prefs::TRACK_PALETTE_LEN - 1);
            egui::ComboBox::from_id_salt("prefs_display_track")
                .selected_text(n_of(idx))
                .show_ui(ui, |ui| {
                    for i in 0..neoveg_common::prefs::TRACK_PALETTE_LEN {
                        ui.selectable_value(&mut idx, i, n_of(i));
                    }
                });
            ui.data_mut(|m| m.insert_temp(id, idx));
            let def = crate::model::TRACK_COLORS
                .get(idx)
                .copied()
                .unwrap_or([128, 128, 128]);
            let mut slot = d.track_color(idx);
            display_color_row(ui, lang, &mut slot, def);
            d.set_track_color(idx, slot);
            ui.label("(?)").on_hover_text(tr(
                lang,
                "Toda trilha que usa esta cor da paleta passa a ser mostrada com a cor escolhida.",
            ));
        });
        prefs_row(ui, inner_lw, tr(lang, "Cores dos envelopes:"), |ui| {
            let id = egui::Id::new("prefs_display_env_idx");
            let mut idx: usize = ui.data_mut(|m| *m.get_temp_mut_or(id, 0usize));
            idx = idx.min(neoveg_common::prefs::DISPLAY_ENVELOPES.len() - 1);
            let name = |i: usize| {
                tr(
                    lang,
                    neoveg_common::prefs::DISPLAY_ENVELOPES
                        .get(i)
                        .copied()
                        .unwrap_or("Volume"),
                )
            };
            egui::ComboBox::from_id_salt("prefs_display_env")
                .selected_text(name(idx))
                .show_ui(ui, |ui| {
                    for i in 0..neoveg_common::prefs::DISPLAY_ENVELOPES.len() {
                        ui.selectable_value(&mut idx, i, name(i));
                    }
                });
            ui.data_mut(|m| m.insert_temp(id, idx));
            // Volume e Opacidade usam a cor principal; Pan e Fade, a secundária
            let def = if idx == 0 || idx == 2 {
                rgb_of(theme.tl_env_primary)
            } else {
                rgb_of(theme.tl_env_secondary)
            };
            if let Some(slot) = d.envelope_colors.get_mut(idx) {
                display_color_row(ui, lang, slot, def);
            }
        });
        prefs_row(
            ui,
            inner_lw,
            tr(lang, "Cor do indicador de encaixe:"),
            |ui| {
                display_color_row(ui, lang, &mut d.snap_color, rgb_of(theme.tl_playhead_edit));
            },
        );
        prefs_row(ui, inner_lw, tr(lang, "Estilo dos ícones:"), |ui| {
            egui::ComboBox::from_id_salt("prefs_display_icon_style")
                .selected_text(d.icon_style.label_in(lang))
                .show_ui(ui, |ui| {
                    for st in neoveg_common::IconStyle::ALL {
                        ui.selectable_value(&mut d.icon_style, st, st.label_in(lang));
                    }
                });
        });
        prefs_row(
            ui,
            inner_lw,
            tr(lang, "Intensidade da cor dos ícones:"),
            |ui| {
                ui.add(
                egui::Slider::new(
                    &mut d.icon_strength_pct,
                    0..=neoveg_common::prefs::DisplayPrefs::ICON_STRENGTH_MAX,
                )
                    .suffix(" %"),
            )
            .on_hover_text(tr(
                lang,
                "À esquerda os ícones ficam menos saturados; à direita, mais. Não muda os temas de Alto Contraste.",
            ));
            },
        );
        prefs_row(
            ui,
            inner_lw,
            tr(lang, "Cor de destaque dos botões:"),
            |ui| {
                display_color_row(
                    ui,
                    lang,
                    &mut d.button_highlight,
                    rgb_of(theme.selection_bg),
                );
                ui.label("(?)")
                    .on_hover_text(tr(lang, "Fundo dos botões ativos da barra de ferramentas."));
            },
        );
        prefs_indented(ui, inner_lw, |ui| {
            ui.checkbox(
                &mut d.auto_hide_dock,
                tr(lang, "Ocultar automaticamente a área de janelas"),
            )
            .on_hover_text(tr(
                lang,
                "A área de janelas some quando não está em uso; passe o ponteiro na faixa fina para mostrá-la.",
            ));
            ui.checkbox(
                &mut d.reverse_event_bg,
                tr(lang, "Inverter a cor de fundo do evento"),
            )
            .on_hover_text(tr(
                lang,
                "Troca a cor de frente e de fundo dos eventos: no áudio, a cor da trilha vai para o fundo e a forma de onda fica escura.",
            ));
            if ui
                .button(tr(lang, "Restaurar padrões da exibição"))
                .clicked()
            {
                *d = neoveg_common::prefs::DisplayPrefs::default();
            }
        });
    });
}

fn prefs_editing(
    ui: &mut egui::Ui,
    cx: &PrefsFormContext<'_>,
    draft: &mut Preferences,
    act: &mut PrefsActions<'_>,
) {
    let lang = cx.lang;
    let inner_lw = inner_label_w(cx.label_w);
    prefs_group_box(
        ui,
        cx.theme,
        tr(lang, "Opções Padrão da Timeline (Novos Projetos)"),
        |ui| {
            prefs_row(ui, inner_lw, tr(lang, "Formato padrão de tempo:"), |ui| {
                egui::ComboBox::from_id_salt("prefs_default_time_format")
                    .selected_text(draft.default_time_format.name_in(lang))
                    .show_ui(ui, |ui| {
                        for tf in TimeFormat::ALL {
                            ui.selectable_value(
                                &mut draft.default_time_format,
                                tf,
                                tf.name_in(lang),
                            );
                        }
                    });
            });

            ui.add_space(2.0);
            prefs_indented(ui, inner_lw, |ui| {
                ui.checkbox(
                    &mut draft.default_snapping,
                    tr(lang, "Ativar encaixe magnético (Snapping) por padrão"),
                );
                ui.checkbox(
                    &mut draft.default_auto_crossfades,
                    tr(
                        lang,
                        "Ativar crossfades automáticos por padrão (Ctrl+Shift+X)",
                    ),
                );
                ui.checkbox(
                    &mut draft.default_quantize,
                    tr(lang, "Quantizar edições nos limites exatos de quadros"),
                );
                ui.checkbox(
                    &mut draft.default_show_waveforms,
                    tr(
                        lang,
                        "Exibir formas de onda (waveforms) nos eventos de áudio",
                    ),
                );
                ui.checkbox(
                    &mut draft.default_show_thumbs,
                    tr(lang, "Exibir miniaturas nos eventos de vídeo"),
                );
                ui.checkbox(
                    &mut draft.default_show_envelopes,
                    tr(lang, "Exibir curvas de envelope nas faixas"),
                );
                ui.checkbox(
                    &mut draft.default_loop_playback,
                    tr(lang, "Ativar reprodução contínua em loop por padrão"),
                );
                ui.add_space(3.0);
                if ui
                    .button(tr(lang, "Aplicar padrões à sessão aberta"))
                    .on_hover_text(tr(
                        lang,
                        "Atualiza imediatamente a timeline atual com os padrões acima",
                    ))
                    .clicked()
                {
                    *act.apply_defaults_to_session = true;
                }
            });
        },
    );

    prefs_group_box(
        ui,
        cx.theme,
        tr(lang, "Crossfades e Conversão Corte → Sobreposição"),
        |ui| {
            prefs_row(
                ui,
                inner_lw,
                tr(lang, "Duração da sobreposição:"),
                |ui| {
                    ui.add_sized(
                        [74.0, 20.0],
                        egui::DragValue::new(&mut draft.cut_to_overlap_secs)
                            .range(0.05..=30.0)
                            .speed(0.05)
                            .max_decimals(2),
                    );
                    ui.label(tr(lang, "segundos"));
                },
            );
            prefs_row(ui, inner_lw, tr(lang, "Alinhamento do corte:"), |ui| {
                egui::ComboBox::from_id_salt("prefs_cut_to_overlap_align")
                    .selected_text(draft.cut_to_overlap_align.label_in(lang))
                    .show_ui(ui, |ui| {
                        for al in neoveg_common::CutToOverlapAlign::ALL {
                            ui.selectable_value(
                                &mut draft.cut_to_overlap_align,
                                al,
                                al.label_in(lang),
                            );
                        }
                    });
            });
            prefs_row(
                ui,
                inner_lw,
                tr(lang, "Curva padrão de crossfade (Áudio):"),
                |ui| {
                    egui::ComboBox::from_id_salt("prefs_def_audio_xfade_curve")
                        .selected_text(draft.default_audio_crossfade_curve.name_in(lang))
                        .show_ui(ui, |ui| {
                            for c in neoveg_engine::crossfade::CROSSFADE_CURVES {
                                ui.selectable_value(
                                    &mut draft.default_audio_crossfade_curve,
                                    c,
                                    c.name_in(lang),
                                );
                            }
                        });
                },
            );
            prefs_row(
                ui,
                inner_lw,
                tr(lang, "Curva padrão de crossfade (Vídeo):"),
                |ui| {
                    egui::ComboBox::from_id_salt("prefs_def_video_xfade_curve")
                        .selected_text(draft.default_video_crossfade_curve.name_in(lang))
                        .show_ui(ui, |ui| {
                            for c in neoveg_engine::crossfade::CROSSFADE_CURVES {
                                ui.selectable_value(
                                    &mut draft.default_video_crossfade_curve,
                                    c,
                                    c.name_in(lang),
                                );
                            }
                        });
                },
            );
            prefs_indented(ui, inner_lw, |ui| {
                ui.checkbox(
                    &mut draft.auto_overlap_multiple_media,
                    tr(
                        lang,
                        "Sobrepor automaticamente múltiplas mídias ao adicionar",
                    ),
                );
            });
        },
    );

    prefs_group_box(
        ui,
        cx.theme,
        tr(lang, "Comportamento de Edição e Mídia"),
        |ui| {
            ui.add(
            egui::Label::new(
                egui::RichText::new(tr(
                    lang,
                    "Ao importar o primeiro arquivo de mídia, o formato do projeto é ajustado automaticamente somente se as propriedades do projeto ainda não foram personalizadas.",
                ))
                .color(cx.theme.text_muted),
            )
            .wrap(),
        );
        },
    );
}

fn prefs_video_preview(
    ui: &mut egui::Ui,
    cx: &PrefsFormContext<'_>,
    draft: &mut Preferences,
    act: &mut PrefsActions<'_>,
) {
    let lang = cx.lang;
    let inner_lw = inner_label_w(cx.label_w);
    prefs_group_box(
        ui,
        cx.theme,
        tr(lang, "Prévia de Vídeo Escalonável"),
        |ui| {
            prefs_row(
                ui,
                inner_lw,
                tr(lang, "Qualidade inicial da Prévia:"),
                |ui| {
                    egui::ComboBox::from_id_salt("prefs_default_preview_quality")
                        .selected_text(draft.default_preview_quality.name_in(lang))
                        .show_ui(ui, |ui| {
                            for pq in PreviewQuality::ALL {
                                ui.selectable_value(
                                    &mut draft.default_preview_quality,
                                    pq,
                                    pq.name_in(lang),
                                );
                            }
                        });
                },
            );
            prefs_indented(ui, inner_lw, |ui| {
                if ui
                    .button(tr(lang, "Aplicar qualidade à sessão aberta"))
                    .clicked()
                {
                    *act.apply_defaults_to_session = true;
                }
            });
        },
    );

    prefs_group_box(
        ui,
        cx.theme,
        tr(lang, "Guias de Área Segura na Prévia (Safe Areas)"),
        |ui| {
            prefs_row(
                ui,
                inner_lw,
                tr(lang, "Área segura de ação (Action Safe):"),
                |ui| {
                    if ui
                        .add_sized(
                            [64.0, 20.0],
                            egui::DragValue::new(&mut draft.action_safe_pct).range(70..=98),
                        )
                        .changed()
                        && draft.title_safe_pct > draft.action_safe_pct
                    {
                        draft.title_safe_pct = draft.action_safe_pct;
                    }
                    ui.label("%  (70–98%)");
                },
            );
            prefs_row(
                ui,
                inner_lw,
                tr(lang, "Área segura de título (Title Safe):"),
                |ui| {
                    let max_title = draft.action_safe_pct.max(60);
                    ui.add_sized(
                        [64.0, 20.0],
                        egui::DragValue::new(&mut draft.title_safe_pct).range(60..=max_title),
                    );
                    ui.label(format!("%  (60–{max_title}%)"));
                },
            );
            prefs_indented(ui, inner_lw, |ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(tr(
                            lang,
                            "As guias são desenhadas na Prévia de Vídeo quando o botão \"Áreas seguras\" está ativado.",
                        ))
                        .color(cx.theme.text_muted),
                    )
                    .wrap(),
                );
            });
            prefs_row(ui, inner_lw, tr(lang, "Guias extras:"), |ui| {
                ui.vertical(|ui| {
                    let g = &mut draft.safe_guides;
                    ui.checkbox(&mut g.center_cross, tr(lang, "Cruz central"));
                    ui.checkbox(&mut g.thirds, tr(lang, "Grade dos terços"));
                    ui.checkbox(&mut g.cut_4x3, tr(lang, "Recorte central 4:3"));
                    ui.checkbox(&mut g.cut_9x16, tr(lang, "Recorte central 9:16 (vertical)"));
                    ui.checkbox(&mut g.cut_1x1, tr(lang, "Recorte central 1:1 (quadrado)"));
                    ui.checkbox(&mut g.action_title, tr(lang, "Áreas de ação e de título"));
                    ui.checkbox(&mut g.rulers, tr(lang, "Réguas (pixels do projeto)"));
                    ui.checkbox(&mut g.grid, tr(lang, "Grade"));
                    // quebra a linha em janela estreita (Preferências em 760x520)
                    ui.horizontal_wrapped(|ui| {
                        ui.label(tr(lang, "Divisões horizontais:"));
                        ui.add(egui::DragValue::new(&mut g.grid_h).range(2..=64));
                        ui.label(tr(lang, "Verticais:"));
                        ui.add(egui::DragValue::new(&mut g.grid_v).range(2..=64));
                    });
                });
            });
        },
    );
}

fn prefs_audio(
    ui: &mut egui::Ui,
    cx: &PrefsFormContext<'_>,
    draft: &mut Preferences,
    _act: &mut PrefsActions<'_>,
) {
    let lang = cx.lang;
    let inner_lw = inner_label_w(cx.label_w);
    prefs_group_box(
        ui,
        cx.theme,
        tr(lang, "Configurações de Áudio de Novos Projetos"),
        |ui| {
            let sr_label = match draft.default_sample_rate {
                44100 => tr(lang, "44100 Hz (44,1 kHz — CD)"),
                96000 => tr(lang, "96000 Hz (96 kHz — Estúdio)"),
                _ => tr(lang, "48000 Hz (48 kHz — Vídeo)"),
            };
            prefs_row(ui, inner_lw, tr(lang, "Taxa de amostragem padrão:"), |ui| {
                egui::ComboBox::from_id_salt("prefs_default_sr")
                    .selected_text(sr_label)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut draft.default_sample_rate,
                            44100,
                            tr(lang, "44100 Hz (44,1 kHz — CD)"),
                        );
                        ui.selectable_value(
                            &mut draft.default_sample_rate,
                            48000,
                            tr(lang, "48000 Hz (48 kHz — Vídeo)"),
                        );
                        ui.selectable_value(
                            &mut draft.default_sample_rate,
                            96000,
                            tr(lang, "96000 Hz (96 kHz — Estúdio)"),
                        );
                    });
            });
            let active_sr_desc = tr_args(
                lang,
                "{sr} Hz  (Arquivo > Propriedades)",
                &[("sr", &cx.active_sr)],
            );
            prefs_ro_row(
                ui,
                cx.theme,
                inner_lw,
                tr(lang, "Taxa do projeto aberto:"),
                &active_sr_desc,
                false,
            );
        },
    );

    prefs_group_box(
        ui,
        cx.theme,
        tr(lang, "Dispositivo de Saída de Áudio"),
        |ui| {
            prefs_ro_row(
                ui,
                cx.theme,
                inner_lw,
                tr(lang, "Dispositivo ativo:"),
                cx.audio_device,
                false,
            );
            prefs_ro_row(
                ui,
                cx.theme,
                inner_lw,
                tr(lang, "Taxa do hardware de saída:"),
                &format!("{} Hz", cx.audio_sr),
                false,
            );
            if let Some(err) = cx.audio_error {
                prefs_ro_row(
                    ui,
                    cx.theme,
                    inner_lw,
                    tr(lang, "Estado da saída:"),
                    err,
                    false,
                );
            }
        },
    );
}

fn prefs_memory(
    ui: &mut egui::Ui,
    cx: &PrefsFormContext<'_>,
    draft: &mut Preferences,
    act: &mut PrefsActions<'_>,
) {
    let lang = cx.lang;
    let inner_lw = inner_label_w(cx.label_w);
    prefs_group_box(
        ui,
        cx.theme,
        tr(lang, "Limites de RAM, Cache e Threads"),
        |ui| {
            prefs_row(
                ui,
                inner_lw,
                tr(lang, "Prévia dinâmica em RAM máx.:"),
                |ui| {
                    ui.add_sized(
                        [72.0, 20.0],
                        egui::DragValue::new(&mut draft.ram_preview_mb)
                            .range(32..=8192)
                            .speed(16),
                    );
                    ui.label("MB  (32–8192 MB)");
                },
            );

            prefs_row(
                ui,
                inner_lw,
                tr(lang, "Máximo de quadros em cache:"),
                |ui| {
                    ui.add_sized(
                        [72.0, 20.0],
                        egui::DragValue::new(&mut draft.frame_cache_cap).range(4..=512),
                    );
                    ui.label(tr(lang, "quadros  (4–512)"));
                },
            );

            prefs_row(ui, inner_lw, tr(lang, "Threads de trabalho:"), |ui| {
                ui.add_sized(
                    [64.0, 20.0],
                    egui::DragValue::new(&mut draft.worker_threads).range(0..=32),
                );
                let desc = if draft.worker_threads == 0 {
                    tr_args(
                        lang,
                        "automático ({n} rec. nesta CPU)",
                        &[("n", &cx.rec_workers)],
                    )
                } else {
                    tr(lang, "manuais (0 = auto)").to_string()
                };
                ui.add(egui::Label::new(desc).wrap());
            });

            prefs_indented(ui, inner_lw, |ui| {
                if ui
                    .button(tr(lang, "Limpar cache e miniaturas agora"))
                    .clicked()
                {
                    *act.clear_cache_now = true;
                }
            });
        },
    );

    prefs_group_box(
        ui,
        cx.theme,
        tr(lang, "Adaptabilidade a Hardware Limitado"),
        |ui| {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(tr(
                        lang,
                        "Em máquinas com 2 núcleos ou 4 GB de RAM, manter threads em 0 e Prévia RAM moderada evita pressão de memória; mídia é lida em streaming.",
                    ))
                    .color(cx.theme.text_muted),
                )
                .wrap(),
            );
        },
    );
}

fn prefs_autosave(ui: &mut egui::Ui, cx: &PrefsFormContext<'_>, draft: &mut Preferences) {
    let lang = cx.lang;
    let inner_lw = inner_label_w(cx.label_w);
    prefs_group_box(
        ui,
        cx.theme,
        tr(lang, "Salvamento Automático e Recuperação"),
        |ui| {
            prefs_indented(ui, inner_lw, |ui| {
                ui.checkbox(
                    &mut draft.autosave_enabled,
                    tr(lang, "Ativar salvamento automático periódico do projeto"),
                );
            });

            ui.add_enabled_ui(draft.autosave_enabled, |ui| {
                prefs_row(ui, inner_lw, tr(lang, "Intervalo de gravação:"), |ui| {
                    ui.add_sized(
                        [72.0, 20.0],
                        egui::DragValue::new(&mut draft.autosave_secs)
                            .range(15..=600)
                            .speed(5),
                    );
                    ui.label(tr(lang, "segundos  (15–600 s)"));
                });
                prefs_row(
                    ui,
                    inner_lw,
                    tr(lang, "Histórico de recuperação:"),
                    |ui| {
                        ui.add_sized(
                            [72.0, 20.0],
                            egui::DragValue::new(&mut draft.autosave_history_copies)
                                .range(1..=10)
                                .speed(1),
                        );
                        ui.label(tr(lang, "versões mantidas"));
                    },
                );
            });

            let summary = if draft.autosave_enabled {
                let mins = draft.autosave_secs / 60;
                let secs = draft.autosave_secs % 60;
                if mins > 0 && secs > 0 {
                    tr_args(
                        lang,
                        "ativo — a cada {mins} min {secs} s",
                        &[("mins", &mins), ("secs", &secs)],
                    )
                } else if mins > 0 {
                    tr_args(lang, "ativo — a cada {mins} min", &[("mins", &mins)])
                } else {
                    tr_args(lang, "ativo — a cada {secs} s", &[("secs", &secs)])
                }
            } else {
                tr(lang, "desativado").to_string()
            };
            prefs_ro_row(
                ui,
                cx.theme,
                inner_lw,
                tr(lang, "Estado atual:"),
                &summary,
                false,
            );
            prefs_ro_row(
                ui,
                cx.theme,
                inner_lw,
                tr(lang, "Arquivo de configuração:"),
                cx.pref_path,
                true,
            );
        },
    );

    prefs_group_box(
        ui,
        cx.theme,
        tr(lang, "Cópia de Segurança do Projeto (.bak)"),
        |ui| {
            prefs_indented(ui, inner_lw, |ui| {
                ui.checkbox(
                    &mut draft.project_backup_enabled,
                    tr(
                        lang,
                        "Criar cópia de segurança (.bak) ao salvar manualmente o projeto",
                    ),
                );
            });

            ui.add_enabled_ui(draft.project_backup_enabled, |ui| {
                prefs_row(
                    ui,
                    inner_lw,
                    tr(lang, "Cópias históricas mantidas:"),
                    |ui| {
                        ui.add_sized(
                            [72.0, 20.0],
                            egui::DragValue::new(&mut draft.project_backup_copies)
                                .range(1..=10)
                                .speed(1),
                        );
                        ui.label(tr(lang, "cópias (.bak, .bak1, .bak2...)"));
                    },
                );
            });
        },
    );
}

fn prefs_shortcuts(
    ui: &mut egui::Ui,
    cx: &PrefsFormContext<'_>,
    draft: &Preferences,
    act: &mut PrefsActions<'_>,
) {
    let lang = cx.lang;
    let inner_lw = inner_label_w(cx.label_w);
    prefs_group_box(
        ui,
        cx.theme,
        tr(lang, "Atalhos de Teclado e Comandos"),
        |ui| {
            let cmds_n = COMMANDS.len();
            let custom_n = draft.shortcuts.len();
            let stats = tr_args(
                lang,
                "{cmds} comando(s) • {custom} atalho(s) personalizado(s)",
                &[("cmds", &cmds_n), ("custom", &custom_n)],
            );
            prefs_ro_row(
                ui,
                cx.theme,
                inner_lw,
                tr(lang, "Resumo de atalhos:"),
                &stats,
                false,
            );
            prefs_indented(ui, inner_lw, |ui| {
                if ui
                    .button(tr(lang, "Configurar atalhos de teclado..."))
                    .clicked()
                {
                    *act.open_shortcuts = true;
                }
            });
        },
    );

    prefs_group_box(
        ui,
        cx.theme,
        tr(lang, "Atalhos clássicos do VEGAS Pro"),
        |ui| {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(tr(
                        lang,
                        "S = Dividir • M = Marcador • R = Região • J/K/L = Scrub • G/U = Agrupar/Desagrupar • Z/X = Mudo/Solo • Ctrl+L = Auto Ripple • Alt+[ / Alt+] = Aparo • Ctrl+T = Aparar à seleção",
                    ))
                    .color(cx.theme.text_muted),
                )
                .wrap(),
            );
        },
    );
}

fn prefs_integrations(ui: &mut egui::Ui, cx: &PrefsFormContext<'_>, draft: &mut Preferences) {
    use neoveg_engine::integrations::{discovery::discover_app, ExternalApp};

    let inner_lw = inner_label_w(cx.label_w);
    prefs_group_box(
        ui,
        cx.theme,
        "Suíte ArtCraft & Blender (Executáveis Manuais / Autodetecção)",
        |ui| {
            ui.label(
                egui::RichText::new(
                    "Deixe vazio para detectar no PATH ou pastas padrão do sistema; defina manualmente se estiver em pasta portátil.",
                )
                .small()
                .color(cx.theme.text_muted),
            );
            for app in ExternalApp::ALL {
                let id = app.id();
                let st = discover_app(app, &draft.external_apps, false);
                let hint = if st.available() {
                    st.desktop_exe
                        .as_ref()
                        .or(st.cli_exe.as_ref())
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "Detectado".into())
                } else {
                    "Automático".into()
                };
                if let Some(buf) = draft.external_apps.path_mut(id) {
                    prefs_row(ui, inner_lw, &format!("{}:", app.name()), |ui| {
                        ui.add(
                            egui::TextEdit::singleline(buf)
                                .desired_width(210.0)
                                .hint_text(&hint),
                        );
                        if ui.small_button("...").clicked() {
                            let mut fd = rfd::FileDialog::new();
                            if cfg!(windows) {
                                fd = fd.add_filter("Executável", &["exe"]);
                            }
                            if let Some(p) = fd.pick_file() {
                                *buf = p.to_string_lossy().to_string();
                            }
                        }
                        if !buf.is_empty() && ui.small_button("Limpar").clicked() {
                            buf.clear();
                        }
                    });
                }
            }
        },
    );

    prefs_group_box(ui, cx.theme, "Comportamento de Controle e Takes", |ui| {
        prefs_row(ui, inner_lw, "Tempo limite RPC / CLI:", |ui| {
            ui.add_sized(
                [72.0, 20.0],
                egui::DragValue::new(&mut draft.external_apps.rpc_timeout_secs)
                    .range(5..=300)
                    .speed(1),
            );
            ui.label("segundos (5–300 s)");
        });
        prefs_indented(ui, inner_lw, |ui| {
            ui.checkbox(
                &mut draft.external_apps.watch_edited_copies,
                "Recarregar automaticamente cópias editadas salvas externamente",
            );
        });
    });
}

fn prefs_preview_device(ui: &mut egui::Ui, cx: &PrefsFormContext<'_>, draft: &mut Preferences) {
    let inner_lw = inner_label_w(cx.label_w);
    prefs_group_box(
        ui,
        cx.theme,
        tr(cx.lang, "Dispositivo de Prévia Secundário"),
        |ui| {
            let mode_label = match draft.preview_device.device_mode.as_str() {
                "window" => "Janela destacável no editor",
                "external_deck" => "Monitor externo / Saída secundária dedicada",
                _ => "Monitor secundário do Windows (Tela cheia)",
            };
            prefs_row(ui, inner_lw, tr(cx.lang, "Dispositivo de saída:"), |ui| {
                egui::ComboBox::from_id_salt("prefs_prev_dev_mode")
                    .selected_text(tr(cx.lang, mode_label))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut draft.preview_device.device_mode,
                            "secondary_monitor".into(),
                            tr(cx.lang, "Monitor secundário do Windows (Tela cheia)"),
                        );
                        ui.selectable_value(
                            &mut draft.preview_device.device_mode,
                            "window".into(),
                            tr(cx.lang, "Janela destacável no editor"),
                        );
                        ui.selectable_value(
                            &mut draft.preview_device.device_mode,
                            "external_deck".into(),
                            tr(cx.lang, "Monitor externo / Saída secundária dedicada"),
                        );
                    });
            });
            prefs_row(ui, inner_lw, tr(cx.lang, "Nível de fundo (cinza):"), |ui| {
                ui.add_sized(
                    [64.0, 20.0],
                    egui::DragValue::new(&mut draft.preview_device.bg_gray).range(0..=48),
                );
            });
            prefs_indented(ui, inner_lw, |ui| {
                ui.checkbox(
                    &mut draft.preview_device.scale_to_fit,
                    tr(
                        cx.lang,
                        "Ajustar imagem para caber mantendo a proporção (Scale to Fit)",
                    ),
                );
                ui.checkbox(
                    &mut draft.preview_device.match_project_fps,
                    tr(
                        cx.lang,
                        "Sincronizar taxa de atualização com os quadros por segundo do projeto",
                    ),
                );
                ui.checkbox(
                    &mut draft.preview_device.show_alpha_checkerboard,
                    tr(
                        cx.lang,
                        "Exibir quadriculado para áreas transparentes (Canal Alfa)",
                    ),
                );
            });
        },
    );
}

fn prefs_audio_device(ui: &mut egui::Ui, cx: &PrefsFormContext<'_>, draft: &mut Preferences) {
    let inner_lw = inner_label_w(cx.label_w);
    prefs_group_box(
        ui,
        cx.theme,
        tr(cx.lang, "Driver e Dispositivo de Áudio"),
        |ui| {
            let drv_label = match draft.audio_device.driver_mode.as_str() {
                "wasapi_shared" => "WASAPI Compartilhado (Windows)",
                "wasapi_exclusive" => "WASAPI Exclusivo (Baixa latência)",
                "low_latency" => "Modo Baixa Latência",
                _ => "Mapper / Padrão do Sistema Operacional",
            };
            prefs_row(ui, inner_lw, tr(cx.lang, "Tipo de dispositivo:"), |ui| {
                egui::ComboBox::from_id_salt("prefs_aud_dev_drv")
                    .selected_text(tr(cx.lang, drv_label))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut draft.audio_device.driver_mode,
                            "os_default".into(),
                            tr(cx.lang, "Mapper / Padrão do Sistema Operacional"),
                        );
                        ui.selectable_value(
                            &mut draft.audio_device.driver_mode,
                            "wasapi_shared".into(),
                            tr(cx.lang, "WASAPI Compartilhado (Windows)"),
                        );
                        ui.selectable_value(
                            &mut draft.audio_device.driver_mode,
                            "wasapi_exclusive".into(),
                            tr(cx.lang, "WASAPI Exclusivo (Baixa latência)"),
                        );
                        ui.selectable_value(
                            &mut draft.audio_device.driver_mode,
                            "low_latency".into(),
                            tr(cx.lang, "Modo Baixa Latência"),
                        );
                    });
            });
            prefs_ro_row(
                ui,
                cx.theme,
                inner_lw,
                tr(cx.lang, "Dispositivo ativo no motor:"),
                &format!("{} ({} Hz)", cx.audio_device, cx.audio_sr),
                false,
            );
            let (outs, ins) = neoveg_engine::playback::audio_device_names();
            let auto = tr(cx.lang, "Automático (padrão do SO)").to_string();
            let device_combo =
                |ui: &mut egui::Ui, id: &str, value: &mut String, list: &[String]| {
                    let shown = if value.is_empty() {
                        auto.clone()
                    } else {
                        value.clone()
                    };
                    egui::ComboBox::from_id_salt(id)
                        .width(230.0)
                        .selected_text(shown)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(value, String::new(), &auto);
                            for name in list {
                                ui.selectable_value(value, name.clone(), name);
                            }
                        });
                };
            prefs_row(ui, inner_lw, tr(cx.lang, "Saída de áudio:"), |ui| {
                device_combo(
                    ui,
                    "prefs_aud_out",
                    &mut draft.audio_device.preferred_device,
                    &outs,
                );
            });
            prefs_row(ui, inner_lw, tr(cx.lang, "Entrada de gravação:"), |ui| {
                device_combo(
                    ui,
                    "prefs_aud_in",
                    &mut draft.audio_device.preferred_input_device,
                    &ins,
                );
            });
            prefs_row(
                ui,
                inner_lw,
                tr(cx.lang, "Tamanho do buffer (latência):"),
                |ui| {
                    ui.add_sized(
                        [68.0, 20.0],
                        egui::DragValue::new(&mut draft.audio_device.buffer_ms)
                            .range(5..=250)
                            .suffix(" ms"),
                    );
                },
            );
            prefs_row(
                ui,
                inner_lw,
                tr(cx.lang, "Compensação de gravação:"),
                |ui| {
                    ui.add_sized(
                        [68.0, 20.0],
                        egui::DragValue::new(&mut draft.audio_device.record_offset_ms)
                            .range(-500..=500)
                            .suffix(" ms"),
                    );
                },
            );
            prefs_row(
                ui,
                inner_lw,
                tr(cx.lang, "Pasta padrão de gravações:"),
                |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.audio_device.default_record_dir)
                            .desired_width(200.0)
                            .hint_text(tr(cx.lang, "Pasta do projeto / temporária")),
                    );
                    if ui.small_button("...").clicked() {
                        if let Some(d) = rfd::FileDialog::new().pick_folder() {
                            draft.audio_device.default_record_dir =
                                d.to_string_lossy().into_owned();
                        }
                    }
                },
            );
        },
    );
}

fn prefs_midi_sync(ui: &mut egui::Ui, cx: &PrefsFormContext<'_>, draft: &mut Preferences) {
    let inner_lw = inner_label_w(cx.label_w);
    prefs_group_box(
        ui,
        cx.theme,
        tr(cx.lang, "MIDI e Sincronização MTC / SMPTE"),
        |ui| {
            prefs_indented(ui, inner_lw, |ui| {
                ui.checkbox(
                    &mut draft.midi_sync.mtc_input_enabled,
                    tr(
                        cx.lang,
                        "Receber código de tempo MIDI (MTC / Disparo de transporte)",
                    ),
                );
                ui.checkbox(
                    &mut draft.midi_sync.mtc_output_enabled,
                    tr(
                        cx.lang,
                        "Enviar código de tempo MIDI (Gerador MTC para dispositivos externos)",
                    ),
                );
            });
            prefs_row(ui, inner_lw, tr(cx.lang, "Porta de entrada MIDI:"), |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut draft.midi_sync.midi_in_device)
                        .desired_width(210.0)
                        .hint_text(tr(cx.lang, "Nenhuma / Todas")),
                );
            });
            prefs_row(ui, inner_lw, tr(cx.lang, "Porta de saída MIDI:"), |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut draft.midi_sync.midi_out_device)
                        .desired_width(210.0)
                        .hint_text(tr(cx.lang, "Nenhuma")),
                );
            });
            prefs_row(
                ui,
                inner_lw,
                tr(cx.lang, "Taxa de quadros de Sync:"),
                |ui| {
                    egui::ComboBox::from_id_salt("prefs_sync_fps")
                        .selected_text(format!("{} qps", draft.midi_sync.sync_fps))
                        .show_ui(ui, |ui| {
                            for f in ["24", "25", "29.97", "30"] {
                                ui.selectable_value(
                                    &mut draft.midi_sync.sync_fps,
                                    f.to_string(),
                                    format!("{f} qps SMPTE"),
                                );
                            }
                        });
                },
            );
            prefs_row(ui, inner_lw, tr(cx.lang, "Deslocamento de Sync:"), |ui| {
                ui.add_sized(
                    [76.0, 20.0],
                    egui::DragValue::new(&mut draft.midi_sync.sync_offset_ms)
                        .range(-60_000..=60_000)
                        .suffix(" ms"),
                );
            });
        },
    );

    prefs_group_box(
        ui,
        cx.theme,
        tr(cx.lang, "Dispositivos de Controle Externo"),
        |ui| {
            prefs_indented(ui, inner_lw, |ui| {
                ui.checkbox(
                    &mut draft.midi_sync.control_surface_enabled,
                    tr(
                        cx.lang,
                        "Ativar superfície de controle externa (faders e transporte)",
                    ),
                );
            });
            prefs_row(
                ui,
                inner_lw,
                tr(cx.lang, "Protocolo da superfície:"),
                |ui| {
                    egui::ComboBox::from_id_salt("prefs_ctrl_proto")
                        .selected_text(tr(
                            cx.lang,
                            match draft.midi_sync.control_surface_protocol.as_str() {
                                "generic_cc" => "MIDI CC Genérico",
                                "osc" => "Open Sound Control (OSC)",
                                _ => "Mackie Control Universal",
                            },
                        ))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut draft.midi_sync.control_surface_protocol,
                                "mackie".into(),
                                tr(cx.lang, "Mackie Control Universal"),
                            );
                            ui.selectable_value(
                                &mut draft.midi_sync.control_surface_protocol,
                                "generic_cc".into(),
                                tr(cx.lang, "MIDI CC Genérico"),
                            );
                            ui.selectable_value(
                                &mut draft.midi_sync.control_surface_protocol,
                                "osc".into(),
                                tr(cx.lang, "Open Sound Control (OSC)"),
                            );
                        });
                },
            );
            prefs_row(
                ui,
                inner_lw,
                tr(cx.lang, "Sensibilidade dos controles:"),
                |ui| {
                    ui.add(
                        egui::Slider::new(
                            &mut draft.midi_sync.control_surface_sensitivity,
                            0.2..=3.0,
                        )
                        .fixed_decimals(2),
                    );
                },
            );
        },
    );
}

fn prefs_file_io(ui: &mut egui::Ui, cx: &PrefsFormContext<'_>, draft: &mut Preferences) {
    let inner_lw = inner_label_w(cx.label_w);
    prefs_group_box(
        ui,
        cx.theme,
        tr(cx.lang, "Entrada / Saída e Hardware de Vídeo"),
        |ui| {
            prefs_indented(ui, inner_lw, |ui| {
                ui.checkbox(
                    &mut draft.file_io.hardware_accel_decode,
                    tr(
                        cx.lang,
                        "Ativar decodificação de vídeo acelerada por hardware (GPU/SO)",
                    ),
                );
                ui.checkbox(
                    &mut draft.file_io.hardware_accel_encode,
                    tr(
                        cx.lang,
                        "Usar aceleração por hardware na renderização quando suportado",
                    ),
                );
                ui.checkbox(
                    &mut draft.file_io.gpu_compositing,
                    tr(
                        cx.lang,
                        "Acelerar compositor, FX, transições, Pan/Crop, 3D e cor na GPU (wgpu)",
                    ),
                );
                ui.checkbox(
                    &mut draft.file_io.prefer_system_demuxer,
                    tr(
                        cx.lang,
                        "Priorizar leitores nativos do sistema operacional para MP4/MOV",
                    ),
                );
                ui.checkbox(
                    &mut draft.file_io.auto_build_proxies_4k,
                    tr(
                        cx.lang,
                        "Sugerir/gerar proxies automaticamente para mídias 4K ou superiores",
                    ),
                );
            });
            let hw_status = neoveg_engine::media::hardware_media_status();
            prefs_ro_row(
                ui,
                cx.theme,
                inner_lw,
                "GPU / Media:",
                hw_status.backend,
                true,
            );
            let gpu_compute_label = neoveg_engine::engine::gpu::gpu_status_label();
            prefs_ro_row(
                ui,
                cx.theme,
                inner_lw,
                "GPU Compute:",
                &gpu_compute_label,
                true,
            );
            prefs_row(
                ui,
                inner_lw,
                tr(cx.lang, "FPS de sequências de imagem:"),
                |ui| {
                    ui.add_sized(
                        [76.0, 20.0],
                        egui::DragValue::new(&mut draft.file_io.image_sequence_fps)
                            .range(1.0..=120.0)
                            .fixed_decimals(2),
                    );
                },
            );
            prefs_row(
                ui,
                inner_lw,
                tr(cx.lang, "Pasta padrão de projetos:"),
                |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.file_io.default_project_dir)
                            .desired_width(200.0)
                            .hint_text(tr(cx.lang, "Padrão do sistema")),
                    );
                    if ui.small_button("...").clicked() {
                        if let Some(d) = rfd::FileDialog::new().pick_folder() {
                            draft.file_io.default_project_dir = d.to_string_lossy().into_owned();
                        }
                    }
                },
            );
            prefs_row(
                ui,
                inner_lw,
                tr(cx.lang, "Pasta de arquivos proxy:"),
                |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.file_io.default_proxy_dir)
                            .desired_width(200.0)
                            .hint_text(tr(cx.lang, "Mesma pasta da mídia original")),
                    );
                    if ui.small_button("...").clicked() {
                        if let Some(d) = rfd::FileDialog::new().pick_folder() {
                            draft.file_io.default_proxy_dir = d.to_string_lossy().into_owned();
                        }
                    }
                },
            );
        },
    );
}

/// Largura da lista lateral de categorias de `Preferências...`, adaptável a
/// janelas compactas sem cortar os nomes em telas normais.
fn prefs_sidebar_width(avail_w: f32) -> f32 {
    if !avail_w.is_finite() || avail_w <= 0.0 {
        return 192.0;
    }
    if avail_w >= 540.0 {
        (avail_w * 0.27).clamp(192.0, 215.0)
    } else {
        (avail_w * 0.34).clamp(112.0, 192.0)
    }
}

/// Altura do corpo das Preferências: o que a janela tem agora menos o rodapé
/// (`footer`), no mínimo 110 px; sem altura útil, a altura calculada pela
/// janela padrão (`fallback`).
fn prefs_body_height(available: f32, footer: f32, fallback: f32) -> f32 {
    if available.is_finite() && footer.is_finite() && available > footer + 110.0 {
        available - footer
    } else {
        fallback
    }
}

#[cfg(test)]
mod prefs_body_height_tests {
    use super::{prefs_body_height, prefs_sidebar_width};

    #[test]
    fn corpo_das_preferencias_ocupa_a_janela() {
        assert_eq!(prefs_body_height(600.0, 40.0, 300.0), 560.0);
        assert_eq!(prefs_body_height(120.0, 40.0, 300.0), 300.0);
        assert_eq!(prefs_body_height(f32::NAN, 40.0, 300.0), 300.0);
        assert_eq!(prefs_body_height(f32::INFINITY, 40.0, 300.0), 300.0);
    }

    #[test]
    fn barra_lateral_das_preferencias_se_adapta_com_seguranca() {
        let normal = prefs_sidebar_width(760.0);
        assert!((192.0..=215.0).contains(&normal));
        let compact = prefs_sidebar_width(360.0);
        assert!((112.0..=192.0).contains(&compact));
        assert_eq!(prefs_sidebar_width(f32::NAN), 192.0);
        assert_eq!(prefs_sidebar_width(f32::INFINITY), 192.0);
        assert_eq!(prefs_sidebar_width(-50.0), 192.0);
    }
}

/// Estima o tamanho final do arquivo renderizado (em bytes) a partir do
/// formato, duração, resolução, taxa de quadros, taxa de bits e opções de áudio.
#[allow(clippy::too_many_arguments)]
pub(crate) fn estimate_render_bytes(
    format: RenderFormat,
    secs: f64,
    w: u32,
    h: u32,
    fps: f64,
    sample_rate: u32,
    video_bitrate_kbps: u32,
    audio_bitrate_kbps: u32,
    include_audio: bool,
    wav_bits: WavBits,
    quality: u8,
    rate_control: RateControl,
) -> u64 {
    if !secs.is_finite() || secs <= 0.0 {
        return 0;
    }
    let fps_ok = if fps.is_finite() && fps > 0.0 {
        fps.clamp(1.0, 240.0)
    } else {
        30.0
    };
    let bps_pcm = match wav_bits {
        WavBits::Pcm16 => 2.0_f64,
        WavBits::Pcm24 => 3.0_f64,
        WavBits::Float32 => 4.0_f64,
    };
    let audio_bytes_per_sec = if format.is_audio_only() || include_audio {
        if format.uses_audio_bitrate() {
            f64::from(audio_bitrate_kbps.max(64)) * 1_000.0 / 8.0
        } else {
            f64::from(sample_rate.max(8_000)) * 2.0 * bps_pcm
        }
    } else {
        0.0
    };
    let video_bytes_per_sec = if format.is_audio_only() {
        0.0
    } else if format.uses_video_bitrate() && rate_control == RateControl::Quality {
        // qualidade constante: o tamanho depende do conteúdo; o diálogo avisa
        0.0
    } else if format.uses_video_bitrate() {
        // na taxa variável o tamanho segue a média
        f64::from(video_bitrate_kbps.max(500)) * 1_000.0 / 8.0
    } else if format.uses_jpeg_quality() {
        let q = f64::from(quality.clamp(30, 100)) / 100.0;
        let bpp = 0.08 + 0.28 * q * q;
        f64::from(w.max(16)) * f64::from(h.max(16)) * bpp * fps_ok
    } else if matches!(format, RenderFormat::AviUncompressed | RenderFormat::Y4m) {
        f64::from(w.max(16)) * f64::from(h.max(16)) * 3.0 * fps_ok
    } else {
        f64::from(w.max(16)) * f64::from(h.max(16)) * 0.45 * fps_ok
    };
    let total = (video_bytes_per_sec + audio_bytes_per_sec) * secs;
    if total.is_finite() && total > 0.0 {
        total.min(u64::MAX as f64).round() as u64
    } else {
        0
    }
}

/// Altura da lista de formatos e modelos do Renderizar como: o que sobra na
/// coluna menos o resumo do modelo ativo (~64 px), nunca menos de 180 px.
fn render_template_list_height(available: f32) -> f32 {
    if available.is_finite() {
        (available - 64.0).max(180.0)
    } else {
        280.0
    }
}

#[cfg(test)]
mod render_list_height_tests {
    use super::{estimate_render_bytes, render_template_list_height, RENDER_TEMPLATES};
    use crate::render::{RateControl, RenderFormat, WavBits};

    #[test]
    fn lista_do_renderizar_como_cresce_com_a_janela() {
        assert_eq!(render_template_list_height(800.0), 736.0);
        assert_eq!(render_template_list_height(100.0), 180.0);
        assert_eq!(render_template_list_height(f32::INFINITY), 280.0);
        assert_eq!(render_template_list_height(f32::NAN), 280.0);
    }

    #[test]
    fn estimativa_de_tamanho_renderizar_como_sem_panico() {
        // WAV 16 bits estéreo 48 kHz por 10 s = 1_920_000 bytes
        let wav = estimate_render_bytes(
            RenderFormat::Wav,
            10.0,
            1920,
            1080,
            30.0,
            48_000,
            0,
            0,
            true,
            WavBits::Pcm16,
            90,
            RateControl::Constant,
        );
        assert_eq!(wav, 1_920_000);
        assert_eq!(
            estimate_render_bytes(
                RenderFormat::Wav,
                f64::NAN,
                0,
                0,
                f64::NAN,
                0,
                0,
                0,
                true,
                WavBits::Pcm16,
                90,
                RateControl::Constant,
            ),
            0
        );
    }

    /// Reunião de 1 h em 1080p: a taxa variável estima pela média (metade do
    /// tamanho do 12 Mbps constante); a qualidade constante não estima vídeo.
    #[test]
    fn estimativa_segue_o_modo_da_taxa() {
        let est = |kbps, rc| {
            estimate_render_bytes(
                RenderFormat::Mp4H264,
                3600.0,
                1920,
                1080,
                60.0,
                48_000,
                kbps,
                0,
                false,
                WavBits::Pcm16,
                90,
                rc,
            )
        };
        assert_eq!(est(12_000, RateControl::Constant), 5_400_000_000);
        assert_eq!(est(6_000, RateControl::Variable), 2_700_000_000);
        assert_eq!(est(4_000, RateControl::Quality), 0);
        // os modelos novos de compressão existem e são de taxa variável ou qualidade
        let vbr = RENDER_TEMPLATES
            .iter()
            .find(|t| t.id == "mp4.1080p.vbr")
            .expect("modelo");
        assert_eq!(vbr.rate_control, RateControl::Variable);
        assert!(vbr.video_max_bitrate_kbps > vbr.video_bitrate_kbps);
        let tela = RENDER_TEMPLATES
            .iter()
            .find(|t| t.id == "mp4.tela.qualidade")
            .expect("modelo");
        assert_eq!(tela.rate_control, RateControl::Quality);
        assert!((1..=100).contains(&tela.video_quality));
    }
}

/// Velocidade atual da renderização: quadros por segundo medidos numa janela
/// de cerca de um segundo.
#[derive(Default)]
pub(crate) struct RenderSpeed {
    last: Option<(std::time::Instant, u64)>,
    fps: f64,
}

impl RenderSpeed {
    /// Registra que `done` quadros estavam prontos em `now` e devolve a
    /// velocidade atual.
    pub(crate) fn sample(&mut self, now: std::time::Instant, done: u64) -> f64 {
        match self.last {
            Some((t0, d0)) => {
                let dt = now.saturating_duration_since(t0).as_secs_f64();
                if done < d0 {
                    self.last = Some((now, done));
                } else if dt >= 1.0 {
                    self.fps = (done - d0) as f64 / dt;
                    self.last = Some((now, done));
                }
            }
            None => self.last = Some((now, done)),
        }
        self.fps
    }
}

/// Estimativas da janela de progresso da renderização.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RenderEstimates {
    /// Segundos que faltam.
    pub remaining_secs: Option<f64>,
    /// Duração total estimada da renderização, em segundos.
    pub total_secs: Option<f64>,
    /// Tamanho final estimado do arquivo, em bytes.
    pub final_bytes: Option<u64>,
}

/// Estima tempo restante, duração total e tamanho final a partir da fração
/// concluída `frac`, dos segundos decorridos e dos bytes já gravados. Sem
/// progresso suficiente (menos de 0,1%) ou com valores inválidos, não estima.
pub(crate) fn render_estimates(frac: f32, elapsed: f64, written: u64) -> RenderEstimates {
    let none = RenderEstimates {
        remaining_secs: None,
        total_secs: None,
        final_bytes: None,
    };
    let f = f64::from(frac);
    if !f.is_finite() || !elapsed.is_finite() || f <= 0.001 || elapsed < 0.0 {
        return none;
    }
    let f = f.min(1.0);
    let total = elapsed / f;
    let final_bytes = if written > 0 {
        let b = written as f64 / f;
        (b.is_finite() && b < u64::MAX as f64).then_some(b as u64)
    } else {
        None
    };
    RenderEstimates {
        remaining_secs: Some((total - elapsed).max(0.0)),
        total_secs: Some(total),
        final_bytes,
    }
}

/// Segundos como `hh:mm:ss` (valores inválidos ou negativos viram zero).
pub(crate) fn fmt_clock(secs: f64) -> String {
    let s = if secs.is_finite() && secs > 0.0 {
        secs.min(359_999.0).round() as u64
    } else {
        0
    };
    format!("{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}

#[cfg(test)]
mod render_progress_tests {
    use super::{fmt_clock, render_estimates, RenderSpeed};
    use std::time::{Duration, Instant};

    #[test]
    fn estimativas_a_partir_do_progresso() {
        let e = render_estimates(0.25, 60.0, 50_000_000);
        assert_eq!(e.total_secs, Some(240.0));
        assert_eq!(e.remaining_secs, Some(180.0));
        assert_eq!(e.final_bytes, Some(200_000_000));
    }

    #[test]
    fn sem_progresso_ou_entrada_invalida_nao_estima() {
        for (f, el) in [
            (0.0, 10.0),
            (f32::NAN, 10.0),
            (0.5, f64::INFINITY),
            (0.5, -1.0),
        ] {
            let e = render_estimates(f, el, 10);
            assert_eq!(e.total_secs, None);
            assert_eq!(e.final_bytes, None);
        }
        assert_eq!(render_estimates(0.5, 10.0, 0).final_bytes, None);
    }

    #[test]
    fn relogio_formatado() {
        assert_eq!(fmt_clock(0.0), "00:00:00");
        assert_eq!(fmt_clock(3725.4), "01:02:05");
        assert_eq!(fmt_clock(f64::NAN), "00:00:00");
        assert_eq!(fmt_clock(-5.0), "00:00:00");
        assert_eq!(fmt_clock(1e12), "99:59:59");
    }

    #[test]
    fn velocidade_atual_em_janela_de_um_segundo() {
        let mut s = RenderSpeed::default();
        let t0 = Instant::now();
        assert_eq!(s.sample(t0, 0), 0.0);
        assert_eq!(s.sample(t0 + Duration::from_millis(500), 10), 0.0);
        let fps = s.sample(t0 + Duration::from_secs(2), 60);
        assert!((fps - 30.0).abs() < 1e-9);
        // contador recomeçou (outra renderização): não fica negativo
        assert_eq!(s.sample(t0 + Duration::from_secs(3), 5), 30.0);
    }
}

/// Efeito cuja faixa de quadros-chave aparece embaixo da janela de efeitos:
/// o selecionado ou, sem seleção, o primeiro da cadeia.
fn fx_strip_slot(sel: Option<usize>, len: usize) -> Option<usize> {
    match sel {
        Some(s) if s < len => Some(s),
        _ if len > 0 => Some(0),
        _ => None,
    }
}

/// Parâmetros animáveis (que não são liga/desliga) de um efeito, na ordem.
fn fx_animatable_params(fx: &FxInstance) -> Vec<usize> {
    let specs = fx.kind.params();
    (0..fx.params.len().min(specs.len()))
        .filter(|&pi| specs.get(pi).is_some_and(|s| !s.toggle))
        .collect()
}

/// The parameters whose animation is on: the ones with keyframes. Only these get a row in the
/// keyframe strip (the animate button of a parameter adds its first keyframe).
fn fx_animated_params(fx: &FxInstance) -> Vec<usize> {
    fx_animatable_params(fx)
        .into_iter()
        .filter(|&pi| fx.params.get(pi).is_some_and(|p| !p.keys.is_empty()))
        .collect()
}

/// Parâmetros do plug-in OFX com quadros-chave, na ordem (pistas da faixa).
fn fx_animated_ofx_params(fx: &FxInstance) -> Vec<usize> {
    fx.ofx.as_ref().map_or_else(Vec::new, |o| {
        (0..o.params.len())
            .filter(|&i| o.params.get(i).is_some_and(|p| !p.keys.is_empty()))
            .collect()
    })
}

/// O mesmo que [`apply_fx_strip`] para as pistas dos parâmetros OFX, que
/// vêm depois das `base` pistas nativas: navegar, adicionar, excluir e
/// arrastar quadros-chave. Sem curva nem Bézier (o OFX interpola linear).
#[allow(clippy::too_many_arguments)]
fn apply_ofx_strip(
    fx: &mut FxInstance,
    oidx: &[usize],
    base: usize,
    active: usize,
    out: &crate::kf_window::KfStripOut,
    local_t: Ticks,
    tol: Ticks,
    seek: &mut Option<Ticks>,
) -> bool {
    use crate::kf_window::KfNav;
    let Some(o) = fx.ofx.as_mut() else {
        return false;
    };
    let pick = |ri: usize| ri.checked_sub(base).and_then(|r| oidx.get(r)).copied();
    let mut changed = false;
    if let (Some(n), Some(p)) = (out.nav, pick(active).and_then(|i| o.params.get_mut(i))) {
        match n {
            KfNav::Add => {
                let v = p.values_at(local_t);
                if p.keys.is_empty() && local_t > tol {
                    p.keys.push((Ticks::ZERO, p.values.clone()));
                }
                match p.keys.iter_mut().find(|k| k.0.abs_diff(local_t) <= tol) {
                    Some(k) => k.1 = v,
                    None => {
                        let at = p.keys.partition_point(|k| k.0 < local_t);
                        p.keys.insert(at, (local_t, v));
                    }
                }
                changed = true;
            }
            KfNav::Delete => {
                if let Some(i) = p.keys.iter().position(|k| k.0.abs_diff(local_t) <= tol) {
                    let (_, last) = p.keys.remove(i);
                    if p.keys.is_empty() {
                        p.values = last;
                    }
                    changed = true;
                }
            }
            other => {
                let times: Vec<Ticks> = p.keys.iter().map(|k| k.0).collect();
                if let Some(t) = crate::kf_window::nav_target(&times, local_t, other) {
                    *seek = Some(t);
                }
            }
        }
    }
    if let Some((ri, ki, to)) = out.move_key {
        if let Some(p) = pick(ri).and_then(|i| o.params.get_mut(i)) {
            let to = to.max(Ticks::ZERO);
            let free = !p
                .keys
                .iter()
                .enumerate()
                .any(|(i, k)| i != ki && k.0.abs_diff(to) <= tol);
            if let Some(k) = p.keys.get_mut(ki).filter(|k| free && k.0 != to) {
                k.0 = to;
                p.keys.sort_by_key(|k| k.0);
                changed = true;
            }
        }
    }
    if let Some((ri, ki)) = out.delete_key {
        if let Some(p) = pick(ri).and_then(|i| o.params.get_mut(i)) {
            if ki < p.keys.len() {
                let (_, last) = p.keys.remove(ki);
                if p.keys.is_empty() {
                    p.values = last;
                }
                changed = true;
            }
        }
    }
    changed
}

/// Aplica ao efeito o que foi feito na faixa de quadros-chave. `idx` liga
/// cada linha da faixa ao parâmetro; `active` é a linha ativa (navegação,
/// adicionar e excluir). Devolve `true` se algo mudou.
fn apply_fx_strip(
    fx: &mut FxInstance,
    idx: &[usize],
    active: usize,
    out: &crate::kf_window::KfStripOut,
    local_t: Ticks,
    tol: Ticks,
    seek: &mut Option<Ticks>,
) -> bool {
    use crate::kf_window::KfNav;
    let mut changed = false;
    // The row's bypass button keeps the keyframes and switches their automation off
    if let Some(pi) = out.toggle_bypass.and_then(|ri| idx.get(ri).copied()) {
        if let Some(p) = fx.params.get_mut(pi) {
            p.set_bypassed(!p.bypassed);
            changed = true;
        }
    }
    // The row's button clears the animation of its parameter: the row goes away with it
    if let Some(pi) = out.remove_row.and_then(|ri| idx.get(ri).copied()) {
        if let Some(p) = fx.params.get_mut(pi) {
            if !p.keys.is_empty() {
                p.keys.clear();
                changed = true;
            }
        }
    }
    let param = |ri: usize, n: usize| idx.get(ri).copied().filter(|&pi| pi < n);
    if let Some(n) = out.nav {
        if let Some(pi) = param(active, fx.params.len()) {
            if let Some(p) = fx.params.get_mut(pi) {
                match n {
                    KfNav::Add => {
                        let v = p.eval(local_t);
                        if p.keys.is_empty() && local_t > tol {
                            p.keys.push((Ticks::ZERO, p.value));
                        }
                        p.set_key(local_t, v, tol);
                        changed = true;
                    }
                    KfNav::Delete => {
                        changed |= p.remove_key_near(local_t, tol).is_some();
                    }
                    other => {
                        let times: Vec<Ticks> = p.keys.iter().map(|k| k.0).collect();
                        if let Some(t) = crate::kf_window::nav_target(&times, local_t, other) {
                            *seek = Some(t);
                        }
                    }
                }
            }
        }
    }
    if let Some((ri, ki, to)) = out.move_key {
        if let Some(p) = param(ri, fx.params.len()).and_then(|pi| fx.params.get_mut(pi)) {
            changed |= move_anim_key(p, ki, to, tol);
        }
    }
    if let Some((ri, ki, c)) = out.set_curve {
        if let Some(p) = param(ri, fx.params.len()).and_then(|pi| fx.params.get_mut(pi)) {
            if let Some(&(kt, _)) = p.keys.get(ki) {
                changed |= p.set_curve(kt, c, tol);
            }
        }
    }
    if let Some((ri, ki, e, edited_out)) = out.set_ease {
        if let Some(p) = param(ri, fx.params.len()).and_then(|pi| fx.params.get_mut(pi)) {
            changed |= p.set_ease_index(ki, Some(e), edited_out);
        }
    }
    if let Some((ri, ki, t, v)) = out.set_value {
        if let Some(pi) = param(ri, fx.params.len()) {
            let (lo, hi) = fx
                .kind
                .params()
                .get(pi)
                .map_or((f32::MIN, f32::MAX), |s| (s.min, s.max));
            if let Some(p) = fx.params.get_mut(pi) {
                changed |= crate::velocity_graph::apply_graph_action(
                    p,
                    crate::velocity_graph::GraphAction::MoveKey { key: ki, t, v },
                    lo,
                    hi,
                    tol,
                );
            }
        }
    }
    if let Some((ri, ki)) = out.toggle_bezier {
        if let Some(p) = param(ri, fx.params.len()).and_then(|pi| fx.params.get_mut(pi)) {
            changed |= crate::velocity_graph::apply_graph_action(
                p,
                crate::velocity_graph::GraphAction::ToggleBezier { key: ki },
                f32::MIN,
                f32::MAX,
                tol,
            );
        }
    }
    if let Some((ri, ki)) = out.delete_key {
        if let Some(p) = param(ri, fx.params.len()).and_then(|pi| fx.params.get_mut(pi)) {
            if let Some(&(kt, _)) = p.keys.get(ki) {
                changed |= p.remove_key_near(kt, tol).is_some();
            }
        }
    }
    changed
}

/// Move o quadro-chave `ki` para `to`, levando valor, curva e Bézier. Não
/// move para cima de outro quadro-chave (a menos de `tol`).
fn move_anim_key(p: &mut AnimParam, ki: usize, to: Ticks, tol: Ticks) -> bool {
    let Some(&(from, v)) = p.keys.get(ki) else {
        return false;
    };
    if from == to
        || p.keys
            .iter()
            .enumerate()
            .any(|(i, k)| i != ki && k.0.abs_diff(to) <= tol)
    {
        return false;
    }
    let curve = p.curves.get(ki).copied();
    let ease = p.ease_index(ki);
    if p.remove_key_near(from, Ticks::ZERO).is_none() {
        return false;
    }
    p.set_key(to, v, Ticks::ZERO);
    if let Some(c) = curve {
        p.set_curve(to, c, Ticks::ZERO);
    }
    if ease.is_some() {
        p.set_ease(to, ease, Ticks::ZERO);
    }
    true
}

#[cfg(test)]
mod fx_strip_tests {
    use super::*;

    fn param(keys: &[(i64, f32)]) -> AnimParam {
        let mut p = AnimParam {
            value: 0.0,
            keys: Vec::new(),
            curves: Vec::new(),
            eases: Vec::new(),
            bypassed: false,
        };
        for &(t, v) in keys {
            p.set_key(Ticks::from_raw(t), v, Ticks::ZERO);
        }
        p
    }

    /// Pistas dos parâmetros OFX na faixa do evento: só os animados, depois
    /// das pistas nativas; adicionar, arrastar e excluir mexem no parâmetro certo.
    #[test]
    fn pistas_dos_parametros_ofx_na_faixa() {
        use crate::kf_window::{KfNav, KfStripOut};
        let mut fx = FxInstance::new_ofx("plug.ofx", "org.teste.brilho", "Brilho");
        let t = Ticks::from_raw;
        let tol = t(10);
        if let Some(o) = fx.ofx.as_mut() {
            o.params = vec![
                OfxParamValue {
                    name: "Fixo".into(),
                    values: vec![1.0],
                    ..Default::default()
                },
                OfxParamValue {
                    name: "Ganho".into(),
                    values: vec![0.0],
                    keys: vec![(t(0), vec![0.0]), (t(1000), vec![1.0])],
                    ..Default::default()
                },
            ];
        }
        let oidx = fx_animated_ofx_params(&fx);
        assert_eq!(oidx, vec![1]);
        let mut seek = None;
        let ganho = |fx: &FxInstance| {
            fx.ofx
                .as_ref()
                .map(|o| o.params[1].keys.clone())
                .unwrap_or_default()
        };
        // pista 0 é nativa (base 1): nada acontece no OFX
        let add = KfStripOut {
            nav: Some(KfNav::Add),
            ..Default::default()
        };
        assert!(!apply_ofx_strip(
            &mut fx,
            &oidx,
            1,
            0,
            &add,
            t(500),
            tol,
            &mut seek
        ));
        // adicionar no meio grava o valor interpolado
        assert!(apply_ofx_strip(
            &mut fx,
            &oidx,
            1,
            1,
            &add,
            t(500),
            tol,
            &mut seek
        ));
        assert_eq!(
            ganho(&fx),
            vec![(t(0), vec![0.0]), (t(500), vec![0.5]), (t(1000), vec![1.0])]
        );
        // arrastar não passa por cima de outro quadro-chave
        let mv = |to| KfStripOut {
            move_key: Some((1, 1, t(to))),
            ..Default::default()
        };
        assert!(!apply_ofx_strip(
            &mut fx,
            &oidx,
            1,
            1,
            &mv(1005),
            t(0),
            tol,
            &mut seek
        ));
        assert!(apply_ofx_strip(
            &mut fx,
            &oidx,
            1,
            1,
            &mv(700),
            t(0),
            tol,
            &mut seek
        ));
        assert_eq!(ganho(&fx)[1].0, t(700));
        // próximo quadro-chave
        let next = KfStripOut {
            nav: Some(KfNav::Next),
            ..Default::default()
        };
        apply_ofx_strip(&mut fx, &oidx, 1, 1, &next, t(100), tol, &mut seek);
        assert_eq!(seek, Some(t(700)));
        // excluir todos: o parâmetro fica com o valor do último
        for _ in 0..3 {
            let del = KfStripOut {
                delete_key: Some((1, 0)),
                ..Default::default()
            };
            assert!(apply_ofx_strip(
                &mut fx,
                &oidx,
                1,
                1,
                &del,
                t(0),
                tol,
                &mut seek
            ));
        }
        assert!(ganho(&fx).is_empty());
        assert_eq!(
            fx.ofx.as_ref().map(|o| o.params[1].values.clone()),
            Some(vec![1.0])
        );
        // índice fora da faixa não entra em pânico
        let bad = KfStripOut {
            delete_key: Some((9, 9)),
            move_key: Some((9, 9, t(0))),
            ..Default::default()
        };
        assert!(!apply_ofx_strip(
            &mut fx,
            &oidx,
            1,
            9,
            &bad,
            t(0),
            tol,
            &mut seek
        ));
    }

    #[test]
    fn slot_da_faixa_e_o_selecionado_ou_o_primeiro() {
        assert_eq!(fx_strip_slot(Some(2), 3), Some(2));
        assert_eq!(fx_strip_slot(Some(5), 3), Some(0));
        assert_eq!(fx_strip_slot(None, 3), Some(0));
        assert_eq!(fx_strip_slot(None, 0), None);
    }

    /// A janela de efeitos não tinha faixa de quadros-chave: arrastar um
    /// quadro-chave tem de levar o valor e a curva junto.
    #[test]
    fn mover_quadro_chave_leva_valor_e_curva() {
        let mut p = param(&[(0, 1.0), (100, 2.0)]);
        p.set_curve(Ticks::from_raw(100), Curve::Hold, Ticks::ZERO);
        assert!(move_anim_key(&mut p, 1, Ticks::from_raw(250), Ticks::ZERO));
        let k = p.keys.iter().position(|k| k.0 == Ticks::from_raw(250));
        let k = k.expect("quadro-chave movido");
        assert_eq!(p.keys[k].1, 2.0);
        assert_eq!(p.curves.get(k).copied(), Some(Curve::Hold));
    }

    #[test]
    fn nao_move_para_cima_de_outro_quadro_chave() {
        let mut p = param(&[(0, 1.0), (100, 2.0)]);
        assert!(!move_anim_key(
            &mut p,
            1,
            Ticks::from_raw(0),
            Ticks::from_raw(5)
        ));
        assert!(!move_anim_key(&mut p, 9, Ticks::from_raw(50), Ticks::ZERO));
        assert_eq!(p.keys.len(), 2);
    }
}

#[cfg(test)]
mod animated_rows_tests {
    use super::*;

    #[test]
    fn the_bypass_keeps_keys_but_uses_the_first_value() {
        let mut p = AnimParam {
            value: 0.0,
            keys: vec![(Ticks::ZERO, 0.25), (Ticks::from_raw(100), 0.9)],
            curves: vec![],
            eases: vec![],
            bypassed: false,
        };
        assert!((p.eval(Ticks::from_raw(100)) - 0.9).abs() < 1e-6);
        p.set_bypassed(true);
        assert!((p.eval(Ticks::from_raw(100)) - 0.25).abs() < 1e-6);
        assert_eq!(p.keys.len(), 2, "the keyframes are kept");
    }

    #[test]
    fn the_row_button_clears_the_animation_of_its_parameter() {
        let mut fx = FxInstance::new(FxKind::PictureInPicture);
        let idx = fx_animated_params(&fx);
        assert!(idx.is_empty());
        let first = fx_animatable_params(&fx)[0];
        fx.params[first].keys.push((Ticks::ZERO, 0.5));
        let idx = fx_animated_params(&fx);
        let out = crate::kf_window::KfStripOut {
            remove_row: Some(0),
            ..Default::default()
        };
        let mut seek = None;
        assert!(apply_fx_strip(
            &mut fx,
            &idx,
            0,
            &out,
            Ticks::ZERO,
            Ticks::ZERO,
            &mut seek
        ));
        assert!(fx.params[first].keys.is_empty(), "the animation is gone");
        assert!(fx_animated_params(&fx).is_empty(), "and so is its row");
    }

    #[test]
    fn only_parameters_with_keyframes_get_a_row_in_the_strip() {
        let mut fx = FxInstance::new(FxKind::PictureInPicture);
        let animatable = fx_animatable_params(&fx);
        assert!(
            animatable.len() >= 2,
            "the effect has several animatable values"
        );
        assert!(fx_animated_params(&fx).is_empty(), "no animation is on yet");
        let first = animatable[0];
        fx.params[first].keys.push((Ticks::ZERO, 0.5));
        assert_eq!(
            fx_animated_params(&fx),
            vec![first],
            "only the animated one has a row"
        );
    }

    #[test]
    fn equalizador_moderno_mapeia_frequencia_ganho_e_curva_sem_panico() {
        let l = 20.0;
        let r = 320.0;
        for f in [20.0_f32, 100.0, 1000.0, 8000.0, 20000.0] {
            let x = eq_freq_to_x(f, l, r);
            let back = eq_x_to_freq(x, l, r);
            assert!(
                ((back - f) / f).abs() < 1e-2,
                "roundtrip de frequência falhou para {f}: {back}"
            );
        }
        let top = 10.0;
        let bot = 170.0;
        for db in [-24.0_f32, -6.0, 0.0, 6.0, 24.0] {
            let y = eq_db_to_y(db, top, bot);
            let back = eq_y_to_db(y, top, bot);
            assert!(
                (back - db).abs() < 1e-3,
                "roundtrip dB falhou para {db}: {back}"
            );
        }
        // Com ganhos em 0 dB, resposta é plana em toda a faixa
        let flat_eq = EqBands {
            low_f: 100.0,
            low_g: 0.0,
            mid_f: 1000.0,
            mid_g: 0.0,
            mid_q: 1.0,
            high_f: 8000.0,
            high_g: 0.0,
        };
        assert!(parametric_eq_response_db(1000.0, flat_eq).abs() < 1e-5);
        // Ganho positivo em médios eleva a curva em 1 kHz
        let boost_eq = EqBands {
            mid_g: 6.0,
            ..flat_eq
        };
        let boost = parametric_eq_response_db(1000.0, boost_eq);
        assert!(
            (boost - 6.0).abs() < 0.1,
            "boost esperado ~6 dB, obtido {boost}"
        );

        // Entradas hostis nunca entram em pânico nem produzem NaN
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -100.0, 0.0] {
            assert!(eq_freq_to_x(bad, l, r).is_finite());
            assert!(eq_x_to_freq(bad, l, r).is_finite());
            assert!(eq_db_to_y(bad, top, bot).is_finite());
            assert!(eq_y_to_db(bad, top, bot).is_finite());
            let bad_eq = EqBands {
                low_f: bad,
                low_g: bad,
                mid_f: bad,
                mid_g: bad,
                mid_q: bad,
                high_f: bad,
                high_g: bad,
            };
            assert!(parametric_eq_response_db(bad, bad_eq).is_finite());
        }
    }
}

const EQ_MIN_HZ: f32 = 20.0;
const EQ_MAX_HZ: f32 = 20_000.0;
const EQ_MAX_DB: f32 = 24.0;

#[derive(Clone, Copy)]
struct EqBands {
    low_f: f32,
    low_g: f32,
    mid_f: f32,
    mid_g: f32,
    mid_q: f32,
    high_f: f32,
    high_g: f32,
}

/// Mapeia frequência logarítmica (`20 Hz..=20 kHz`) para X no gráfico de EQ (§0.4).
fn eq_freq_to_x(hz: f32, left: f32, right: f32) -> f32 {
    let l = if left.is_finite() { left } else { 0.0 };
    let r = if right.is_finite() && right >= l {
        right
    } else {
        l
    };
    let f = if hz.is_finite() {
        hz.clamp(EQ_MIN_HZ, EQ_MAX_HZ)
    } else {
        1000.0
    };
    let lo = EQ_MIN_HZ.ln();
    let hi = EQ_MAX_HZ.ln();
    let t = ((f.ln() - lo) / (hi - lo)).clamp(0.0, 1.0);
    l + t * (r - l)
}

/// Mapeia X do gráfico de EQ de volta para frequência logarítmica (`20 Hz..=20 kHz`).
fn eq_x_to_freq(x: f32, left: f32, right: f32) -> f32 {
    if !x.is_finite() || !left.is_finite() || !right.is_finite() || right - left <= 1e-6 {
        return 1000.0;
    }
    let t = ((x - left) / (right - left)).clamp(0.0, 1.0);
    let lo = EQ_MIN_HZ.ln();
    let hi = EQ_MAX_HZ.ln();
    (lo + t * (hi - lo)).exp().clamp(EQ_MIN_HZ, EQ_MAX_HZ)
}

/// Mapeia ganho (`-24..=+24 dB`) para coordenada Y no gráfico de EQ.
fn eq_db_to_y(db: f32, top: f32, bottom: f32) -> f32 {
    let t0 = if top.is_finite() { top } else { 0.0 };
    let b0 = if bottom.is_finite() && bottom >= t0 {
        bottom
    } else {
        t0
    };
    let v = if db.is_finite() {
        db.clamp(-EQ_MAX_DB, EQ_MAX_DB)
    } else {
        0.0
    };
    let frac = ((v + EQ_MAX_DB) / (2.0 * EQ_MAX_DB)).clamp(0.0, 1.0);
    b0 - frac * (b0 - t0)
}

/// Mapeia coordenada Y no gráfico de EQ de volta para ganho (`-24..=+24 dB`).
fn eq_y_to_db(y: f32, top: f32, bottom: f32) -> f32 {
    if !y.is_finite() || !top.is_finite() || !bottom.is_finite() || bottom - top <= 1e-6 {
        return 0.0;
    }
    let frac = ((bottom - y) / (bottom - top)).clamp(0.0, 1.0);
    (-EQ_MAX_DB + frac * 2.0 * EQ_MAX_DB).clamp(-EQ_MAX_DB, EQ_MAX_DB)
}

/// Contribuição individual em dB de cada banda (Low Shelf, Peaking, High Shelf).
fn eq_band_responses_db(hz: f32, eq: EqBands) -> [f32; 3] {
    let f = if hz.is_finite() {
        hz.clamp(EQ_MIN_HZ, EQ_MAX_HZ)
    } else {
        1000.0
    };
    let lf = if eq.low_f.is_finite() {
        eq.low_f.clamp(EQ_MIN_HZ, 4000.0)
    } else {
        100.0
    };
    let lg = if eq.low_g.is_finite() {
        eq.low_g.clamp(-EQ_MAX_DB, EQ_MAX_DB)
    } else {
        0.0
    };
    let mf = if eq.mid_f.is_finite() {
        eq.mid_f.clamp(EQ_MIN_HZ, EQ_MAX_HZ)
    } else {
        1000.0
    };
    let mg = if eq.mid_g.is_finite() {
        eq.mid_g.clamp(-EQ_MAX_DB, EQ_MAX_DB)
    } else {
        0.0
    };
    let mq = if eq.mid_q.is_finite() {
        eq.mid_q.clamp(0.1, 10.0)
    } else {
        1.0
    };
    let hf = if eq.high_f.is_finite() {
        eq.high_f.clamp(200.0, EQ_MAX_HZ)
    } else {
        8000.0
    };
    let hg = if eq.high_g.is_finite() {
        eq.high_g.clamp(-EQ_MAX_DB, EQ_MAX_DB)
    } else {
        0.0
    };

    let low_ratio = (f / lf).clamp(1e-4, 1e4);
    let low_db = lg / (1.0 + low_ratio * low_ratio);

    let oct = (f / mf).ln() / std::f32::consts::LN_2;
    let bw = (1.0 / mq).clamp(0.1, 6.0);
    let mid_db = mg * (-0.5 * (oct / (0.65 * bw)).powi(2)).exp();

    let high_ratio = (hf / f).clamp(1e-4, 1e4);
    let high_db = hg / (1.0 + high_ratio * high_ratio);

    [low_db, mid_db, high_db]
}

/// Resposta composta em dB do EQ Paramétrico de 3 bandas.
fn parametric_eq_response_db(hz: f32, eq: EqBands) -> f32 {
    let [a, b, c] = eq_band_responses_db(hz, eq);
    (a + b + c).clamp(-EQ_MAX_DB, EQ_MAX_DB)
}

/// Gráfico interativo de resposta de frequência para `FxKind::ParametricEq`
/// inspirado no *Modern Equalizer* do VEGAS Pro 2026: grade logarítmica
/// `20 Hz–20 kHz`, preenchimento por banda, curva composta branca e nós
/// coloridos arrastáveis (duplo clique zera o ganho da banda).
fn parametric_eq_graph_ui(
    ui: &mut egui::Ui,
    fx: &mut FxInstance,
    specs: &[ParamSpec],
    local_t: Ticks,
    tol: Ticks,
    theme: &crate::theme::ThemeColors,
    lang: Language,
) -> bool {
    if fx.params.len() < 7 || specs.len() < 7 {
        return false;
    }
    let mut low_f = fx.params[0].eval(local_t);
    let mut low_g = fx.params[1].eval(local_t);
    let mut mid_f = fx.params[2].eval(local_t);
    let mut mid_g = fx.params[3].eval(local_t);
    let mid_q = fx.params[4].eval(local_t);
    let mut high_f = fx.params[5].eval(local_t);
    let mut high_g = fx.params[6].eval(local_t);

    let w = ui.available_width().clamp(220.0, 560.0);
    let h = 166.0_f32;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click_and_drag());
    let plot = Rect::from_min_max(
        pos2(rect.left() + 34.0, rect.top() + 8.0),
        pos2(rect.right() - 8.0, rect.bottom() - 18.0),
    );
    let drag_id = ui.make_persistent_id(("eq_drag_band", fx.id));
    let mut active_band: Option<usize> = ui.data(|d| d.get_temp(drag_id));
    let mut changed = false;

    let band_colors = [
        Color32::from_rgb(232, 82, 82),  // Graves (Low Shelf)
        Color32::from_rgb(112, 214, 92), // Médios (Peaking)
        Color32::from_rgb(76, 178, 240), // Agudos (High Shelf)
    ];
    let band_names = [tr(lang, "Graves"), tr(lang, "Médios"), tr(lang, "Agudos")];
    let nodes = [
        (
            eq_freq_to_x(low_f, plot.left(), plot.right()),
            eq_db_to_y(low_g, plot.top(), plot.bottom()),
        ),
        (
            eq_freq_to_x(mid_f, plot.left(), plot.right()),
            eq_db_to_y(mid_g, plot.top(), plot.bottom()),
        ),
        (
            eq_freq_to_x(high_f, plot.left(), plot.right()),
            eq_db_to_y(high_g, plot.top(), plot.bottom()),
        ),
    ];

    if resp.drag_started() {
        if let Some(pos) = resp.interact_pointer_pos() {
            active_band = nodes
                .iter()
                .enumerate()
                .map(|(i, &(nx, ny))| (i, (nx - pos.x).hypot(ny - pos.y)))
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .filter(|(_, d)| *d <= 18.0)
                .map(|(i, _)| i);
            ui.data_mut(|d| d.insert_temp(drag_id, active_band));
        }
    }
    if resp.dragged() {
        if let (Some(bi), Some(pos)) = (active_band, resp.interact_pointer_pos()) {
            let new_f = eq_x_to_freq(pos.x, plot.left(), plot.right());
            let new_g = eq_y_to_db(pos.y, plot.top(), plot.bottom());
            match bi {
                0 => {
                    low_f = new_f.clamp(specs[0].min, specs[0].max);
                    low_g = new_g.clamp(specs[1].min, specs[1].max);
                    fx.params[0].edit_at(local_t, low_f, tol);
                    fx.params[1].edit_at(local_t, low_g, tol);
                    changed = true;
                }
                1 => {
                    mid_f = new_f.clamp(specs[2].min, specs[2].max);
                    mid_g = new_g.clamp(specs[3].min, specs[3].max);
                    fx.params[2].edit_at(local_t, mid_f, tol);
                    fx.params[3].edit_at(local_t, mid_g, tol);
                    changed = true;
                }
                2 => {
                    high_f = new_f.clamp(specs[5].min, specs[5].max);
                    high_g = new_g.clamp(specs[6].min, specs[6].max);
                    fx.params[5].edit_at(local_t, high_f, tol);
                    fx.params[6].edit_at(local_t, high_g, tol);
                    changed = true;
                }
                _ => {}
            }
        }
    }
    if resp.drag_stopped() {
        ui.data_mut(|d| d.insert_temp::<Option<usize>>(drag_id, None));
    }
    if resp.double_clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            if let Some((bi, _)) = nodes
                .iter()
                .enumerate()
                .map(|(i, &(nx, ny))| (i, (nx - pos.x).hypot(ny - pos.y)))
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .filter(|(_, d)| *d <= 18.0)
            {
                let g_idx = match bi {
                    0 => 1,
                    1 => 3,
                    _ => 6,
                };
                fx.params[g_idx].edit_at(local_t, 0.0, tol);
                changed = true;
            }
        }
    }

    if ui.is_rect_visible(rect) {
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 2.0, Color32::from_rgb(16, 17, 20));
        p.rect_stroke(
            rect,
            2.0,
            Stroke::new(1.0_f32, theme.border),
            StrokeKind::Inside,
        );

        let grid_col = Color32::from_rgba_unmultiplied(140, 145, 155, 34);
        let font = egui::FontId::monospace(8.0);
        // Grade vertical logarítmica de frequência
        for hz in [
            30.0_f32, 50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10000.0, 15000.0,
        ] {
            let x = eq_freq_to_x(hz, plot.left(), plot.right());
            p.line_segment(
                [pos2(x, plot.top()), pos2(x, plot.bottom())],
                Stroke::new(1.0_f32, grid_col),
            );
        }
        for (hz, lbl) in [
            (100.0_f32, "100 Hz"),
            (1000.0, "1000 Hz"),
            (10000.0, "10000 Hz"),
        ] {
            let x = eq_freq_to_x(hz, plot.left(), plot.right());
            p.text(
                pos2(x, rect.bottom() - 8.0),
                egui::Align2::CENTER_CENTER,
                lbl,
                font.clone(),
                theme.text_muted,
            );
        }

        // Grade horizontal de ganho em dB
        for db in [-18, -12, -6, 0, 6, 12, 18] {
            let y = eq_db_to_y(db as f32, plot.top(), plot.bottom());
            let stroke = if db == 0 {
                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(200, 205, 215, 95))
            } else {
                Stroke::new(1.0_f32, grid_col)
            };
            p.line_segment([pos2(plot.left(), y), pos2(plot.right(), y)], stroke);
            p.text(
                pos2(plot.left() - 4.0, y),
                egui::Align2::RIGHT_CENTER,
                format!("{db:+} dB"),
                font.clone(),
                theme.text_muted,
            );
        }

        let samples: usize = 96;
        let zero_y = eq_db_to_y(0.0, plot.top(), plot.bottom());
        let mut sum_pts = Vec::with_capacity(samples + 1);
        let mut band_pts = [
            Vec::with_capacity(samples + 1),
            Vec::with_capacity(samples + 1),
            Vec::with_capacity(samples + 1),
        ];
        let eq_bands = EqBands {
            low_f,
            low_g,
            mid_f,
            mid_g,
            mid_q,
            high_f,
            high_g,
        };
        for s in 0..=samples {
            let x = plot.left() + (s as f32 / samples as f32) * plot.width();
            let hz = eq_x_to_freq(x, plot.left(), plot.right());
            let b = eq_band_responses_db(hz, eq_bands);
            for (pts, &db) in band_pts.iter_mut().zip(&b) {
                pts.push(pos2(x, eq_db_to_y(db, plot.top(), plot.bottom())));
            }
            let sum_db = parametric_eq_response_db(hz, eq_bands);
            sum_pts.push(pos2(x, eq_db_to_y(sum_db, plot.top(), plot.bottom())));
        }

        // Preenchimento translúcido por banda entre a curva e a linha 0 dB
        for (bi, pts) in band_pts.iter().enumerate() {
            let col = band_colors[bi];
            let fill = Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 36);
            for w_pair in pts.windows(2) {
                let a = w_pair[0];
                let b = w_pair[1];
                if (a.y - zero_y).abs() < 0.5 && (b.y - zero_y).abs() < 0.5 {
                    continue;
                }
                p.add(egui::Shape::convex_polygon(
                    vec![pos2(a.x, zero_y), a, b, pos2(b.x, zero_y)],
                    fill,
                    Stroke::NONE,
                ));
            }
            p.add(egui::Shape::line(
                pts.clone(),
                Stroke::new(1.0_f32, col.gamma_multiply(0.55)),
            ));
        }

        // Curva composta branca de destaque
        p.add(egui::Shape::line(
            sum_pts,
            Stroke::new(2.0_f32, Color32::from_rgb(240, 242, 248)),
        ));

        // Nós coloridos arrastáveis de cada banda
        let live_nodes = [(low_f, low_g), (mid_f, mid_g), (high_f, high_g)];
        for (bi, &(bf, bg)) in live_nodes.iter().enumerate() {
            let c = pos2(
                eq_freq_to_x(bf, plot.left(), plot.right()),
                eq_db_to_y(bg, plot.top(), plot.bottom()),
            );
            let col = band_colors[bi];
            let is_active = active_band == Some(bi);
            p.circle_filled(
                c,
                if is_active { 6.0 } else { 5.0 },
                Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 210),
            );
            p.circle_stroke(
                c,
                if is_active { 6.0 } else { 5.0 },
                Stroke::new(1.5_f32, Color32::WHITE),
            );
            p.text(
                pos2(c.x, (c.y - 11.0).max(plot.top() + 6.0)),
                egui::Align2::CENTER_CENTER,
                band_names[bi],
                egui::FontId::proportional(9.0),
                col,
            );
        }
    }

    let _ = resp.on_hover_text(tr(
        lang,
        "Arraste os pontos para ajustar frequência e ganho; duplo clique zera o ganho",
    ));
    changed
}
