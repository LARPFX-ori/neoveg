//! Controles do Picture in Picture direto na Prévia de Vídeo, como os
//! "interacts" do VEGAS Pro (manual do VEGAS Pro 21, efeito *Picture in
//! Picture*): arrastar dentro da caixa move (borda verde), as alças dos
//! cantos redimensionam mantendo a proporção e as dos lados esticam a caixa
//! (borda vermelha), e o círculo gira (borda roxa). No modo livre, cada canto
//! anda sozinho. Aparecem com a janela de efeitos aberta num evento ou trilha
//! e o Picture in Picture selecionado na cadeia.

use crate::app::FxTarget;
use crate::App;
use eframe::egui::{self, vec2, Color32, Pos2, Rect, Sense, Shape, Stroke};
use neoveg_common::time::Ticks;
use neoveg_engine::model::FxKind;

/// Distância em pixels para pegar uma alça.
const HANDLE_HIT: f32 = 7.0;
/// Meia largura do quadradinho desenhado em cada alça.
const HANDLE_HALF: f32 = 3.5;
/// Folga em pixels para pegar o círculo de rotação.
const RING_HIT: f32 = 5.0;

// índices dos parâmetros do Picture in Picture (model.rs)
const P_X: usize = 0;
const P_Y: usize = 1;
const P_SCALE: usize = 2;
const P_ANGLE: usize = 3;
const P_WIDTH: usize = 6;
const P_HEIGHT: usize = 7;
const P_MODE: usize = 8;
const P_SHEAR: usize = 9;
const P_CORNER0: usize = 10;

/// Caixa do Picture in Picture em coordenadas da tela, com a mesma conta do
/// motor (`vfx_extra.rs`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PipGeom {
    pub center: Pos2,
    /// Cantos: superior esquerdo, superior direito, inferior direito, inferior esquerdo.
    pub corners: [Pos2; 4],
    /// Raio do círculo de rotação, dentro da caixa.
    pub ring: f32,
    pub angle: f32,
    pub free_form: bool,
}

fn val(v: &[f32], i: usize, d: f32) -> f32 {
    v.get(i).copied().filter(|x| x.is_finite()).unwrap_or(d)
}

/// Geometria da caixa para os valores `v` num quadro desenhado em `img`.
pub(crate) fn pip_geom(v: &[f32], img: Rect) -> PipGeom {
    let (w, h) = (img.width().max(1.0), img.height().max(1.0));
    let center = img.min + vec2(val(v, P_X, 0.75) * w, val(v, P_Y, 0.75) * h);
    let sc = val(v, P_SCALE, 0.35).max(0.01);
    let scx = sc * (val(v, P_WIDTH, 100.0) / 100.0).clamp(0.1, 4.0);
    let scy = sc * (val(v, P_HEIGHT, 100.0) / 100.0).clamp(0.1, 4.0);
    let half = vec2(w * scx * 0.5, h * scy * 0.5);
    let angle = val(v, P_ANGLE, 0.0).to_radians();
    let (rs, rc) = angle.sin_cos();
    let mode = val(v, P_MODE, 0.0).round() as i32;
    let shear = if mode == 1 {
        val(v, P_SHEAR, 0.0).clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let corner = |sx: f32, sy: f32, i: usize| {
        let ly = sy * half.y;
        let lx = sx * half.x + shear * ly;
        let mut p = center + vec2(lx * rc - ly * rs, lx * rs + ly * rc);
        if mode == 2 {
            p += vec2(
                val(v, P_CORNER0 + 2 * i, 0.0) * w,
                val(v, P_CORNER0 + 2 * i + 1, 0.0) * h,
            );
        }
        p
    };
    PipGeom {
        center,
        corners: [
            corner(-1.0, -1.0, 0),
            corner(1.0, -1.0, 1),
            corner(1.0, 1.0, 2),
            corner(-1.0, 1.0, 3),
        ],
        ring: half.x.min(half.y) * 0.6,
        angle,
        free_form: mode == 2,
    }
}

/// O que está sob o ponteiro.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PipHit {
    /// Canto `i` (mesma ordem de `PipGeom::corners`).
    Corner(usize),
    /// Meio do lado `i`: 0 topo, 1 direita, 2 base, 3 esquerda.
    Edge(usize),
    Rotate,
    Inside,
}

fn edge_mid(g: &PipGeom, i: usize) -> Pos2 {
    let a = g.corners[i % 4];
    let b = g.corners[(i + 1) % 4];
    a + (b - a) * 0.5
}

/// Ponto dentro do quadrilátero (convexo ou não), pela regra par-ímpar.
fn inside_quad(q: &[Pos2; 4], p: Pos2) -> bool {
    let mut inside = false;
    for (i, &a) in q.iter().enumerate() {
        let b = q[(i + 1) % 4];
        if (a.y > p.y) != (b.y > p.y) {
            let x = a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y);
            if x.is_finite() && p.x < x {
                inside = !inside;
            }
        }
    }
    inside
}

/// O que o ponteiro em `p` pega: cantos, lados (fora do modo livre), círculo
/// de rotação (fora do modo livre) e o interior, nessa ordem.
pub(crate) fn pip_hit(g: &PipGeom, p: Pos2) -> Option<PipHit> {
    if !p.x.is_finite() || !p.y.is_finite() {
        return None;
    }
    if let Some(i) = (0..4).find(|&i| g.corners[i].distance(p) <= HANDLE_HIT) {
        return Some(PipHit::Corner(i));
    }
    if !g.free_form {
        if let Some(i) = (0..4).find(|&i| edge_mid(g, i).distance(p) <= HANDLE_HIT) {
            return Some(PipHit::Edge(i));
        }
        if g.ring > RING_HIT && (g.center.distance(p) - g.ring).abs() <= RING_HIT {
            return Some(PipHit::Rotate);
        }
    }
    inside_quad(&g.corners, p).then_some(PipHit::Inside)
}

/// Novos valores de parâmetros (índice, valor) para arrastar `hit` de
/// `from` até `to`, partindo dos valores `v` no início do arraste.
pub(crate) fn pip_drag(
    v: &[f32],
    img: Rect,
    hit: PipHit,
    from: Pos2,
    to: Pos2,
) -> Vec<(usize, f32)> {
    let (w, h) = (img.width().max(1.0), img.height().max(1.0));
    let d = to - from;
    if !d.x.is_finite() || !d.y.is_finite() {
        return Vec::new();
    }
    let g = pip_geom(v, img);
    match hit {
        PipHit::Inside => vec![
            (P_X, (val(v, P_X, 0.75) + d.x / w).clamp(0.0, 1.0)),
            (P_Y, (val(v, P_Y, 0.75) + d.y / h).clamp(0.0, 1.0)),
        ],
        PipHit::Rotate => {
            let a0 = (from - g.center).angle();
            let a1 = (to - g.center).angle();
            let mut deg = val(v, P_ANGLE, 0.0) + (a1 - a0).to_degrees();
            deg = (deg + 180.0).rem_euclid(360.0) - 180.0;
            vec![(P_ANGLE, deg)]
        }
        PipHit::Corner(i) if g.free_form => {
            let ix = P_CORNER0 + 2 * i;
            vec![
                (ix, (val(v, ix, 0.0) + d.x / w).clamp(-1.0, 1.0)),
                (ix + 1, (val(v, ix + 1, 0.0) + d.y / h).clamp(-1.0, 1.0)),
            ]
        }
        // canto: escala em torno do centro, mantendo a proporção
        PipHit::Corner(_) => {
            let r0 = from.distance(g.center);
            if r0 < 1.0 {
                return Vec::new();
            }
            let k = to.distance(g.center) / r0;
            vec![(P_SCALE, (val(v, P_SCALE, 0.35) * k).clamp(0.05, 1.0))]
        }
        // lado: estica só a largura (direita/esquerda) ou só a altura
        PipHit::Edge(i) => {
            let (rs, rc) = g.angle.sin_cos();
            let local = |p: Pos2| {
                let q = p - g.center;
                vec2(q.x * rc + q.y * rs, -q.x * rs + q.y * rc)
            };
            let (l0, l1) = (local(from), local(to));
            let (idx, a0, a1) = if i % 2 == 1 {
                (P_WIDTH, l0.x.abs(), l1.x.abs())
            } else {
                (P_HEIGHT, l0.y.abs(), l1.y.abs())
            };
            if a0 < 1.0 {
                return Vec::new();
            }
            vec![(idx, (val(v, idx, 100.0) * a1 / a0).clamp(10.0, 400.0))]
        }
    }
}

/// Cor da moldura conforme o que está sendo feito, como no VEGAS Pro.
fn frame_color(hit: Option<PipHit>) -> Color32 {
    match hit {
        Some(PipHit::Inside) => Color32::from_rgb(70, 220, 90),
        Some(PipHit::Rotate) => Color32::from_rgb(190, 90, 240),
        Some(PipHit::Corner(_) | PipHit::Edge(_)) => Color32::from_rgb(240, 70, 60),
        None => Color32::from_rgb(235, 235, 235),
    }
}

/// Arraste em andamento: o que foi pego, onde começou e os valores de então.
#[derive(Clone, Debug)]
struct PipDrag {
    hit: PipHit,
    from: Pos2,
    start: Vec<f32>,
}

impl App {
    /// Picture in Picture ativo para os controles na prévia: o efeito
    /// selecionado na janela de efeitos de um evento sob o cursor ou de uma
    /// trilha, com o tempo local e os valores nesse tempo.
    fn active_pip(&mut self) -> Option<(FxTarget, usize, Ticks, Vec<f32>)> {
        let target = self.dlg.fx_target?;
        let slot = self.dlg.fx_selected_slot?;
        let local_t = match target {
            FxTarget::Event(id) => {
                let e = self.project.event(id)?;
                let end = e.start + e.length;
                if self.cursor < e.start || self.cursor > end {
                    return None;
                }
                self.cursor - e.start
            }
            FxTarget::Track(_) => self.cursor,
            _ => return None,
        };
        let fx = self.fx_chain_mut(target)?.get(slot)?;
        if fx.kind != FxKind::PictureInPicture || !fx.enabled {
            return None;
        }
        let vals = fx.values(local_t);
        Some((target, slot, local_t, vals))
    }

    /// Desenha e trata os controles do Picture in Picture sobre o quadro
    /// desenhado em `img`. Fica por cima da área da prévia (zoom e
    /// deslocamento), então só pega o ponteiro sobre a caixa e as alças.
    pub(crate) fn pip_interacts(&mut self, ui: &mut egui::Ui, img: Rect) {
        let drag_id = ui.id().with("pip_interact_drag");
        let Some((target, slot, local_t, vals)) = self.active_pip() else {
            ui.data_mut(|d| d.remove::<PipDrag>(drag_id));
            return;
        };
        let g = pip_geom(&vals, img);
        let mut area = Rect::from_points(&g.corners).expand(HANDLE_HIT + 2.0);
        area = area.intersect(ui.clip_rect());
        if !area.is_positive() {
            return;
        }
        let resp = ui.interact(area, ui.id().with("pip_interact"), Sense::click_and_drag());
        let pointer = resp.hover_pos().or_else(|| resp.interact_pointer_pos());
        let mut drag: Option<PipDrag> = ui.data(|d| d.get_temp(drag_id));
        let hover_hit = pointer.and_then(|p| pip_hit(&g, p));

        if resp.drag_started() {
            let from = ui.input(|i| i.pointer.press_origin()).or(pointer);
            drag = from.and_then(|from| {
                pip_hit(&g, from).map(|hit| PipDrag {
                    hit,
                    from,
                    start: vals.clone(),
                })
            });
        }
        if let (Some(dg), true, Some(to)) = (drag.as_ref(), resp.dragged(), pointer) {
            let updates = pip_drag(&dg.start, img, dg.hit, dg.from, to);
            if !updates.is_empty() {
                let tol = Ticks((self.project.settings.frame_dur().0 / 2).max(1));
                if let Some(fx) = self.fx_chain_mut(target).and_then(|c| c.get_mut(slot)) {
                    for (i, v) in updates {
                        if let Some(p) = fx.params.get_mut(i) {
                            if p.keys.is_empty() {
                                p.value = v;
                            } else {
                                p.set_key(local_t, v, tol);
                            }
                        }
                    }
                }
                self.dialog_change();
            }
        }
        if resp.drag_stopped() {
            drag = None;
        }
        match &drag {
            Some(dg) => ui.data_mut(|d| d.insert_temp(drag_id, dg.clone())),
            None => ui.data_mut(|d| d.remove::<PipDrag>(drag_id)),
        }

        // ponteiro: setas para mover e redimensionar, giro no círculo
        if let Some(hit) = drag.as_ref().map(|d| d.hit).or(hover_hit) {
            let cur = if hit == PipHit::Rotate {
                crate::cursors::NeovegCursor::Rotate
            } else {
                crate::cursors::NeovegCursor::Move
            };
            crate::cursors::render_cursor(ui.ctx(), cur, &self.theme, self.prefs.custom_cursors);
        }

        // moldura, alças e círculo
        let active = drag.as_ref().map(|d| d.hit);
        let col = frame_color(active);
        let p = ui.painter_at(ui.clip_rect());
        let shadow = Stroke::new(3.0_f32, Color32::from_black_alpha(150));
        let line = Stroke::new(1.5_f32, col);
        let mut ring_pts: Vec<Pos2> = g.corners.to_vec();
        ring_pts.push(g.corners[0]);
        p.add(Shape::line(ring_pts.clone(), shadow));
        p.add(Shape::line(ring_pts, line));
        if !g.free_form && g.ring > RING_HIT {
            p.circle_stroke(g.center, g.ring, shadow);
            let ring_col = if active == Some(PipHit::Rotate) {
                col
            } else {
                Color32::from_rgb(235, 235, 235)
            };
            p.circle_stroke(g.center, g.ring, Stroke::new(1.0_f32, ring_col));
        }
        let mut handles: Vec<Pos2> = g.corners.to_vec();
        if !g.free_form {
            handles.extend((0..4).map(|i| edge_mid(&g, i)));
        }
        for hp in handles {
            let r = Rect::from_center_size(hp, vec2(HANDLE_HALF * 2.0, HANDLE_HALF * 2.0));
            p.rect_filled(r, 0.0, Color32::WHITE);
            p.rect_stroke(
                r,
                0.0,
                Stroke::new(1.0_f32, Color32::from_gray(30)),
                egui::StrokeKind::Inside,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;

    fn img() -> Rect {
        Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 100.0))
    }

    /// Caixa padrão de 50% centrada: 100x50 em 200x100.
    fn base() -> Vec<f32> {
        let mut v = vec![0.5, 0.5, 0.5, 0.0, 0.0, 100.0, 100.0, 100.0, 0.0, 0.0];
        v.extend([0.0; 8]);
        v
    }

    #[test]
    fn geometria_segue_o_motor() {
        let g = pip_geom(&base(), img());
        assert_eq!(g.center, pos2(100.0, 50.0));
        assert_eq!(g.corners[0], pos2(50.0, 25.0));
        assert_eq!(g.corners[2], pos2(150.0, 75.0));
        // largura 200%: só a largura dobra
        let mut v = base();
        v[P_WIDTH] = 200.0;
        let g = pip_geom(&v, img());
        assert_eq!(g.corners[0], pos2(0.0, 25.0));
        // livre: o canto superior direito anda 10% do quadro para a direita
        let mut v = base();
        v[P_MODE] = 2.0;
        v[P_CORNER0 + 2] = 0.1;
        assert_eq!(pip_geom(&v, img()).corners[1], pos2(170.0, 25.0));
        // valores hostis não geram NaN
        let g = pip_geom(&[f32::NAN; 18], img());
        assert!(g.corners.iter().all(|c| c.x.is_finite() && c.y.is_finite()));
    }

    #[test]
    fn toque_nas_alcas_no_circulo_e_dentro() {
        let g = pip_geom(&base(), img());
        assert_eq!(pip_hit(&g, pos2(51.0, 26.0)), Some(PipHit::Corner(0)));
        assert_eq!(pip_hit(&g, pos2(150.0, 50.0)), Some(PipHit::Edge(1)));
        // círculo de raio 0,6 x 25 = 15
        assert_eq!(pip_hit(&g, pos2(115.0, 50.0)), Some(PipHit::Rotate));
        assert_eq!(pip_hit(&g, pos2(70.0, 40.0)), Some(PipHit::Inside));
        assert_eq!(pip_hit(&g, pos2(10.0, 10.0)), None);
        assert_eq!(pip_hit(&g, pos2(f32::NAN, 1.0)), None);
        // no modo livre não há lados nem círculo
        let mut v = base();
        v[P_MODE] = 2.0;
        let g = pip_geom(&v, img());
        assert_eq!(pip_hit(&g, pos2(140.0, 50.0)), Some(PipHit::Inside));
    }

    #[test]
    fn arrastes_movem_escalam_esticam_e_giram() {
        let v = base();
        let at = |u: &[(usize, f32)], i: usize| u.iter().find(|x| x.0 == i).map(|x| x.1);
        // mover 20 px para a direita = 10% do quadro
        let u = pip_drag(
            &v,
            img(),
            PipHit::Inside,
            pos2(100.0, 50.0),
            pos2(120.0, 50.0),
        );
        assert!((at(&u, P_X).unwrap_or(0.0) - 0.6).abs() < 1e-4);
        // canto puxado para o dobro da distância ao centro: escala dobra (limite 1)
        let u = pip_drag(
            &v,
            img(),
            PipHit::Corner(2),
            pos2(150.0, 75.0),
            pos2(200.0, 100.0),
        );
        assert!((at(&u, P_SCALE).unwrap_or(0.0) - 1.0).abs() < 1e-4);
        // lado direito puxado 25 px: largura vai a 150%
        let u = pip_drag(
            &v,
            img(),
            PipHit::Edge(1),
            pos2(150.0, 50.0),
            pos2(175.0, 50.0),
        );
        assert!((at(&u, P_WIDTH).unwrap_or(0.0) - 150.0).abs() < 1e-3);
        assert!(at(&u, P_HEIGHT).is_none());
        // girar um quarto de volta no sentido da tela
        let u = pip_drag(
            &v,
            img(),
            PipHit::Rotate,
            pos2(115.0, 50.0),
            pos2(100.0, 65.0),
        );
        assert!((at(&u, P_ANGLE).unwrap_or(0.0) - 90.0).abs() < 1e-3);
        // modo livre: o canto anda sozinho
        let mut f = base();
        f[P_MODE] = 2.0;
        let u = pip_drag(
            &f,
            img(),
            PipHit::Corner(3),
            pos2(50.0, 75.0),
            pos2(30.0, 85.0),
        );
        assert!((at(&u, P_CORNER0 + 6).unwrap_or(0.0) + 0.1).abs() < 1e-4);
        assert!((at(&u, P_CORNER0 + 7).unwrap_or(0.0) - 0.1).abs() < 1e-4);
        // arraste inválido não muda nada
        assert!(pip_drag(
            &v,
            img(),
            PipHit::Inside,
            pos2(1.0, 1.0),
            pos2(f32::NAN, 0.0)
        )
        .is_empty());
    }
}
