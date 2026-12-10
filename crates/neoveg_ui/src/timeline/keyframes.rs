//! Linhas de quadros-chave de trilha na linha do tempo.
//!
//! Comportamento do manual do VEGAS Pro 21 (p. 389) e VEGAS Pro 2026
//! ("Timeline-Based OFX Keyframe Animation"): os quadros-chave dos efeitos de
//! vídeo da trilha e de Track Motion ficam abaixo da trilha de vídeo. Cada
//! efeito pode ser expandido (`vv` / `^^`) para mostrar a lista de parâmetros
//! no cabeçalho da trilha (nome, valor no cursor e losango colorido) e as
//! curvas coloridas com losangos arrastáveis em tempo e valor diretamente na
//! linha do tempo.

use super::{drawn_track_height, shade, App, CtxTarget, TimelineRows, KF_ROW_H};
use crate::icons::{self, Icon};
use crate::model::*;
use eframe::egui;
use egui::{pos2, vec2, Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke};
use neoveg_common::tr;
use neoveg_engine::track_keyframes::{self as tkf, KfRow, KfRowKind};

/// Altura de cada linha de parâmetro dentro de um efeito expandido no cabeçalho.
const KF_PARAM_ROW_H: f32 = 19.0;
/// Altura mínima do painel de curvas de um efeito expandido.
const KF_CURVE_MIN_H: f32 = 84.0;
/// Margem vertical interna do gráfico de curvas (evita cortar losangos nas bordas).
const KF_CURVE_PAD_Y: f32 = 10.0;
/// Máximo de parâmetros exibidos simultaneamente no bloco expandido da timeline.
const KF_MAX_VISIBLE_PARAMS: usize = 6;
/// Raio visual de cada losango de quadro-chave na curva.
const KF_DIAMOND_R: f32 = 4.8;

/// Paleta de cores distintas por parâmetro de efeito (VEGAS Pro 2026).
const KF_PARAM_COLORS: [Color32; 6] = [
    Color32::from_rgb(236, 98, 76),   // coral / vermelho
    Color32::from_rgb(74, 206, 118),  // verde esmeralda
    Color32::from_rgb(74, 206, 232),  // ciano
    Color32::from_rgb(184, 118, 236), // violeta
    Color32::from_rgb(238, 186, 72),  // âmbar
    Color32::from_rgb(102, 164, 244), // azul celeste
];

/// Cor determinística de um parâmetro de efeito na timeline.
pub(crate) fn kf_param_color(idx: usize) -> Color32 {
    KF_PARAM_COLORS[idx % KF_PARAM_COLORS.len()]
}

/// Altura total de uma linha de efeito expandida (cabeçalho + área de curvas).
pub(crate) fn expanded_fx_row_height(param_count: usize) -> f32 {
    let shown = param_count.min(KF_MAX_VISIBLE_PARAMS);
    let curve_h = (shown as f32 * KF_PARAM_ROW_H + 14.0).max(KF_CURVE_MIN_H);
    KF_ROW_H + curve_h
}

/// Mapeia o valor `val` em `[min, max]` para coordenada Y no gráfico de curvas.
/// Valores fora da faixa ou não-finitos são limitados com segurança (§0.4).
pub(crate) fn param_val_to_y(val: f32, min: f32, max: f32, plot_top: f32, plot_h: f32) -> f32 {
    let top = if plot_top.is_finite() { plot_top } else { 0.0 };
    let h = if plot_h.is_finite() && plot_h > 1.0 {
        plot_h
    } else {
        1.0
    };
    let span = max - min;
    let t =
        if val.is_finite() && min.is_finite() && max.is_finite() && span.is_finite() && span > 1e-6
        {
            ((val - min) / span).clamp(0.0, 1.0)
        } else {
            0.5
        };
    top + (1.0 - t) * h
}

/// Mapeia coordenada Y do gráfico de curvas de volta para `[min, max]` (§0.4).
pub(crate) fn y_to_param_val(y: f32, min: f32, max: f32, plot_top: f32, plot_h: f32) -> f32 {
    let lo = if min.is_finite() { min } else { 0.0 };
    let hi = if max.is_finite() && max >= lo {
        max
    } else {
        lo
    };
    if !y.is_finite() || !plot_top.is_finite() || !plot_h.is_finite() || plot_h <= 1e-6 {
        return (lo + hi) * 0.5;
    }
    let norm = (1.0 - (y - plot_top) / plot_h).clamp(0.0, 1.0);
    (lo + norm * (hi - lo)).clamp(lo, hi)
}

/// Lista de parâmetros animáveis exibidos para um efeito na timeline.
fn fx_anim_params(fx: &FxInstance) -> Vec<(usize, ParamSpec)> {
    let specs = fx.kind.params();
    let mut out: Vec<(usize, ParamSpec)> = specs
        .iter()
        .enumerate()
        .filter(|(i, s)| !s.toggle && *i < fx.params.len() && s.max > s.min)
        .map(|(i, s)| (i, *s))
        .take(KF_MAX_VISIBLE_PARAMS)
        .collect();
    if out.is_empty() {
        out = specs
            .iter()
            .enumerate()
            .filter(|(i, _)| *i < fx.params.len())
            .map(|(i, s)| (i, *s))
            .take(KF_MAX_VISIBLE_PARAMS)
            .collect();
    }
    out
}

/// Área de quadros-chave abaixo de uma trilha.
pub(super) struct KfArea {
    pub top: f32,
    pub rows: Vec<KfRow>,
    /// `(offset_y_relativo_a_top, altura)` de cada linha em `rows`.
    pub row_spans: Vec<(f32, f32)>,
    pub total_h: f32,
}

/// Quadro-chave sob o ponteiro: trilha, linha, quadro-chave (se perto de
/// um) e tempo do ponteiro.
pub(super) type KfHit = (usize, KfRow, Option<Ticks>, Ticks);

/// Acerto direto em um losango de parâmetro dentro de um efeito expandido.
pub(super) struct FxParamKfHit {
    pub track_idx: usize,
    pub fx_id: Id,
    pub param_idx: usize,
    pub at: Ticks,
    pub plot_top: f32,
    pub plot_h: f32,
}

/// Desenha um losango preenchido colorido com contorno escuro.
fn paint_colored_diamond(
    painter: &egui::Painter,
    center: Pos2,
    r: f32,
    fill: Color32,
    filled: bool,
) {
    let pts = vec![
        pos2(center.x, center.y - r),
        pos2(center.x + r, center.y),
        pos2(center.x, center.y + r),
        pos2(center.x - r, center.y),
    ];
    let stroke = if filled {
        Stroke::new(1.0_f32, Color32::from_rgb(18, 18, 22))
    } else {
        Stroke::new(1.2_f32, fill.gamma_multiply(0.75))
    };
    let fill_col = if filled {
        fill
    } else {
        Color32::from_rgba_unmultiplied(fill.r(), fill.g(), fill.b(), 36)
    };
    painter.add(Shape::convex_polygon(pts, fill_col, stroke));
}

/// Desenha seta dupla `vv` (recolhido) ou `^^` (expandido) no estilo VEGAS Pro.
fn paint_double_chevron(painter: &egui::Painter, center: Pos2, expanded: bool, color: Color32) {
    let stroke = Stroke::new(1.2_f32, color);
    let w = 3.2;
    let h = 2.4;
    for dy in [-2.2_f32, 1.4_f32] {
        let cy = center.y + dy;
        let pts = if expanded {
            vec![
                pos2(center.x - w, cy + h * 0.5),
                pos2(center.x, cy - h * 0.5),
                pos2(center.x + w, cy + h * 0.5),
            ]
        } else {
            vec![
                pos2(center.x - w, cy - h * 0.5),
                pos2(center.x, cy + h * 0.5),
                pos2(center.x + w, cy - h * 0.5),
            ]
        };
        painter.add(Shape::line(pts, stroke));
    }
}

impl App {
    /// Meio quadro do projeto: quadros-chave mais próximos que isso contam
    /// como o mesmo.
    pub(super) fn kf_tol(&self) -> Ticks {
        let f = self.project.settings.fps.ticks_per_frame();
        Ticks::from_raw((f.0 / 2).max(1))
    }

    /// Linhas visíveis de uma trilha (nenhuma se a área está recolhida).
    pub(super) fn kf_visible_rows(&self, t: &Track) -> Vec<KfRow> {
        if self.tl.kf_collapsed.contains(&t.id) {
            return vec![];
        }
        tkf::track_rows_in(t, self.kf_tol(), self.lang())
    }

    /// Altura individual de uma linha de quadros-chave da trilha `t`.
    fn kf_row_height(&self, t: &Track, row: &KfRow) -> f32 {
        if let KfRowKind::Fx(fx_id) = row.kind {
            if self.tl.kf_fx_expanded.contains(&fx_id) {
                if let Some(fx) = t.fx.iter().find(|f| f.id == fx_id) {
                    let count = fx_anim_params(fx).len();
                    if count > 0 {
                        return expanded_fx_row_height(count);
                    }
                }
            }
        }
        KF_ROW_H
    }

    /// Altura total da área de quadros-chave de uma trilha.
    pub(super) fn kf_total_height(&self, t: &Track) -> f32 {
        let rows = self.kf_visible_rows(t);
        rows.iter().map(|r| self.kf_row_height(t, r)).sum()
    }

    /// Monta a geometria da área de quadros-chave de `t` começando em `top`.
    pub(super) fn kf_area_for(&self, t: &Track, top: f32) -> Option<KfArea> {
        let rows = self.kf_visible_rows(t);
        if rows.is_empty() {
            return None;
        }
        let mut row_spans = Vec::with_capacity(rows.len());
        let mut off = 0.0_f32;
        for row in &rows {
            let rh = self.kf_row_height(t, row);
            row_spans.push((off, rh));
            off += rh;
        }
        Some(KfArea {
            top,
            rows,
            row_spans,
            total_h: off,
        })
    }

    /// Verifica se o ponteiro está sobre um losango de parâmetro de um efeito expandido.
    pub(super) fn hit_fx_param_keyframe(
        &self,
        pos: Pos2,
        left: f32,
        rows: &TimelineRows,
    ) -> Option<FxParamKfHit> {
        for (ti, area) in rows.kf_areas.iter().enumerate() {
            let Some(area) = area else {
                continue;
            };
            if pos.y < area.top || pos.y >= area.top + area.total_h {
                continue;
            }
            let track = self.project.tracks.get(ti)?;
            for (ri, row) in area.rows.iter().enumerate() {
                let Some(&(off, rh)) = area.row_spans.get(ri) else {
                    continue;
                };
                if rh <= KF_ROW_H + 1.0 {
                    continue;
                }
                let y0 = area.top + off;
                if pos.y < y0 + KF_ROW_H || pos.y >= y0 + rh {
                    continue;
                }
                let KfRowKind::Fx(fx_id) = row.kind else {
                    continue;
                };
                let Some(fx) = track.fx.iter().find(|f| f.id == fx_id) else {
                    continue;
                };
                let plot_top = y0 + KF_ROW_H + KF_CURVE_PAD_Y;
                let plot_h = (rh - KF_ROW_H - 2.0 * KF_CURVE_PAD_Y).max(10.0);
                let mut best: Option<(f32, FxParamKfHit)> = None;
                for (param_idx, spec) in fx_anim_params(fx) {
                    let Some(param) = fx.params.get(param_idx) else {
                        continue;
                    };
                    for &(kt, kv) in &param.keys {
                        let kx = self.tl.t2x(kt, left);
                        let ky = param_val_to_y(kv, spec.min, spec.max, plot_top, plot_h);
                        let dist = (kx - pos.x).hypot(ky - pos.y);
                        if dist <= 7.5 && best.as_ref().is_none_or(|(d, _)| dist < *d) {
                            best = Some((
                                dist,
                                FxParamKfHit {
                                    track_idx: ti,
                                    fx_id,
                                    param_idx,
                                    at: kt,
                                    plot_top,
                                    plot_h,
                                },
                            ));
                        }
                    }
                }
                if let Some((_, hit)) = best {
                    return Some(hit);
                }
            }
        }
        None
    }

    pub(super) fn hit_keyframe(&self, pos: Pos2, left: f32, rows: &TimelineRows) -> Option<KfHit> {
        for (ti, area) in rows.kf_areas.iter().enumerate() {
            let Some(area) = area else {
                continue;
            };
            if pos.y < area.top || pos.y >= area.top + area.total_h {
                continue;
            }
            for (ri, row) in area.rows.iter().enumerate() {
                let Some(&(off, rh)) = area.row_spans.get(ri) else {
                    continue;
                };
                let y0 = area.top + off;
                if pos.y < y0 || pos.y >= y0 + rh {
                    continue;
                }
                let t = self.tl.x2t(pos.x, left).max(Ticks::ZERO);
                let key = row
                    .times
                    .iter()
                    .copied()
                    .find(|k| (self.tl.t2x(*k, left) - pos.x).abs() <= 6.5);
                return Some((ti, row.clone(), key, t));
            }
        }
        None
    }

    pub(super) fn keyframe_ctx(
        &self,
        pos: Pos2,
        left: f32,
        rows: &TimelineRows,
    ) -> Option<CtxTarget> {
        let (ti, row, key, t) = self.hit_keyframe(pos, left, rows)?;
        let track = self.project.tracks.get(ti)?.id;
        Some(CtxTarget::Keyframe {
            track,
            row: row.kind,
            key,
            t,
            has_curve: row.has_curve,
        })
    }

    /// Aplica `f` numa cópia da trilha e só grava (com Desfazer) se algo
    /// mudou. Trilhas travadas não são editadas.
    fn edit_track_keyframes(&mut self, track: Id, f: impl FnOnce(&mut Track) -> bool) -> bool {
        let Some(i) = self.project.tracks.iter().position(|x| x.id == track) else {
            return false;
        };
        let Some(tr) = self.project.tracks.get(i).filter(|t| !t.locked) else {
            return false;
        };
        let mut probe = tr.clone();
        if !f(&mut probe) {
            return false;
        }
        self.checkpoint();
        if let Some(slot) = self.project.tracks.get_mut(i) {
            *slot = probe;
        }
        self.changed();
        true
    }

    /// Um passo do arraste de um quadro-chave. Grava o Desfazer só no
    /// primeiro movimento de verdade (`moved == false`). Devolve o novo tempo
    /// do quadro-chave, ou `None` se ele não andou.
    pub(super) fn drag_keyframe(
        &mut self,
        track: Id,
        row: &KfRowKind,
        at: Ticks,
        moved: bool,
        target: Ticks,
    ) -> Option<Ticks> {
        if target == at {
            return None;
        }
        let tol = self.kf_tol();
        let i = self.project.tracks.iter().position(|x| x.id == track)?;
        let tr = self.project.tracks.get(i).filter(|t| !t.locked)?;
        let mut probe = tr.clone();
        let new_at = tkf::move_key(&mut probe, row, at, target, tol)?;
        if new_at == at {
            return None;
        }
        if !moved {
            self.checkpoint();
        }
        if let Some(slot) = self.project.tracks.get_mut(i) {
            *slot = probe;
        }
        self.changed();
        Some(new_at)
    }

    /// Arrasta um quadro-chave individual de parâmetro em tempo (X) e valor (Y)
    /// dentro de um efeito expandido na linha do tempo.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn drag_fx_param_keyframe(
        &mut self,
        track: Id,
        fx_id: Id,
        param_idx: usize,
        at: Ticks,
        moved: bool,
        target_t: Ticks,
        target_y: f32,
        plot_top: f32,
        plot_h: f32,
    ) -> Option<Ticks> {
        let tol = self.kf_tol();
        let ti = self.project.tracks.iter().position(|x| x.id == track)?;
        let tr = self.project.tracks.get(ti).filter(|t| !t.locked)?;
        let mut probe = tr.clone();
        let fx = probe.fx.iter_mut().find(|f| f.id == fx_id)?;
        let spec = *fx.kind.params().get(param_idx)?;
        let param = fx.params.get_mut(param_idx)?;
        let idx = param.keys.iter().position(|k| k.0.abs_diff(at) <= tol)?;
        let gap = tol + Ticks::from_raw(1);
        let lo = idx
            .checked_sub(1)
            .and_then(|i| param.keys.get(i))
            .map_or(Ticks::ZERO, |k| k.0 + gap);
        let hi = param.keys.get(idx + 1).map(|k| k.0 - gap);
        let mut new_t = target_t.max(lo);
        if let Some(hi) = hi {
            if hi < lo {
                new_t = param.keys.get(idx).map_or(at, |k| k.0);
            } else {
                new_t = new_t.min(hi);
            }
        }
        let new_val = y_to_param_val(target_y, spec.min, spec.max, plot_top, plot_h);
        let (old_t, old_val) = *param.keys.get(idx)?;
        if new_t == old_t && (new_val - old_val).abs() < 1e-5 {
            return None;
        }
        if let Some(slot) = param.keys.get_mut(idx) {
            slot.0 = new_t;
            slot.1 = new_val;
        }
        if !moved {
            self.checkpoint();
        }
        if let Some(slot) = self.project.tracks.get_mut(ti) {
            *slot = probe;
        }
        self.changed();
        Some(new_t)
    }

    pub(super) fn draw_keyframe_rows(&self, ui: &egui::Ui, lanes: Rect, rows: &TimelineRows) {
        let painter = ui.painter_at(lanes);
        let left = lanes.left();
        let tol = self.kf_tol();
        for (ti, area) in rows.kf_areas.iter().enumerate() {
            let Some(area) = area else {
                continue;
            };
            let track = self.project.tracks.get(ti);
            for (ri, row) in area.rows.iter().enumerate() {
                let Some(&(off, rh)) = area.row_spans.get(ri) else {
                    continue;
                };
                let y0 = area.top + off;
                let r = Rect::from_min_max(pos2(lanes.left(), y0), pos2(lanes.right(), y0 + rh));
                if r.bottom() < lanes.top() || r.top() > lanes.bottom() {
                    continue;
                }
                let expanded = rh > KF_ROW_H + 1.0;
                if expanded {
                    if let (KfRowKind::Fx(fx_id), Some(tr)) = (&row.kind, track) {
                        if let Some(fx) = tr.fx.iter().find(|f| f.id == *fx_id) {
                            self.draw_expanded_fx_curves(&painter, r, lanes, fx);
                            continue;
                        }
                    }
                }
                painter.rect_filled(r, 0.0, self.theme.tl_header_idle);
                painter.line_segment(
                    [r.left_bottom(), r.right_bottom()],
                    Stroke::new(1.0_f32, self.theme.border),
                );
                let cy = r.center().y;
                if let (Some(a), Some(b)) = (row.times.first(), row.times.last()) {
                    painter.line_segment(
                        [
                            pos2(self.tl.t2x(*a, left), cy),
                            pos2(self.tl.t2x(*b, left), cy),
                        ],
                        Stroke::new(1.0_f32, self.theme.text_muted.gamma_multiply(0.55)),
                    );
                }
                // Linha recolhida de efeito: losangos coloridos por parâmetro como no VEGAS Pro
                if let (KfRowKind::Fx(fx_id), Some(tr)) = (&row.kind, track) {
                    if let Some(fx) = tr.fx.iter().find(|f| f.id == *fx_id) {
                        let mut painted_any = false;
                        for (pi, p) in fx.params.iter().enumerate() {
                            let col = kf_param_color(pi);
                            for &(kt, _) in &p.keys {
                                let x = self.tl.t2x(kt, left);
                                if x < lanes.left() - 8.0 || x > lanes.right() + 8.0 {
                                    continue;
                                }
                                painted_any = true;
                                paint_colored_diamond(&painter, pos2(x, cy), 4.6, col, true);
                            }
                        }
                        if painted_any {
                            continue;
                        }
                    }
                }
                for k in &row.times {
                    let x = self.tl.t2x(*k, left);
                    if x < lanes.left() - 8.0 || x > lanes.right() + 8.0 {
                        continue;
                    }
                    let curve = track
                        .filter(|_| row.has_curve)
                        .and_then(|t| tkf::key_curve(t, &row.kind, *k, tol))
                        .unwrap_or(Curve::Linear);
                    crate::kf_window::paint_keyframe_diamond(
                        &painter,
                        pos2(x, cy),
                        5.5,
                        curve,
                        &self.theme,
                    );
                }
            }
        }
    }

    /// Desenha o gráfico de curvas animadas e losangos coloridos de um efeito expandido.
    fn draw_expanded_fx_curves(
        &self,
        painter: &egui::Painter,
        r: Rect,
        lanes: Rect,
        fx: &FxInstance,
    ) {
        let left = lanes.left();
        // Faixa superior alinhada ao cabeçalho do efeito
        let hdr_r = Rect::from_min_max(r.min, pos2(r.right(), r.top() + KF_ROW_H));
        painter.rect_filled(hdr_r, 0.0, self.theme.tl_header_idle);
        painter.line_segment(
            [hdr_r.left_bottom(), hdr_r.right_bottom()],
            Stroke::new(1.0_f32, self.theme.border.gamma_multiply(0.8)),
        );
        // Fundo escuro do editor de curvas
        let body_r = Rect::from_min_max(pos2(r.left(), hdr_r.bottom()), r.max);
        painter.rect_filled(body_r, 0.0, self.theme.extreme_bg);
        painter.line_segment(
            [r.left_bottom(), r.right_bottom()],
            Stroke::new(1.0_f32, self.theme.border),
        );

        let plot_top = body_r.top() + KF_CURVE_PAD_Y;
        let plot_h = (body_r.height() - 2.0 * KF_CURVE_PAD_Y).max(10.0);
        // Linhas horizontais sutis de referência (0%, 50%, 100%)
        let guide = Stroke::new(1.0_f32, self.theme.border.gamma_multiply(0.35));
        for frac in [0.0_f32, 0.5, 1.0] {
            let gy = plot_top + frac * plot_h;
            painter.line_segment([pos2(r.left(), gy), pos2(r.right(), gy)], guide);
        }

        let w = lanes.width().max(1.0);
        let samples = ((w / 4.0).ceil() as usize).clamp(16, 320);
        let dx = w / samples as f32;

        for (param_idx, spec) in fx_anim_params(fx) {
            let Some(param) = fx.params.get(param_idx) else {
                continue;
            };
            let col = kf_param_color(param_idx);
            let mut pts = Vec::with_capacity(samples + 1);
            for s in 0..=samples {
                let x = left + s as f32 * dx;
                let t = self.tl.x2t(x, left).max(Ticks::ZERO);
                let val = param.eval(t);
                let y = param_val_to_y(val, spec.min, spec.max, plot_top, plot_h);
                pts.push(pos2(x, y));
            }
            let line_col = if param.keys.is_empty() {
                col.gamma_multiply(0.45)
            } else {
                col
            };
            // Preenchimento translúcido sutil sob curvas animadas (VEGAS Pro 2026)
            if param.keys.len() >= 2 {
                let fill = Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 22);
                let base_y = body_r.bottom() - 1.0;
                for pair in pts.windows(2) {
                    let a = pair[0];
                    let b = pair[1];
                    painter.add(Shape::convex_polygon(
                        vec![pos2(a.x, base_y), a, b, pos2(b.x, base_y)],
                        fill,
                        Stroke::NONE,
                    ));
                }
            }
            painter.add(Shape::line(pts, Stroke::new(1.75_f32, line_col)));

            for (ki, &(kt, kv)) in param.keys.iter().enumerate() {
                let kx = self.tl.t2x(kt, left);
                if kx < lanes.left() - 8.0 || kx > lanes.right() + 8.0 {
                    continue;
                }
                let ky = param_val_to_y(kv, spec.min, spec.max, plot_top, plot_h);
                // Alças sutis de tangente Bézier para segmentos Smooth/Fast/Slow
                if let Some(&(next_t, next_v)) = param.keys.get(ki + 1) {
                    let curve = param.curves.get(ki).copied().unwrap_or(Curve::Linear);
                    if matches!(curve, Curve::Smooth | Curve::Fast | Curve::Slow) {
                        let nx = self.tl.t2x(next_t, left);
                        let ny = param_val_to_y(next_v, spec.min, spec.max, plot_top, plot_h);
                        let span_x = (nx - kx).clamp(0.0, 240.0);
                        if span_x >= 24.0 {
                            let h_len = (span_x * 0.24).min(26.0);
                            let h_y = match curve {
                                Curve::Smooth => ky,
                                Curve::Fast => ky + (ny - ky) * 0.45,
                                Curve::Slow => ky + (ny - ky) * 0.1,
                                _ => ky,
                            };
                            let hp = pos2(kx + h_len, h_y.clamp(plot_top, plot_top + plot_h));
                            let h_col = col.gamma_multiply(0.75);
                            painter.line_segment([pos2(kx, ky), hp], Stroke::new(1.0_f32, h_col));
                            painter.circle_filled(hp, 2.2, h_col);
                        }
                    }
                }
                paint_colored_diamond(painter, pos2(kx, ky), KF_DIAMOND_R, col, true);
            }
        }
    }

    /// Cabeçalhos das linhas de quadros-chave (nome do FX, botão `vv`/`^^`,
    /// lista de parâmetros com valor editável no cursor e losango colorido).
    pub(super) fn draw_keyframe_labels(
        &mut self,
        ui: &mut egui::Ui,
        headers: Rect,
        rows: &TimelineRows,
    ) {
        let lang = self.lang();
        let tol = self.kf_tol();
        let cursor = self.cursor;
        let mut toggle_expand: Option<Id> = None;
        let mut param_edit: Option<(Id, Id, usize, f32)> = None;
        let mut param_toggle_kf: Option<(Id, Id, usize)> = None;

        for (ti, area) in rows.kf_areas.iter().enumerate() {
            let Some(area) = area else {
                continue;
            };
            let Some(track) = self.project.tracks.get(ti) else {
                continue;
            };
            let tid = track.id;
            let locked = track.locked;
            let selected = self.session.sel_track == Some(ti);
            let th = drawn_track_height(track);
            let use_gutter = th >= 42.0;
            let depth = self.project.track_depth(tid);
            let group_indent = if self.group_color_of(tid).is_some() {
                7.0
            } else {
                0.0
            };
            let indent = (depth as f32 * 14.0 + group_indent).min(56.0);
            let gutter_w = if use_gutter { 22.0 } else { 6.0 };
            let gutter_col = shade(
                self.track_rgb(track.color),
                if selected { 1.05 } else { 0.88 },
            );
            let content_left = (headers.left() + indent + gutter_w).min(headers.right() - 24.0);

            // Continua a barra colorida lateral da trilha por toda a área de quadros-chave
            let area_r = Rect::from_min_max(
                pos2(headers.left(), area.top),
                pos2(headers.right(), area.top + area.total_h),
            );
            if area_r.bottom() < headers.top() || area_r.top() > headers.bottom() {
                continue;
            }
            {
                let painter = ui.painter_at(headers);
                let g_rect = Rect::from_min_max(
                    pos2(headers.left() + indent, area.top),
                    pos2(headers.left() + indent + gutter_w, area.top + area.total_h),
                );
                painter.rect_filled(g_rect, 0.0, gutter_col);
                if selected && use_gutter {
                    painter.rect_filled(
                        Rect::from_min_size(g_rect.min, vec2(2.5, g_rect.height())),
                        0.0,
                        self.theme.accent,
                    );
                }
                if let Some(gc) = self.group_color_of(tid) {
                    painter.rect_filled(
                        Rect::from_min_size(
                            pos2(headers.left() + (indent - 7.0).max(0.0), area.top),
                            vec2(4.0, area.total_h),
                        ),
                        0.0,
                        gc,
                    );
                }
            }

            for (ri, row) in area.rows.iter().enumerate() {
                let Some(&(off, rh)) = area.row_spans.get(ri) else {
                    continue;
                };
                let y0 = area.top + off;
                let row_r =
                    Rect::from_min_max(pos2(content_left, y0), pos2(headers.right(), y0 + rh));
                if row_r.bottom() < headers.top() || row_r.top() > headers.bottom() {
                    continue;
                }
                let bar_r = Rect::from_min_max(
                    pos2(content_left, y0),
                    pos2(headers.right(), y0 + KF_ROW_H),
                );
                let expanded = rh > KF_ROW_H + 1.0;

                {
                    let painter = ui.painter_at(headers);
                    painter.rect_filled(bar_r, 0.0, self.theme.tl_header_idle);
                    painter.line_segment(
                        [bar_r.left_bottom(), bar_r.right_bottom()],
                        Stroke::new(1.0_f32, self.theme.border),
                    );
                    if expanded {
                        let body_r = Rect::from_min_max(
                            pos2(content_left, bar_r.bottom()),
                            pos2(headers.right(), row_r.bottom()),
                        );
                        painter.rect_filled(body_r, 0.0, self.theme.panel_fill);
                        painter.line_segment(
                            [row_r.left_bottom(), row_r.right_bottom()],
                            Stroke::new(1.0_f32, self.theme.border),
                        );
                    }
                }

                match row.kind {
                    KfRowKind::Motion => {
                        let painter = ui.painter_at(headers);
                        let ir = Rect::from_center_size(
                            pos2(bar_r.left() + 12.0, bar_r.center().y),
                            vec2(10.0, 10.0),
                        );
                        icons::paint(&painter, ir, Icon::KeyframeEmpty, &self.theme, true);
                        painter.text(
                            pos2(bar_r.left() + 22.0, bar_r.center().y),
                            Align2::LEFT_CENTER,
                            &row.label,
                            FontId::proportional(10.5),
                            self.theme.text_muted,
                        );
                    }
                    KfRowKind::Fx(fx_id) => {
                        let fx_params_info: Vec<(usize, ParamSpec, f32, bool)> = track
                            .fx
                            .iter()
                            .find(|f| f.id == fx_id)
                            .map(|fx| {
                                fx_anim_params(fx)
                                    .into_iter()
                                    .filter_map(|(pi, spec)| {
                                        let p = fx.params.get(pi)?;
                                        let val = p.eval(cursor);
                                        let has_k =
                                            p.keys.iter().any(|k| k.0.abs_diff(cursor) <= tol);
                                        Some((pi, spec, val, has_k))
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        let can_expand = !fx_params_info.is_empty();

                        // Barra do FX: clique alterna expansão `vv` / `^^`
                        let bar_clip = bar_r.intersect(headers);
                        let bar_resp = if can_expand && bar_clip.is_positive() {
                            Some(
                                ui.interact(
                                    bar_clip,
                                    ui.id().with(("kf_fx_hdr", tid, fx_id)),
                                    Sense::click(),
                                )
                                .on_hover_text(if expanded {
                                    tr(lang, "Recolher curvas de parâmetros")
                                } else {
                                    tr(lang, "Expandir curvas de parâmetros")
                                }),
                            )
                        } else {
                            None
                        };
                        if bar_resp.as_ref().is_some_and(egui::Response::clicked) {
                            toggle_expand = Some(fx_id);
                        }
                        {
                            let painter = ui.painter_at(headers);
                            if bar_resp.as_ref().is_some_and(egui::Response::hovered) {
                                painter.rect_filled(
                                    bar_r,
                                    0.0,
                                    self.theme.widget_hover_bg.gamma_multiply(0.55),
                                );
                            }
                            painter.text(
                                pos2(bar_r.left() + 8.0, bar_r.center().y),
                                Align2::LEFT_CENTER,
                                &row.label,
                                FontId::proportional(10.5),
                                if expanded {
                                    self.theme.text_primary
                                } else {
                                    self.theme.text_muted
                                },
                            );
                            if can_expand && bar_r.width() >= 44.0 {
                                paint_double_chevron(
                                    &painter,
                                    pos2(bar_r.right() - 10.0, bar_r.center().y),
                                    expanded,
                                    self.theme.text_muted,
                                );
                            }
                        }

                        // Lista de parâmetros dentro do bloco expandido
                        if expanded {
                            for (idx_row, (param_idx, spec, cur_val, has_key)) in
                                fx_params_info.into_iter().enumerate()
                            {
                                let py = bar_r.bottom() + 4.0 + idx_row as f32 * KF_PARAM_ROW_H;
                                let pr = Rect::from_min_size(
                                    pos2(content_left + 6.0, py),
                                    vec2(
                                        (headers.right() - content_left - 10.0).max(20.0),
                                        KF_PARAM_ROW_H,
                                    ),
                                );
                                if pr.bottom() > row_r.bottom()
                                    || pr.bottom() < headers.top()
                                    || pr.top() > headers.bottom()
                                {
                                    continue;
                                }
                                let col = kf_param_color(param_idx);
                                let dia_center = pos2(pr.right() - 8.0, pr.center().y);
                                let val_right = (dia_center.x - 10.0).max(pr.left() + 30.0);
                                let val_w = 42.0_f32.min((val_right - pr.left() - 28.0).max(0.0));
                                let name_right = (val_right - val_w - 4.0).max(pr.left() + 12.0);

                                // Nome do parâmetro (recortado para nunca invadir o valor)
                                {
                                    let name_clip =
                                        Rect::from_min_max(pr.min, pos2(name_right, pr.bottom()))
                                            .intersect(headers);
                                    if name_clip.is_positive() {
                                        ui.painter_at(name_clip).text(
                                            pos2(pr.left() + 2.0, pr.center().y),
                                            Align2::LEFT_CENTER,
                                            spec.name_in(lang),
                                            FontId::proportional(10.0),
                                            self.theme.text_primary.gamma_multiply(0.9),
                                        );
                                    }
                                }

                                // Valor numérico editável no cursor
                                if val_w >= 26.0 && !locked {
                                    let val_r = Rect::from_min_max(
                                        pos2(val_right - val_w, pr.top() + 1.0),
                                        pos2(val_right, pr.bottom() - 1.0),
                                    );
                                    if val_r.intersect(headers).is_positive() {
                                        let mut v = cur_val;
                                        let step = ((spec.max - spec.min) / 200.0).max(0.005);
                                        let resp = ui
                                            .scope_builder(
                                                egui::UiBuilder::new().max_rect(val_r),
                                                |ui| {
                                                    ui.set_clip_rect(val_r.intersect(headers));
                                                    ui.add(
                                                        egui::DragValue::new(&mut v)
                                                            .range(spec.min..=spec.max)
                                                            .speed(step)
                                                            .fixed_decimals(2),
                                                    )
                                                },
                                            )
                                            .inner;
                                        if resp.changed() {
                                            param_edit = Some((tid, fx_id, param_idx, v));
                                        }
                                    }
                                }

                                // Losango colorido de quadro-chave no cursor
                                let dia_r = Rect::from_center_size(dia_center, vec2(14.0, 14.0))
                                    .intersect(headers);
                                if dia_r.is_positive() {
                                    let resp = ui
                                        .interact(
                                            dia_r,
                                            ui.id().with(("kf_param_dia", tid, fx_id, param_idx)),
                                            Sense::click(),
                                        )
                                        .on_hover_text(tr(lang, "Alternar quadro-chave no cursor"));
                                    if resp.clicked() && !locked {
                                        param_toggle_kf = Some((tid, fx_id, param_idx));
                                    }
                                    let r_px = if resp.hovered() { 5.4 } else { 4.6 };
                                    paint_colored_diamond(
                                        &ui.painter_at(headers),
                                        dia_center,
                                        r_px,
                                        col,
                                        has_key,
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }

        if let Some(fx_id) = toggle_expand {
            if !self.tl.kf_fx_expanded.remove(&fx_id) {
                self.tl.kf_fx_expanded.insert(fx_id);
            }
        }
        if let Some((tid, fx_id, param_idx, val)) = param_edit {
            self.edit_track_keyframes(tid, |tr| {
                let Some(fx) = tr.fx.iter_mut().find(|f| f.id == fx_id) else {
                    return false;
                };
                let Some(p) = fx.params.get_mut(param_idx) else {
                    return false;
                };
                p.edit_at(cursor, val, tol);
                true
            });
        }
        if let Some((tid, fx_id, param_idx)) = param_toggle_kf {
            self.edit_track_keyframes(tid, |tr| {
                let Some(fx) = tr.fx.iter_mut().find(|f| f.id == fx_id) else {
                    return false;
                };
                let Some(p) = fx.params.get_mut(param_idx) else {
                    return false;
                };
                if let Some(last) = p.remove_key_near(cursor, tol) {
                    if p.keys.is_empty() {
                        p.value = last;
                    }
                } else {
                    let v = p.eval(cursor);
                    p.set_key(cursor, v, tol);
                }
                true
            });
        }
    }

    pub(super) fn keyframe_context_menu(
        &mut self,
        ui: &mut egui::Ui,
        track: Id,
        row: KfRowKind,
        key: Option<Ticks>,
        t: Ticks,
        has_curve: bool,
    ) {
        let lang = self.lang();
        let tol = self.kf_tol();
        ui.label(egui::RichText::new(tr(lang, "Quadro-chave da trilha")).strong());
        if let Some(k) = key {
            ui.label(self.fmt_time(k));
        }
        ui.separator();
        if ui.button(tr(lang, "Adicionar quadro-chave")).clicked() {
            let r = row.clone();
            let at = key.unwrap_or(t);
            self.edit_track_keyframes(track, |tr| tkf::add_key(tr, &r, at, tol));
            ui.close_menu();
        }
        let del = ui.add_enabled(
            key.is_some(),
            egui::Button::new(tr(lang, "Excluir quadro-chave")),
        );
        let del = if row == KfRowKind::Motion {
            del.on_disabled_hover_text(tr(lang, "Clique sobre um quadro-chave para excluí-lo."))
                .on_hover_text(tr(
                    lang,
                    "O Movimento da trilha sempre mantém pelo menos um quadro-chave.",
                ))
        } else {
            del.on_disabled_hover_text(tr(lang, "Clique sobre um quadro-chave para excluí-lo."))
        };
        if del.clicked() {
            if let Some(k) = key {
                let r = row.clone();
                self.edit_track_keyframes(track, |tr| tkf::delete_key(tr, &r, k, tol));
            }
            ui.close_menu();
        }
        ui.separator();
        match (has_curve, key) {
            (true, Some(k)) => {
                let track_ref = self.project.tracks.iter().find(|x| x.id == track);
                let current_ease = track_ref.and_then(|tr| tkf::key_ease(tr, &row, k, tol));
                let current = track_ref
                    .and_then(|tr| tkf::key_curve(tr, &row, k, tol))
                    .filter(|_| current_ease.is_none());
                ui.label(egui::RichText::new(tr(lang, "Interpolação até o próximo")).small());
                for c in Curve::ALL {
                    if ui.radio(current == Some(c), c.name_in(lang)).clicked() {
                        let r = row.clone();
                        self.edit_track_keyframes(track, |tr| {
                            tkf::set_key_curve(tr, &r, k, c, tol)
                        });
                        ui.close_menu();
                    }
                }
                ui.separator();
                if let Some(e) = crate::velocity_graph::bezier_menu_items(ui, current_ease, lang) {
                    let r = row.clone();
                    self.edit_track_keyframes(track, |tr| {
                        tkf::set_key_ease(tr, &r, k, Some(e), tol)
                    });
                    ui.close_menu();
                }
            }
            (true, None) => {
                let _ = ui
                    .add_enabled(false, egui::Button::new(tr(lang, "Interpolação")))
                    .on_disabled_hover_text(tr(
                        lang,
                        "Clique sobre um quadro-chave para mudar a curva.",
                    ));
            }
            (false, _) => {
                let _ = ui
                    .add_enabled(false, egui::Button::new(tr(lang, "Interpolação")))
                    .on_disabled_hover_text(tr(
                        lang,
                        "Apenas o Movimento da trilha tem curva de interpolação.",
                    ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curva_fx_mapeia_valor_para_y_e_inverso_resiste_a_entradas_hostis() {
        let top = 100.0;
        let h = 80.0;
        assert!((param_val_to_y(1.0, -1.0, 1.0, top, h) - top).abs() < 1e-4);
        assert!((param_val_to_y(-1.0, -1.0, 1.0, top, h) - (top + h)).abs() < 1e-4);
        assert!((param_val_to_y(0.0, -1.0, 1.0, top, h) - (top + h * 0.5)).abs() < 1e-4);

        for v in [-1.0_f32, -0.37, 0.0, 0.42, 1.0] {
            let y = param_val_to_y(v, -1.0, 1.0, top, h);
            let back = y_to_param_val(y, -1.0, 1.0, top, h);
            assert!((back - v).abs() < 1e-4, "roundtrip falhou para {v}: {back}");
        }

        // Entradas hostis nunca entram em pânico nem devolvem NaN
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1000.0, 0.0] {
            let y = param_val_to_y(bad, -1.0, 1.0, top, h);
            assert!(y.is_finite() && (top..=top + h).contains(&y));
            let v = y_to_param_val(bad, -1.0, 1.0, top, h);
            assert!(v.is_finite() && (-1.0..=1.0).contains(&v));
            let deg = y_to_param_val(120.0, 2.0, 1.0, bad, bad);
            assert!(deg.is_finite());
        }
    }

    #[test]
    fn altura_expandida_fx_respeita_minimo_e_limite_de_parametros() {
        assert_eq!(expanded_fx_row_height(0), KF_ROW_H + KF_CURVE_MIN_H);
        assert_eq!(expanded_fx_row_height(2), KF_ROW_H + KF_CURVE_MIN_H);
        let h6 = expanded_fx_row_height(6);
        assert!(h6 > KF_ROW_H + KF_CURVE_MIN_H);
        assert_eq!(expanded_fx_row_height(50), h6);
    }
}
