//! Renderizador em alta resolução de capturas (*prints*) da timeline em PNG.
//!
//! Suporta quatro escopos:
//! - Visão atual da timeline (`VisibleRange`);
//! - Projeto inteiro / sequência ativa (`EntireProject`);
//! - Todas as sequências do projeto em lote (`AllSequences`);
//! - Região de loop selecionada (`LoopRegion`).
//!
//! Desenha cabeçalhos de trilha, régua SMPTE com marcadores e regiões,
//! eventos de vídeo (com miniaturas opcionais), eventos de áudio (com formas
//! de onda reais a partir de `AudioData::peaks`), curvas de fade e crossfade
//! em resolução até 4× / 8K, com limites rígidos de memória (`AGENTS.md` §0.4).

use crate::media::audio::PEAK_BLOCK;
use crate::media::{AudioData, MediaCache};
use crate::model::{Event, Marker, Project, Region, Sequence, Track, TrackKind};
use ab_glyph::{point, Font, FontArc, PxScale, ScaleFont};
use image::{Rgba, RgbaImage};
use neoveg_common::error::NeovegError;
use neoveg_common::time::{format_ticks, FrameRate, Ticks, TimeFormat, TICKS_PER_SEC};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

const EMBEDDED_FONT_BYTES: &[u8] = include_bytes!("../../../assets/fonts/NotoSans-Regular.ttf");

/// Limite máximo de pixels por imagem (64 MP ≈ 256 MiB RGBA, AGENTS.md §0.4).
pub const MAX_SNAPSHOT_PIXELS: u64 = 64_000_000;
/// Dimensão máxima em qualquer eixo (px).
pub const MAX_SNAPSHOT_DIM: u32 = 16_384;

/// Escopo temporal / estrutural da captura da timeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TimelineSnapshotScope {
    /// Trecho atualmente visível na timeline (respeitando scroll e largura da viewport).
    VisibleRange,
    /// Toda a duração da sequência ativa (`0..duração`).
    #[default]
    EntireProject,
    /// Todas as sequências do projeto (um PNG por sequência na pasta escolhida).
    AllSequences,
    /// Apenas a região de loop selecionada (`loop_start..loop_end`).
    LoopRegion,
}

/// Controle de zoom aplicado ao renderizar a captura.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum TimelineSnapshotZoom {
    /// Ajusta automaticamente o zoom para enquadrar todo o intervalo escolhido na largura alvo.
    #[default]
    AutoFit,
    /// Mantém o zoom atual da timeline (`px/s`).
    CurrentTimeline,
    /// Zoom personalizado em pixels lógicos por segundo (`2.0..=2000.0`).
    CustomPxPerSec(f32),
}

/// Nível de resolução / nitidez da imagem PNG gerada.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TimelineSnapshotQuality {
    /// 1× (base 1920 px).
    Standard1x,
    /// 2× (alta nitidez / 4K — 3840 px).
    High2x,
    /// 3× (ultra — 5760 px).
    Ultra3x,
    /// 4× (melhor resolução / 8K — 7680 px).
    #[default]
    Best4x,
}

impl TimelineSnapshotQuality {
    pub const ALL: [Self; 4] = [Self::Standard1x, Self::High2x, Self::Ultra3x, Self::Best4x];

    pub const fn scale(self) -> f32 {
        match self {
            Self::Standard1x => 1.0,
            Self::High2x => 2.0,
            Self::Ultra3x => 3.0,
            Self::Best4x => 4.0,
        }
    }

    pub const fn target_width_px(self) -> u32 {
        match self {
            Self::Standard1x => 1920,
            Self::High2x => 3840,
            Self::Ultra3x => 5760,
            Self::Best4x => 7680,
        }
    }
}

/// Paleta cromática usada pelo renderizador de captura (alinhada ao tema ativo).
#[derive(Clone, Copy, Debug)]
pub struct SnapshotPalette {
    pub bg: [u8; 4],
    pub header_bg: [u8; 4],
    pub ruler_bg: [u8; 4],
    pub lane_even: [u8; 4],
    pub lane_odd: [u8; 4],
    pub grid_line: [u8; 4],
    pub border: [u8; 4],
    pub text_primary: [u8; 4],
    pub text_muted: [u8; 4],
    pub marker: [u8; 4],
    pub region: [u8; 4],
    pub loop_band: [u8; 4],
    pub playhead: [u8; 4],
    pub fade: [u8; 4],
    pub crossfade: [u8; 4],
}

impl Default for SnapshotPalette {
    fn default() -> Self {
        // Paleta padrão VEGAS Escuro
        Self {
            bg: [24, 24, 27, 255],
            header_bg: [34, 34, 38, 255],
            ruler_bg: [40, 40, 45, 255],
            lane_even: [32, 32, 36, 255],
            lane_odd: [26, 26, 30, 255],
            grid_line: [46, 46, 52, 255],
            border: [68, 68, 76, 255],
            text_primary: [236, 236, 240, 255],
            text_muted: [165, 165, 175, 255],
            marker: [235, 152, 36, 255],
            region: [58, 178, 112, 255],
            loop_band: [56, 130, 224, 52],
            playhead: [255, 214, 72, 255],
            fade: [255, 232, 128, 255],
            crossfade: [92, 176, 255, 255],
        }
    }
}

/// Opções completas da captura em alta resolução da timeline.
#[derive(Clone, Debug)]
pub struct TimelineSnapshotOptions {
    pub scope: TimelineSnapshotScope,
    pub zoom: TimelineSnapshotZoom,
    pub quality: TimelineSnapshotQuality,
    pub show_video_tracks: bool,
    pub show_audio_tracks: bool,
    pub show_headers: bool,
    pub show_ruler_and_markers: bool,
    pub show_video_thumbnails: bool,
    pub show_fades_and_crossfades: bool,
    /// Intervalo visível atual da timeline (`scroll_x..scroll_x + visible_dur`), usado em `VisibleRange`.
    pub visible_start: Ticks,
    pub visible_end: Ticks,
    /// Zoom atual da timeline em pixels lógicos por segundo.
    pub current_px_per_sec: f32,
    /// Posição atual do playhead.
    pub cursor: Ticks,
    /// Formato de exibição de timecode na régua.
    pub time_format: TimeFormat,
    pub palette: SnapshotPalette,
}

impl Default for TimelineSnapshotOptions {
    fn default() -> Self {
        Self {
            scope: TimelineSnapshotScope::EntireProject,
            zoom: TimelineSnapshotZoom::AutoFit,
            quality: TimelineSnapshotQuality::Best4x,
            show_video_tracks: true,
            show_audio_tracks: true,
            show_headers: true,
            show_ruler_and_markers: true,
            show_video_thumbnails: true,
            show_fades_and_crossfades: true,
            visible_start: Ticks::ZERO,
            visible_end: Ticks::from_secs_i64(10),
            current_px_per_sec: 100.0,
            cursor: Ticks::ZERO,
            time_format: TimeFormat::SmpteDrop,
            palette: SnapshotPalette::default(),
        }
    }
}

/// Metadados calculados antes de renderizar (para prévia de dimensões na UI).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapshotPlan {
    pub width_px: u32,
    pub height_px: u32,
    pub start: Ticks,
    pub end: Ticks,
    pub px_per_sec_final: f32,
    pub scale: f32,
    pub visible_tracks: usize,
}

struct SequenceView<'a> {
    name: String,
    tracks: &'a [Track],
    markers: &'a [Marker],
    regions: &'a [Region],
    loop_region: Option<(Ticks, Ticks)>,
    cursor: Ticks,
}

fn snapshot_font() -> Option<FontArc> {
    static FONT: OnceLock<Option<FontArc>> = OnceLock::new();
    FONT.get_or_init(|| {
        FontArc::try_from_slice(EMBEDDED_FONT_BYTES)
            .ok()
            .or_else(crate::media::generate::system_font)
    })
    .clone()
}

fn filter_tracks<'a>(
    tracks: &'a [Track],
    opts: &TimelineSnapshotOptions,
) -> Vec<(usize, &'a Track)> {
    tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| match t.kind {
            TrackKind::Video => opts.show_video_tracks,
            TrackKind::Audio => opts.show_audio_tracks,
        })
        .collect()
}

fn sequence_duration(tracks: &[Track], markers: &[Marker], regions: &[Region]) -> Ticks {
    let mut end = Ticks::ZERO;
    for tr in tracks {
        for ev in &tr.events {
            end = end.max(ev.end());
        }
    }
    for m in markers {
        end = end.max(m.t);
    }
    for r in regions {
        end = end.max(r.end);
    }
    end.max(Ticks::from_secs_i64(5))
}

fn resolve_time_range(view: &SequenceView<'_>, opts: &TimelineSnapshotOptions) -> (Ticks, Ticks) {
    match opts.scope {
        TimelineSnapshotScope::VisibleRange => {
            let s = opts.visible_start.max(Ticks::ZERO);
            let e = opts.visible_end.max(s + Ticks::from_secs_i64(1));
            (s, e)
        }
        TimelineSnapshotScope::LoopRegion => {
            if let Some((a, b)) = view.loop_region {
                let s = a.min(b).max(Ticks::ZERO);
                let e = a.max(b);
                if e > s {
                    return (s, e);
                }
            }
            (
                Ticks::ZERO,
                sequence_duration(view.tracks, view.markers, view.regions),
            )
        }
        TimelineSnapshotScope::EntireProject | TimelineSnapshotScope::AllSequences => (
            Ticks::ZERO,
            sequence_duration(view.tracks, view.markers, view.regions),
        ),
    }
}

fn plan_for_view(view: &SequenceView<'_>, opts: &TimelineSnapshotOptions) -> SnapshotPlan {
    let (start, end) = resolve_time_range(view, opts);
    let dur_secs = ((end - start).as_secs_f64()).max(0.25) as f32;
    let filtered = filter_tracks(view.tracks, opts);
    let mut scale = opts.quality.scale();

    let header_logical = if opts.show_headers { 220.0_f32 } else { 0.0 };
    let top_bar_logical = 30.0_f32;
    let ruler_logical = if opts.show_ruler_and_markers {
        44.0_f32
    } else {
        0.0
    };
    let tracks_logical: f32 = if filtered.is_empty() {
        80.0
    } else {
        filtered
            .iter()
            .map(|(_, t)| {
                let h = if t.height.is_finite() {
                    t.height.clamp(44.0, 260.0)
                } else {
                    76.0
                };
                h.max(58.0)
            })
            .sum()
    };
    let total_logical_h = top_bar_logical + ruler_logical + tracks_logical + 12.0;

    let base_target_w = opts.quality.target_width_px() as f32;
    let (mut width_px, mut px_per_sec_final) = match opts.zoom {
        TimelineSnapshotZoom::AutoFit => {
            let content_w = (base_target_w - header_logical * scale).max(320.0);
            let pps = (content_w / dur_secs).clamp(1.0, 12_000.0);
            (base_target_w.round() as u32, pps)
        }
        TimelineSnapshotZoom::CurrentTimeline => {
            let base_pps = if opts.current_px_per_sec.is_finite() {
                opts.current_px_per_sec.clamp(2.0, 2000.0)
            } else {
                100.0
            };
            let pps = base_pps * scale;
            let w = (header_logical * scale + dur_secs * pps)
                .clamp(640.0, MAX_SNAPSHOT_DIM as f32)
                .round() as u32;
            let eff_pps = ((w as f32 - header_logical * scale).max(64.0) / dur_secs).max(0.5);
            (w, eff_pps)
        }
        TimelineSnapshotZoom::CustomPxPerSec(raw) => {
            let base_pps = if raw.is_finite() {
                raw.clamp(2.0, 2000.0)
            } else {
                100.0
            };
            let pps = base_pps * scale;
            let w = (header_logical * scale + dur_secs * pps)
                .clamp(640.0, MAX_SNAPSHOT_DIM as f32)
                .round() as u32;
            let eff_pps = ((w as f32 - header_logical * scale).max(64.0) / dur_secs).max(0.5);
            (w, eff_pps)
        }
    };

    let mut height_px = (total_logical_h * scale)
        .clamp(120.0, MAX_SNAPSHOT_DIM as f32)
        .round() as u32;
    width_px = width_px.clamp(320, MAX_SNAPSHOT_DIM);

    // Garante orçamento seguro de memória (§0.4): reduz escala uniformemente se exceder MAX_SNAPSHOT_PIXELS.
    let pixels = u64::from(width_px).saturating_mul(u64::from(height_px));
    if pixels > MAX_SNAPSHOT_PIXELS {
        let ratio = (MAX_SNAPSHOT_PIXELS as f64 / pixels as f64).sqrt() as f32;
        scale = (scale * ratio).max(0.5);
        width_px = ((width_px as f32) * ratio)
            .clamp(320.0, MAX_SNAPSHOT_DIM as f32)
            .round() as u32;
        height_px = ((height_px as f32) * ratio)
            .clamp(120.0, MAX_SNAPSHOT_DIM as f32)
            .round() as u32;
        px_per_sec_final =
            ((width_px as f32 - header_logical * scale).max(64.0) / dur_secs).max(0.5);
    }

    SnapshotPlan {
        width_px,
        height_px,
        start,
        end,
        px_per_sec_final,
        scale,
        visible_tracks: filtered.len(),
    }
}

/// Calcula o plano (dimensões em pixels e intervalo) para a sequência ativa antes de exportar.
pub fn preview_plan(project: &Project, opts: &TimelineSnapshotOptions) -> SnapshotPlan {
    let view = active_sequence_view(project, opts.cursor);
    plan_for_view(&view, opts)
}

fn active_sequence_view(project: &Project, cursor: Ticks) -> SequenceView<'_> {
    let name = project
        .active_sequence_name
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Sequência 01")
        .to_string();
    SequenceView {
        name,
        tracks: &project.tracks,
        markers: &project.markers,
        regions: &project.regions,
        loop_region: project.loop_region,
        cursor,
    }
}

fn inactive_sequence_view(seq: &Sequence) -> SequenceView<'_> {
    let name = if seq.name.trim().is_empty() {
        "Sequência".to_string()
    } else {
        seq.name.clone()
    };
    SequenceView {
        name,
        tracks: &seq.tracks,
        markers: &seq.markers,
        regions: &seq.regions,
        loop_region: seq.loop_region,
        cursor: seq.cursor,
    }
}

/// Blenda uma cor RGBA sobre o pixel `(x, y)` com checagem de limites.
#[inline]
fn blend_px(img: &mut RgbaImage, x: i32, y: i32, col: [u8; 4]) {
    if x < 0 || y < 0 {
        return;
    }
    let (ux, uy) = (x as u32, y as u32);
    if ux >= img.width() || uy >= img.height() || col[3] == 0 {
        return;
    }
    if col[3] == 255 {
        img.put_pixel(ux, uy, Rgba(col));
        return;
    }
    let dst = img.get_pixel_mut(ux, uy);
    let sa = u32::from(col[3]);
    let ia = 255 - sa;
    dst[0] = ((u32::from(col[0]) * sa + u32::from(dst[0]) * ia) / 255) as u8;
    dst[1] = ((u32::from(col[1]) * sa + u32::from(dst[1]) * ia) / 255) as u8;
    dst[2] = ((u32::from(col[2]) * sa + u32::from(dst[2]) * ia) / 255) as u8;
    dst[3] = 255;
}

fn fill_rect(img: &mut RgbaImage, x0: i32, y0: i32, x1: i32, y1: i32, col: [u8; 4]) {
    if col[3] == 0 {
        return;
    }
    let min_x = x0.max(0).min(img.width() as i32);
    let max_x = x1.max(0).min(img.width() as i32);
    let min_y = y0.max(0).min(img.height() as i32);
    let max_y = y1.max(0).min(img.height() as i32);
    if min_x >= max_x || min_y >= max_y {
        return;
    }
    for y in min_y..max_y {
        for x in min_x..max_x {
            blend_px(img, x, y, col);
        }
    }
}

fn stroke_rect(img: &mut RgbaImage, x0: i32, y0: i32, x1: i32, y1: i32, thick: i32, col: [u8; 4]) {
    let t = thick.max(1);
    fill_rect(img, x0, y0, x1, y0 + t, col);
    fill_rect(img, x0, y1 - t, x1, y1, col);
    fill_rect(img, x0, y0, x0 + t, y1, col);
    fill_rect(img, x1 - t, y0, x1, y1, col);
}

fn draw_line(img: &mut RgbaImage, x0: f32, y0: f32, x1: f32, y1: f32, thick: i32, col: [u8; 4]) {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let steps = dx.abs().max(dy.abs()).ceil().min(20_000.0) as i32;
    let half = (thick.max(1) - 1) / 2;
    if steps <= 0 {
        fill_rect(
            img,
            x0.round() as i32 - half,
            y0.round() as i32 - half,
            x0.round() as i32 - half + thick.max(1),
            y0.round() as i32 - half + thick.max(1),
            col,
        );
        return;
    }
    for i in 0..=steps {
        let k = i as f32 / steps as f32;
        let px = (x0 + dx * k).round() as i32;
        let py = (y0 + dy * k).round() as i32;
        for oy in -half..=half {
            for ox in -half..=half {
                blend_px(img, px + ox, py + oy, col);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_text(
    img: &mut RgbaImage,
    font: Option<&FontArc>,
    text: &str,
    x0: f32,
    y_top: f32,
    max_x: f32,
    px_size: f32,
    col: [u8; 4],
) {
    let Some(font) = font else {
        return;
    };
    if text.is_empty() || !px_size.is_finite() || px_size < 4.0 || max_x <= x0 + 2.0 {
        return;
    }
    let scale = PxScale::from(px_size);
    let sf = font.as_scaled(scale);
    let baseline = y_top + sf.ascent();
    let mut x = x0;
    let mut prev = None;
    for ch in text.chars() {
        if ch.is_control() {
            continue;
        }
        let gid = font.glyph_id(ch);
        if let Some(p) = prev {
            x += sf.kern(p, gid);
        }
        let adv = sf.h_advance(gid);
        if x + adv > max_x {
            break;
        }
        let g = gid.with_scale_and_position(scale, point(x, baseline));
        x += adv;
        prev = Some(gid);
        if let Some(og) = font.outline_glyph(g) {
            let b = og.px_bounds();
            og.draw(|gx, gy, cov| {
                let a = (cov * f32::from(col[3])).round().clamp(0.0, 255.0) as u8;
                if a == 0 {
                    return;
                }
                let px = b.min.x as i32 + gx as i32;
                let py = b.min.y as i32 + gy as i32;
                if (px as f32) < max_x {
                    blend_px(img, px, py, [col[0], col[1], col[2], a]);
                }
            });
        }
    }
}

fn choose_ruler_step_secs(px_per_sec: f32, scale: f32) -> f64 {
    let min_label_gap = 110.0 * scale;
    let candidates = [
        0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0, 3600.0,
    ];
    for &step in &candidates {
        if (step as f32) * px_per_sec >= min_label_gap {
            return step;
        }
    }
    3600.0
}

fn mix_rgb(a: [u8; 3], b: [u8; 3], k: f32) -> [u8; 4] {
    let k = k.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| (f32::from(x) * (1.0 - k) + f32::from(y) * k).round() as u8;
    [mix(a[0], b[0]), mix(a[1], b[1]), mix(a[2], b[2]), 255]
}

#[allow(clippy::too_many_arguments)]
fn draw_waveform_in_event(
    img: &mut RgbaImage,
    audio: &AudioData,
    ev: &Event,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    start: Ticks,
    header_w: f32,
    pps: f32,
    wave_col: [u8; 4],
    center_col: [u8; 4],
) {
    if audio.peaks.is_empty() || audio.sample_rate == 0 || x1 <= x0 + 1 || y1 <= y0 + 2 {
        return;
    }
    let mid_y = (y0 + y1) / 2;
    let half_h = ((y1 - y0) as f32 * 0.44).max(1.0);
    fill_rect(img, x0, mid_y, x1, mid_y + 1, center_col);

    let rate = ev.rate.as_f64().clamp(0.05, 16.0);
    let sr = f64::from(audio.sample_rate);
    let blk = PEAK_BLOCK as f64;
    let max_idx = audio.peaks.len().saturating_sub(1);

    for x in x0..x1 {
        let t0 = start.as_secs_f64() + ((x as f32 - header_w) / pps) as f64;
        let t1 = start.as_secs_f64() + (((x + 1) as f32 - header_w) / pps) as f64;
        let ev_s = ev.start.as_secs_f64();
        let off_s = ev.offset.as_secs_f64();
        let m0 = ((t0 - ev_s) * rate + off_s).max(0.0);
        let m1 = ((t1 - ev_s) * rate + off_s).max(m0);
        let idx0 = ((m0 * sr / blk).floor() as usize).min(max_idx);
        let idx1 = ((m1 * sr / blk).ceil() as usize).clamp(idx0, max_idx);
        let mut lo = 0.0_f32;
        let mut hi = 0.0_f32;
        for idx in idx0..=idx1 {
            if let Some(&(pmin, pmax)) = audio.peaks.get(idx) {
                lo = lo.min(pmin);
                hi = hi.max(pmax);
            }
        }
        let top_y = (mid_y as f32 - hi.clamp(0.0, 1.0) * half_h).round() as i32;
        let bot_y = (mid_y as f32 - lo.clamp(-1.0, 0.0) * half_h).round() as i32;
        fill_rect(
            img,
            x,
            top_y.min(mid_y),
            x + 1,
            bot_y.max(mid_y + 1),
            wave_col,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_video_thumbs_in_event(
    img: &mut RgbaImage,
    project: &Project,
    media: Option<&MediaCache>,
    ev: &Event,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
) {
    let Some(cache) = media else {
        return;
    };
    let h = y1 - y0;
    let w = x1 - x0;
    if h < 18 || w < 24 {
        return;
    }
    let Some(item) = project.media(ev.media_id) else {
        return;
    };
    if !item.has_video {
        return;
    }
    let thumb_w = ((h as f32) * (16.0 / 9.0)).round() as i32;
    if thumb_w < 16 {
        return;
    }
    let count = ((w as u32).div_ceil(thumb_w as u32)).clamp(1, 64) as i32;
    let max_dim = (thumb_w.max(h) as u32).clamp(32, 320);
    for i in 0..count {
        let tx0 = x0 + i * thumb_w;
        if tx0 >= x1 {
            break;
        }
        let frac = if count <= 1 {
            0.5
        } else {
            i as f64 / (count - 1) as f64
        };
        let t_media = Ticks(ev.offset.0.saturating_add(
            ((ev.length.0 as f64) * frac * ev.rate.as_f64().clamp(0.05, 16.0)) as i64,
        ));
        let Some(th) = cache.thumbnail_at(item, t_media, max_dim) else {
            continue;
        };
        let tw = th.width();
        let th_h = th.height();
        if tw == 0 || th_h == 0 {
            continue;
        }
        let draw_w = thumb_w.min(x1 - tx0);
        for dy in 0..h {
            let sy = ((dy as u64 * u64::from(th_h)) / (h as u64).max(1)) as u32;
            for dx in 0..draw_w {
                let sx = ((dx as u64 * u64::from(tw)) / (thumb_w as u64).max(1)) as u32;
                let p = th.get_pixel(sx.min(tw - 1), sy.min(th_h - 1));
                blend_px(img, tx0 + dx, y0 + dy, [p[0], p[1], p[2], 215]);
            }
        }
    }
}

fn render_sequence_view(
    project: &Project,
    view: &SequenceView<'_>,
    media: Option<&MediaCache>,
    opts: &TimelineSnapshotOptions,
) -> (RgbaImage, SnapshotPlan) {
    let plan = plan_for_view(view, opts);
    let pal = opts.palette;
    let s = plan.scale;
    let pps = plan.px_per_sec_final;
    let mut img = RgbaImage::from_pixel(plan.width_px, plan.height_px, Rgba(pal.bg));
    let font = snapshot_font();
    let audio_map: HashMap<_, Arc<AudioData>> =
        media.map(MediaCache::audio_map).unwrap_or_default();

    let header_w = if opts.show_headers {
        (220.0 * s).round()
    } else {
        0.0
    };
    let top_bar_h = (30.0 * s).round() as i32;
    let ruler_h = if opts.show_ruler_and_markers {
        (44.0 * s).round() as i32
    } else {
        0
    };
    let tracks_y0 = top_bar_h + ruler_h;
    let time_to_x = |t: Ticks| -> f32 { header_w + ((t - plan.start).as_secs_f64() as f32) * pps };

    // 1. Barra de título superior com nome da sequência, intervalo e resolução
    fill_rect(
        &mut img,
        0,
        0,
        plan.width_px as i32,
        top_bar_h,
        pal.header_bg,
    );
    fill_rect(
        &mut img,
        0,
        top_bar_h - (1.0 * s).max(1.0) as i32,
        plan.width_px as i32,
        top_bar_h,
        pal.border,
    );
    let fps: FrameRate = project.settings.fps;
    let sr = project.settings.sample_rate.max(8000);
    let start_s = format_ticks(plan.start, fps, sr, opts.time_format);
    let end_s = format_ticks(plan.end, fps, sr, opts.time_format);
    let title = format!(
        "Neoveg  •  {}  •  {} → {}  ({}×{} px)",
        view.name, start_s, end_s, plan.width_px, plan.height_px
    );
    draw_text(
        &mut img,
        font.as_ref(),
        &title,
        10.0 * s,
        7.0 * s,
        plan.width_px as f32 - 10.0 * s,
        14.0 * s,
        pal.text_primary,
    );

    // 2. Régua SMPTE, marcadores e regiões
    if opts.show_ruler_and_markers {
        fill_rect(
            &mut img,
            0,
            top_bar_h,
            plan.width_px as i32,
            tracks_y0,
            pal.ruler_bg,
        );
        fill_rect(
            &mut img,
            0,
            tracks_y0 - (1.0 * s).max(1.0) as i32,
            plan.width_px as i32,
            tracks_y0,
            pal.border,
        );
        if opts.show_headers {
            fill_rect(
                &mut img,
                0,
                top_bar_h,
                header_w as i32,
                tracks_y0,
                pal.header_bg,
            );
            draw_text(
                &mut img,
                font.as_ref(),
                &fps.label(),
                10.0 * s,
                top_bar_h as f32 + 14.0 * s,
                header_w - 8.0 * s,
                11.0 * s,
                pal.text_muted,
            );
        }

        // Destaque da região de loop na régua
        if let Some((la, lb)) = view.loop_region {
            let ls = la.min(lb);
            let le = la.max(lb);
            if le > ls {
                let lx0 = time_to_x(ls).max(header_w) as i32;
                let lx1 = time_to_x(le).min(plan.width_px as f32) as i32;
                fill_rect(
                    &mut img,
                    lx0,
                    top_bar_h,
                    lx1,
                    top_bar_h + (8.0 * s).round() as i32,
                    [pal.loop_band[0], pal.loop_band[1], pal.loop_band[2], 210],
                );
            }
        }

        // Regiões
        let reg_y = top_bar_h + (3.0 * s).round() as i32;
        let reg_h = (13.0 * s).round() as i32;
        for r in view.regions {
            let rx0 = time_to_x(r.start).max(header_w) as i32;
            let rx1 = time_to_x(r.end).min(plan.width_px as f32) as i32;
            if rx1 > rx0 + 1 {
                fill_rect(&mut img, rx0, reg_y, rx1, reg_y + reg_h, pal.region);
                if !r.label.is_empty() {
                    draw_text(
                        &mut img,
                        font.as_ref(),
                        &r.label,
                        rx0 as f32 + 4.0 * s,
                        reg_y as f32 + 1.0 * s,
                        rx1 as f32 - 3.0 * s,
                        10.0 * s,
                        [12, 16, 14, 255],
                    );
                }
            }
        }

        // Ticks de tempo + linhas de grade
        let step_secs = choose_ruler_step_secs(pps, s);
        let step_ticks = ((step_secs * TICKS_PER_SEC as f64).round() as i64).max(1);
        let first_idx = (plan.start.0 / step_ticks).max(0);
        let max_steps = 4096i64;
        let tick_y_base = tracks_y0;
        let tick_h = (10.0 * s).round() as i32;
        for n in 0..max_steps {
            let t = Ticks(first_idx.saturating_add(n).saturating_mul(step_ticks));
            if t > plan.end {
                break;
            }
            let x = time_to_x(t).round() as i32;
            if (x as f32) < header_w || x >= plan.width_px as i32 {
                continue;
            }
            fill_rect(
                &mut img,
                x,
                tick_y_base - tick_h,
                x + (1.0 * s).max(1.0) as i32,
                tick_y_base,
                pal.text_muted,
            );
            fill_rect(
                &mut img,
                x,
                tracks_y0,
                x + 1,
                plan.height_px as i32,
                pal.grid_line,
            );
            let tc = format_ticks(t, fps, sr, opts.time_format);
            draw_text(
                &mut img,
                font.as_ref(),
                &tc,
                x as f32 + 4.0 * s,
                top_bar_h as f32 + 18.0 * s,
                (x as f32) + 120.0 * s,
                11.0 * s,
                pal.text_primary,
            );
        }

        // Marcadores
        for (mi, m) in view.markers.iter().enumerate() {
            let mx = time_to_x(m.t).round() as i32;
            if (mx as f32) < header_w || mx >= plan.width_px as i32 {
                continue;
            }
            fill_rect(
                &mut img,
                mx,
                top_bar_h,
                mx + (2.0 * s).max(1.0) as i32,
                plan.height_px as i32,
                [pal.marker[0], pal.marker[1], pal.marker[2], 145],
            );
            let tag = if m.label.is_empty() {
                format!("{}", mi + 1)
            } else {
                format!("{} {}", mi + 1, m.label)
            };
            let tag_w = ((tag.chars().count().min(18) as f32) * 6.5 * s + 10.0 * s) as i32;
            fill_rect(
                &mut img,
                mx,
                reg_y,
                (mx + tag_w).min(plan.width_px as i32),
                reg_y + reg_h,
                pal.marker,
            );
            draw_text(
                &mut img,
                font.as_ref(),
                &tag,
                mx as f32 + 3.0 * s,
                reg_y as f32 + 1.0 * s,
                (mx + tag_w) as f32 - 2.0 * s,
                10.0 * s,
                [16, 16, 16, 255],
            );
        }
    }

    // 3. Faixas de vídeo e áudio
    let filtered = filter_tracks(view.tracks, opts);
    let mut cur_y = tracks_y0;
    for (idx, (orig_idx, tr)) in filtered.iter().enumerate() {
        let th_logical = if tr.height.is_finite() {
            tr.height.clamp(44.0, 260.0)
        } else {
            76.0
        }
        .max(58.0);
        let th = (th_logical * s).round() as i32;
        let y0 = cur_y;
        let y1 = (cur_y + th).min(plan.height_px as i32);
        let lane_bg = if idx.is_multiple_of(2) {
            pal.lane_even
        } else {
            pal.lane_odd
        };
        fill_rect(
            &mut img,
            header_w as i32,
            y0,
            plan.width_px as i32,
            y1,
            lane_bg,
        );
        fill_rect(
            &mut img,
            0,
            y1 - (1.0 * s).max(1.0) as i32,
            plan.width_px as i32,
            y1,
            pal.border,
        );

        // Cabeçalho da trilha
        if opts.show_headers {
            let hdr_w = header_w as i32;
            fill_rect(&mut img, 0, y0, hdr_w, y1 - 1, pal.header_bg);
            let bar_w = (8.0 * s).round() as i32;
            fill_rect(
                &mut img,
                0,
                y0,
                bar_w,
                y1 - 1,
                [tr.color[0], tr.color[1], tr.color[2], 255],
            );
            fill_rect(
                &mut img,
                hdr_w - (1.0 * s).max(1.0) as i32,
                y0,
                hdr_w,
                y1,
                pal.border,
            );
            let kind_tag = match tr.kind {
                TrackKind::Video => "V",
                TrackKind::Audio => "A",
            };
            let label = format!("{}  [{}] {}", orig_idx + 1, kind_tag, tr.name);
            draw_text(
                &mut img,
                font.as_ref(),
                &label,
                bar_w as f32 + 8.0 * s,
                y0 as f32 + 7.0 * s,
                header_w - 8.0 * s,
                12.5 * s,
                pal.text_primary,
            );
            let mut flags = Vec::new();
            if tr.mute {
                flags.push("M");
            }
            if tr.solo {
                flags.push("S");
            }
            if tr.locked {
                flags.push("LOCK");
            }
            let sub = match tr.kind {
                TrackKind::Video => {
                    if flags.is_empty() {
                        format!("{} ev.", tr.events.len())
                    } else {
                        format!("{}  •  {} ev.", flags.join(" "), tr.events.len())
                    }
                }
                TrackKind::Audio => {
                    let vol = if tr.volume_db.is_finite() {
                        format!("{:+.1} dB", tr.volume_db)
                    } else {
                        "0.0 dB".to_string()
                    };
                    if flags.is_empty() {
                        vol
                    } else {
                        format!("{}  •  {vol}", flags.join(" "))
                    }
                }
            };
            draw_text(
                &mut img,
                font.as_ref(),
                &sub,
                bar_w as f32 + 8.0 * s,
                y0 as f32 + 26.0 * s,
                header_w - 8.0 * s,
                10.5 * s,
                pal.text_muted,
            );
        }

        // Eventos da trilha
        let pad_y = (3.0 * s).round() as i32;
        let ev_y0 = y0 + pad_y;
        let ev_y1 = (y1 - pad_y).max(ev_y0 + 4);
        let ev_hdr_h = ((16.0 * s).round() as i32).min((ev_y1 - ev_y0) / 2).max(4);
        let base_rgb = tr.color;
        let body_col = mix_rgb([pal.bg[0], pal.bg[1], pal.bg[2]], base_rgb, 0.42);
        let hdr_col = mix_rgb([pal.bg[0], pal.bg[1], pal.bg[2]], base_rgb, 0.78);
        let wave_col = mix_rgb([255, 255, 255], base_rgb, 0.35);

        for ev in &tr.events {
            if ev.end() <= plan.start || ev.start >= plan.end {
                continue;
            }
            let ex0 = time_to_x(ev.start).max(header_w).round() as i32;
            let ex1 = time_to_x(ev.end()).min(plan.width_px as f32).round() as i32;
            if ex1 <= ex0 + 1 {
                continue;
            }
            fill_rect(&mut img, ex0, ev_y0, ex1, ev_y1, body_col);
            fill_rect(&mut img, ex0, ev_y0, ex1, ev_y0 + ev_hdr_h, hdr_col);

            let content_y0 = ev_y0 + ev_hdr_h;
            match tr.kind {
                TrackKind::Video => {
                    if opts.show_video_thumbnails {
                        draw_video_thumbs_in_event(
                            &mut img,
                            project,
                            media,
                            ev,
                            ex0 + 1,
                            content_y0,
                            ex1 - 1,
                            ev_y1 - 1,
                        );
                    }
                }
                TrackKind::Audio => {
                    if let Some(audio) = audio_map.get(&ev.media_id) {
                        draw_waveform_in_event(
                            &mut img,
                            audio,
                            ev,
                            ex0 + 1,
                            content_y0 + 1,
                            ex1 - 1,
                            ev_y1 - 1,
                            plan.start,
                            header_w,
                            pps,
                            wave_col,
                            [pal.border[0], pal.border[1], pal.border[2], 140],
                        );
                    }
                }
            }

            // Fades
            if opts.show_fades_and_crossfades {
                let line_t = (1.5 * s).round().max(1.0) as i32;
                if ev.fade_in.len > Ticks::ZERO {
                    let fx = time_to_x(ev.start + ev.fade_in.len).clamp(ex0 as f32, ex1 as f32);
                    draw_line(
                        &mut img,
                        ex0 as f32,
                        ev_y1 as f32,
                        fx,
                        ev_y0 as f32,
                        line_t,
                        pal.fade,
                    );
                }
                if ev.fade_out.len > Ticks::ZERO {
                    let fx = time_to_x(ev.end() - ev.fade_out.len).clamp(ex0 as f32, ex1 as f32);
                    draw_line(
                        &mut img,
                        fx,
                        ev_y0 as f32,
                        ex1 as f32,
                        ev_y1 as f32,
                        line_t,
                        pal.fade,
                    );
                }
            }

            // Borda e nome do evento
            stroke_rect(
                &mut img,
                ex0,
                ev_y0,
                ex1,
                ev_y1,
                (1.0 * s).max(1.0) as i32,
                [16, 16, 20, 235],
            );
            if ex1 - ex0 > (24.0 * s) as i32 {
                draw_text(
                    &mut img,
                    font.as_ref(),
                    &ev.name,
                    ex0 as f32 + 4.0 * s,
                    ev_y0 as f32 + 2.0 * s,
                    ex1 as f32 - 4.0 * s,
                    10.5 * s,
                    pal.text_primary,
                );
            }
        }

        // Crossfades (sobreposição entre pares de eventos na mesma trilha)
        if opts.show_fades_and_crossfades {
            let line_t = (1.5 * s).round().max(1.0) as i32;
            for i in 0..tr.events.len() {
                for j in (i + 1)..tr.events.len() {
                    let a = &tr.events[i];
                    let b = &tr.events[j];
                    let ov_s = a.start.max(b.start);
                    let ov_e = a.end().min(b.end());
                    if ov_e > ov_s && ov_e > plan.start && ov_s < plan.end {
                        let cx0 = time_to_x(ov_s).max(header_w);
                        let cx1 = time_to_x(ov_e).min(plan.width_px as f32);
                        if cx1 > cx0 + 2.0 {
                            fill_rect(
                                &mut img,
                                cx0 as i32,
                                ev_y0,
                                cx1 as i32,
                                ev_y1,
                                [pal.crossfade[0], pal.crossfade[1], pal.crossfade[2], 58],
                            );
                            draw_line(
                                &mut img,
                                cx0,
                                ev_y0 as f32,
                                cx1,
                                ev_y1 as f32,
                                line_t,
                                pal.crossfade,
                            );
                            draw_line(
                                &mut img,
                                cx0,
                                ev_y1 as f32,
                                cx1,
                                ev_y0 as f32,
                                line_t,
                                pal.crossfade,
                            );
                        }
                    }
                }
            }
        }

        cur_y = y1;
    }

    // 4. Faixa translúcida da região de loop sobre a timeline
    if let Some((la, lb)) = view.loop_region {
        let ls = la.min(lb);
        let le = la.max(lb);
        if le > ls && le > plan.start && ls < plan.end {
            let lx0 = time_to_x(ls).max(header_w) as i32;
            let lx1 = time_to_x(le).min(plan.width_px as f32) as i32;
            fill_rect(
                &mut img,
                lx0,
                tracks_y0,
                lx1,
                plan.height_px as i32,
                pal.loop_band,
            );
        }
    }

    // 5. Playhead
    if view.cursor >= plan.start && view.cursor <= plan.end {
        let px = time_to_x(view.cursor).round() as i32;
        if (px as f32) >= header_w && px < plan.width_px as i32 {
            fill_rect(
                &mut img,
                px,
                top_bar_h,
                px + (2.0 * s).max(1.0) as i32,
                plan.height_px as i32,
                pal.playhead,
            );
        }
    }

    (img, plan)
}

/// Renderiza a captura em alta resolução da sequência ativa.
pub fn render_timeline_snapshot(
    project: &Project,
    media: Option<&MediaCache>,
    opts: &TimelineSnapshotOptions,
) -> (RgbaImage, SnapshotPlan) {
    let view = active_sequence_view(project, opts.cursor);
    render_sequence_view(project, &view, media, opts)
}

fn sanitize_filename_stem(raw: &str, fallback: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_alphanumeric() || matches!(ch, '-' | '_' | ' ') {
            out.push(ch);
        } else {
            out.push('_');
        }
        if out.len() >= 64 {
            break;
        }
    }
    let trimmed = out.trim().replace(' ', "_");
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed
    }
}

/// Exporta o(s) PNG(s) em alta resolução conforme o escopo escolhido.
///
/// - Para `VisibleRange`, `EntireProject` e `LoopRegion`, grava em `output_path` (adicionando `.png` se faltar).
/// - Para `AllSequences`, cria `output_path` como pasta (ou usa a pasta pai se terminar em `.png`) e
///   grava um arquivo `<NN>_<nome_da_sequencia>.png` para cada sequência do projeto (ativa + inativas).
pub fn export_timeline_snapshots(
    project: &Project,
    media: Option<&MediaCache>,
    opts: &TimelineSnapshotOptions,
    output_path: &Path,
) -> Result<Vec<PathBuf>, NeovegError> {
    if output_path.as_os_str().is_empty() {
        return Err(NeovegError::InvalidInput("caminho de saída vazio".into()));
    }

    if opts.scope == TimelineSnapshotScope::AllSequences {
        let dir = if output_path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("png"))
        {
            output_path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."))
                .to_path_buf()
        } else {
            output_path.to_path_buf()
        };
        std::fs::create_dir_all(&dir)?;

        let mut views: Vec<SequenceView<'_>> = Vec::with_capacity(1 + project.sequences.len());
        views.push(active_sequence_view(project, opts.cursor));
        for seq in &project.sequences {
            views.push(inactive_sequence_view(seq));
        }

        let mut written = Vec::with_capacity(views.len());
        for (idx, view) in views.iter().enumerate() {
            let (img, _) = render_sequence_view(project, view, media, opts);
            let stem = sanitize_filename_stem(&view.name, &format!("sequencia_{:02}", idx + 1));
            let file_path = dir.join(format!("{:02}_{stem}.png", idx + 1));
            img.save(&file_path).map_err(|e| {
                NeovegError::Io(format!("falha ao salvar {}: {e}", file_path.display()))
            })?;
            written.push(file_path);
        }
        return Ok(written);
    }

    let mut file_path = output_path.to_path_buf();
    if !file_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("png"))
    {
        file_path.set_extension("png");
    }
    if let Some(parent) = file_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let (img, _) = render_timeline_snapshot(project, media, opts);
    img.save(&file_path)
        .map_err(|e| NeovegError::Io(format!("falha ao salvar {}: {e}", file_path.display())))?;
    Ok(vec![file_path])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{GenSpec, MarkerKind, MediaItem, MediaSource};

    fn demo_project_with_two_sequences() -> Project {
        let mut p = Project::new_default();
        let item = MediaItem {
            id: crate::model::new_id(),
            name: "Clipe A".into(),
            source: MediaSource::Generated(GenSpec::ColorBars),
            duration: Some(Ticks::from_secs_i64(6)),
            has_video: true,
            has_audio: true,
            width: 1920,
            height: 1080,
            fps: Some(FrameRate::FPS_30),
            info: String::new(),
            proxy_path: None,
        };
        let ev_v = Event::new(&item, Ticks::ZERO, Ticks::from_secs_i64(6));
        let ev_a = Event::new(&item, Ticks::from_secs_i64(1), Ticks::from_secs_i64(5));
        p.media.push(item);
        if let Some(vt) = p.tracks.iter_mut().find(|t| t.kind == TrackKind::Video) {
            vt.events.push(ev_v);
        }
        if let Some(at) = p.tracks.iter_mut().find(|t| t.kind == TrackKind::Audio) {
            at.events.push(ev_a);
        }
        p.markers.push(Marker::new(
            Ticks::from_secs_i64(2),
            MarkerKind::Standard,
            "Corte",
        ));
        p.regions.push(Region {
            id: crate::model::new_id(),
            start: Ticks::from_secs_i64(1),
            end: Ticks::from_secs_i64(4),
            label: "Bloco".into(),
        });
        p.loop_region = Some((Ticks::from_secs_i64(1), Ticks::from_secs_i64(4)));

        let mut seq2 = Sequence::new(crate::model::new_id(), "Sequência 02");
        seq2.tracks
            .push(Track::new(TrackKind::Video, "Vídeo Extra"));
        p.sequences.push(seq2);
        p
    }

    #[test]
    fn captura_respeita_escopos_filtros_de_faixa_zoom_e_alta_resolucao() {
        let p = demo_project_with_two_sequences();

        // 1. Projeto inteiro na melhor resolução (4× / 8K -> 7680 px)
        let opts_best = TimelineSnapshotOptions {
            scope: TimelineSnapshotScope::EntireProject,
            zoom: TimelineSnapshotZoom::AutoFit,
            quality: TimelineSnapshotQuality::Best4x,
            ..Default::default()
        };
        let (img_best, plan_best) = render_timeline_snapshot(&p, None, &opts_best);
        assert_eq!(plan_best.width_px, 7680);
        assert_eq!(img_best.width(), 7680);
        assert_eq!(plan_best.visible_tracks, 2);

        // 2. Região de loop selecionada
        let opts_loop = TimelineSnapshotOptions {
            scope: TimelineSnapshotScope::LoopRegion,
            quality: TimelineSnapshotQuality::Standard1x,
            ..Default::default()
        };
        let plan_loop = preview_plan(&p, &opts_loop);
        assert_eq!(plan_loop.start, Ticks::from_secs_i64(1));
        assert_eq!(plan_loop.end, Ticks::from_secs_i64(4));

        // 3. Filtro só áudio / só vídeo
        let opts_only_audio = TimelineSnapshotOptions {
            show_video_tracks: false,
            show_audio_tracks: true,
            quality: TimelineSnapshotQuality::Standard1x,
            ..Default::default()
        };
        assert_eq!(preview_plan(&p, &opts_only_audio).visible_tracks, 1);

        // 4. Zoom personalizado hostil (NaN/infinito) nunca entra em pânico
        let opts_hostile = TimelineSnapshotOptions {
            zoom: TimelineSnapshotZoom::CustomPxPerSec(f32::NAN),
            current_px_per_sec: f32::INFINITY,
            quality: TimelineSnapshotQuality::Standard1x,
            ..Default::default()
        };
        let (img_h, _) = render_timeline_snapshot(&p, None, &opts_hostile);
        assert!(img_h.width() >= 320 && img_h.height() >= 120);
    }

    #[test]
    fn exportar_todas_as_sequencias_gera_um_png_por_sequencia() {
        let p = demo_project_with_two_sequences();
        let dir = std::env::temp_dir().join(format!("neoveg_tl_snap_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let opts = TimelineSnapshotOptions {
            scope: TimelineSnapshotScope::AllSequences,
            quality: TimelineSnapshotQuality::Standard1x,
            ..Default::default()
        };
        let files = export_timeline_snapshots(&p, None, &opts, &dir).expect("exporta sequencias");
        assert_eq!(files.len(), 2);
        for f in &files {
            assert!(f.is_file(), "arquivo ausente: {}", f.display());
            let decoded = image::open(f).expect("PNG válido");
            assert!(decoded.width() >= 1000);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
