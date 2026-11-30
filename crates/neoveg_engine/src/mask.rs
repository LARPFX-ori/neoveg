//! Máscara Bézier (Bézier Masking).
//!
//! Todas as formas de máscara (elipse, retângulo, retângulo arredondado,
//! polígono e forma livre) são representadas internamente pela mesma estrutura
//! unificada: uma curva Bézier cúbica fechada (`MaskPath`), compartilhando o
//! mesmo modelo de nós de controle e os mesmos quadros-chave de interpolação.

#![allow(clippy::needless_range_loop)]

use crate::engine::Frame;
use crate::model::Ticks;
use neoveg_common::curve::Curve;
use serde::{Deserialize, Serialize};

/// Constante matemática para aproximação de quarto de círculo por curva Bézier cúbica:
/// `4 * (sqrt(2) - 1) / 3 ~= 0.55228475`.
pub const KAPPA_BEZIER: f32 = 0.552_284_8;

/// Máximo de vértices por caminho (§0.4).
const MAX_MASK_VERTICES: usize = 128;

/// Máximo de máscaras por evento (§0.4).
pub const MAX_MASKS_PER_EVENT: usize = 16;

/// Máximo de quadros-chave por conjunto de máscaras (§0.4).
const MAX_MASK_KEYFRAMES: usize = 4096;

fn is_false(b: &bool) -> bool {
    !*b
}

fn clamp_feather(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 100.0)
    } else {
        0.0
    }
}

fn clamp_opacity(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        1.0
    }
}

fn clamp_expansion(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(-100.0, 100.0)
    } else {
        0.0
    }
}

/// Ponto de clique saneado: não finito vira o centro e o resto fica perto do quadro.
fn sanitize_point(p: [f32; 2]) -> [f32; 2] {
    p.map(|c| {
        if c.is_finite() {
            c.clamp(-1.0, 2.0)
        } else {
            0.5
        }
    })
}

/// Vértice de uma curva Bézier com alças de controle tangentes de entrada e saída.
///
/// As tangentes `handle_in` e `handle_out` são vetores relativos ao ponto principal
/// `point`. Se ambas forem `[0.0, 0.0]`, o vértice é um canto vivo (linear).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaskVertex {
    /// Coordenada principal do vértice (normalizada 0.0..=1.0 em relação ao quadro).
    pub point: [f32; 2],
    /// Vetor de tangente de entrada, relativo a `point`.
    pub handle_in: [f32; 2],
    /// Vetor de tangente de saída, relativo a `point`.
    pub handle_out: [f32; 2],
}

impl MaskVertex {
    /// Cria um canto afiado/linear sem curvatura.
    pub const fn corner(point: [f32; 2]) -> Self {
        Self {
            point,
            handle_in: [0.0, 0.0],
            handle_out: [0.0, 0.0],
        }
    }

    /// Cria um nó suave com tangentes de entrada e saída relativas.
    pub const fn smooth(point: [f32; 2], handle_in: [f32; 2], handle_out: [f32; 2]) -> Self {
        Self {
            point,
            handle_in,
            handle_out,
        }
    }

    /// Interpola linearmente entre dois vértices.
    pub fn lerp(&self, other: &Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let omt = 1.0 - t;
        Self {
            point: [
                self.point[0] * omt + other.point[0] * t,
                self.point[1] * omt + other.point[1] * t,
            ],
            handle_in: [
                self.handle_in[0] * omt + other.handle_in[0] * t,
                self.handle_in[1] * omt + other.handle_in[1] * t,
            ],
            handle_out: [
                self.handle_out[0] * omt + other.handle_out[0] * t,
                self.handle_out[1] * omt + other.handle_out[1] * t,
            ],
        }
    }
}

/// Modo de mesclagem / aplicação da máscara sobre a imagem.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum MaskBlendMode {
    /// Mantém apenas o interior da máscara (corta o exterior).
    #[default]
    Add,
    /// Subtrai o interior da máscara (cria um buraco / recorte).
    Subtract,
    /// Multiplica o canal alfa da imagem pelo valor da máscara.
    Multiply,
    /// Inverte o mapa de máscara antes da aplicação.
    Invert,
}

impl MaskBlendMode {
    pub const ALL: [MaskBlendMode; 4] = [
        MaskBlendMode::Add,
        MaskBlendMode::Subtract,
        MaskBlendMode::Multiply,
        MaskBlendMode::Invert,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MaskBlendMode::Add => "Adicionar (Normal)",
            MaskBlendMode::Subtract => "Subtrair (Recorte)",
            MaskBlendMode::Multiply => "Multiplicar",
            MaskBlendMode::Invert => "Inverter",
        }
    }
}

/// Caminho de máscara Bézier fechado unificado.
///
/// Todas as formas geométricas fundamentais (elipses, retângulos, cantos arredondados,
/// polígonos e curvas livres) são expressas diretamente como uma sequência fechada de nós
/// Bézier cúbicos.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaskPath {
    pub vertices: Vec<MaskVertex>,
    #[serde(default = "default_closed")]
    pub closed: bool,
}

fn default_closed() -> bool {
    true
}

impl Default for MaskPath {
    fn default() -> Self {
        Self::ellipse([0.5, 0.5], [0.35, 0.25])
    }
}

impl MaskPath {
    /// Caminho sem nenhum vértice: a área da máscara começa limpa e o usuário
    /// desenha a forma (Pan/Crop do VEGAS Pro).
    pub fn empty() -> Self {
        Self {
            vertices: Vec::new(),
            closed: true,
        }
    }

    /// O caminho está fechado e cerca alguma área (três ou mais pontos depois
    /// de achatado). Uma máscara sem área, ou ainda aberta no meio do desenho,
    /// não recorta nada.
    pub fn has_area(&self) -> bool {
        self.closed && self.vertices.len() >= 2 && self.flatten(4).len() >= 3
    }

    /// Cria uma elipse centrada em `center` com raios `radius` usando 4 curvas Bézier cúbicas
    /// ponderadas pelo fator $\kappa \approx 0.55228475$.
    pub fn ellipse(center: [f32; 2], radius: [f32; 2]) -> Self {
        let (cx, cy) = (center[0], center[1]);
        let (rx, ry) = (radius[0].abs().max(1e-5), radius[1].abs().max(1e-5));
        let kx = rx * KAPPA_BEZIER;
        let ky = ry * KAPPA_BEZIER;

        let vertices = vec![
            // Topo
            MaskVertex::smooth([cx, cy - ry], [-kx, 0.0], [kx, 0.0]),
            // Direita
            MaskVertex::smooth([cx + rx, cy], [0.0, -ky], [0.0, ky]),
            // Fundo
            MaskVertex::smooth([cx, cy + ry], [kx, 0.0], [-kx, 0.0]),
            // Esquerda
            MaskVertex::smooth([cx - rx, cy], [0.0, ky], [0.0, -ky]),
        ];

        Self {
            vertices,
            closed: true,
        }
    }

    /// Cria um retângulo orientado com 4 cantos vivos.
    pub fn rect(p0: [f32; 2], p1: [f32; 2]) -> Self {
        let x_min = p0[0].min(p1[0]);
        let x_max = p0[0].max(p1[0]);
        let y_min = p0[1].min(p1[1]);
        let y_max = p0[1].max(p1[1]);

        let vertices = vec![
            MaskVertex::corner([x_min, y_min]),
            MaskVertex::corner([x_max, y_min]),
            MaskVertex::corner([x_max, y_max]),
            MaskVertex::corner([x_min, y_max]),
        ];

        Self {
            vertices,
            closed: true,
        }
    }

    /// Cria um retângulo com cantos arredondados usando 8 vértices Bézier cúbicos.
    pub fn rounded_rect(p0: [f32; 2], p1: [f32; 2], corner_radius: f32) -> Self {
        let x_min = p0[0].min(p1[0]);
        let x_max = p0[0].max(p1[0]);
        let y_min = p0[1].min(p1[1]);
        let y_max = p0[1].max(p1[1]);

        let max_r = ((x_max - x_min) * 0.5).min((y_max - y_min) * 0.5);
        let r = corner_radius.clamp(0.0, max_r.max(0.0));
        if r <= 1e-5 {
            return Self::rect(p0, p1);
        }

        let kr = r * KAPPA_BEZIER;

        let vertices = vec![
            // Topo (início canto superior direito)
            MaskVertex::smooth([x_max - r, y_min], [0.0, 0.0], [kr, 0.0]),
            // Direita (fim canto superior direito)
            MaskVertex::smooth([x_max, y_min + r], [0.0, -kr], [0.0, 0.0]),
            // Direita (início canto inferior direito)
            MaskVertex::smooth([x_max, y_max - r], [0.0, 0.0], [0.0, kr]),
            // Fundo (fim canto inferior direito)
            MaskVertex::smooth([x_max - r, y_max], [kr, 0.0], [0.0, 0.0]),
            // Fundo (início canto inferior esquerdo)
            MaskVertex::smooth([x_min + r, y_max], [0.0, 0.0], [-kr, 0.0]),
            // Esquerda (fim canto inferior esquerdo)
            MaskVertex::smooth([x_min, y_max - r], [0.0, kr], [0.0, 0.0]),
            // Esquerda (início canto superior esquerdo)
            MaskVertex::smooth([x_min, y_min + r], [0.0, 0.0], [0.0, -kr]),
            // Topo (fim canto superior esquerdo)
            MaskVertex::smooth([x_min + r, y_min], [-kr, 0.0], [0.0, 0.0]),
        ];

        Self {
            vertices,
            closed: true,
        }
    }

    /// Cria um polígono com $N$ vértices lineares.
    pub fn polygon(points: &[[f32; 2]]) -> Self {
        let vertices = points
            .iter()
            .copied()
            .map(MaskVertex::corner)
            .collect::<Vec<_>>();
        Self {
            vertices,
            closed: true,
        }
    }

    /// Cria uma máscara livre a partir de nós customizados.
    pub fn freeform(vertices: Vec<MaskVertex>, closed: bool) -> Self {
        Self { vertices, closed }
    }

    /// Avalia a curva Bézier cúbica entre dois nós e devolve os pontos amostrados.
    fn sample_segment(v0: &MaskVertex, v1: &MaskVertex, samples: usize, out: &mut Vec<[f32; 2]>) {
        let p0 = v0.point;
        let p1 = [
            v0.point[0] + v0.handle_out[0],
            v0.point[1] + v0.handle_out[1],
        ];
        let p2 = [v1.point[0] + v1.handle_in[0], v1.point[1] + v1.handle_in[1]];
        let p3 = v1.point;

        // Se for linear, apenas insere o ponto de partida
        let is_linear = (v0.handle_out[0].abs() < 1e-5 && v0.handle_out[1].abs() < 1e-5)
            && (v1.handle_in[0].abs() < 1e-5 && v1.handle_in[1].abs() < 1e-5);

        if is_linear || samples <= 1 {
            out.push(p0);
            return;
        }

        let step = 1.0 / samples as f32;
        for i in 0..samples {
            let t = i as f32 * step;
            let omt = 1.0 - t;
            let omt2 = omt * omt;
            let omt3 = omt2 * omt;
            let t2 = t * t;
            let t3 = t2 * t;

            let x = omt3 * p0[0] + 3.0 * omt2 * t * p1[0] + 3.0 * omt * t2 * p2[0] + t3 * p3[0];
            let y = omt3 * p0[1] + 3.0 * omt2 * t * p1[1] + 3.0 * omt * t2 * p2[1] + t3 * p3[1];
            out.push([x, y]);
        }
    }

    /// Converte a curva Bézier em uma lista de vértices poligonais densos
    /// para rasterização.
    pub fn flatten(&self, samples_per_curve: usize) -> Vec<[f32; 2]> {
        let n = self.vertices.len();
        if n < 2 {
            return self.vertices.iter().map(|v| v.point).collect();
        }

        let samples = samples_per_curve.clamp(4, 64);
        let mut poly = Vec::with_capacity(n * samples);

        for i in 0..n {
            let next_idx = if i + 1 < n {
                i + 1
            } else if self.closed {
                0
            } else {
                break;
            };

            let v0 = &self.vertices[i];
            let v1 = &self.vertices[next_idx];
            Self::sample_segment(v0, v1, samples, &mut poly);
        }

        poly
    }

    /// Redimensiona e reamostra o caminho para uma quantidade fixa de nós de controle,
    /// permitindo interpolação suave entre formas com contagens de nós distintas.
    pub fn resample_nodes(&self, target_nodes: usize) -> Self {
        let target = target_nodes.clamp(3, 64);
        let poly = self.flatten(16);
        if poly.is_empty() {
            return Self::default();
        }

        let mut resampled = Vec::with_capacity(target);
        let total_pts = poly.len();
        for i in 0..target {
            let idx = (i * total_pts) / target;
            let p = poly[idx.min(total_pts.saturating_sub(1))];
            resampled.push(MaskVertex::corner(p));
        }

        Self {
            vertices: resampled,
            closed: self.closed,
        }
    }

    /// Interpola entre dois caminhos Bézier (morfa de uma forma para outra).
    pub fn interpolate(&self, other: &Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        if self.vertices.is_empty() {
            return other.clone();
        }
        if other.vertices.is_empty() {
            return self.clone();
        }

        // Se possuem o mesmo número de nós, interpolação ponto a ponto direta
        if self.vertices.len() == other.vertices.len() {
            let mut v = Vec::with_capacity(self.vertices.len());
            for (a, b) in self.vertices.iter().zip(other.vertices.iter()) {
                v.push(a.lerp(b, t));
            }
            Self {
                vertices: v,
                closed: self.closed || other.closed,
            }
        } else {
            // Reamostra ambas para a contagem máxima para evitar saltos ou erros
            let max_nodes = self.vertices.len().max(other.vertices.len());
            let r1 = self.resample_nodes(max_nodes);
            let r2 = other.resample_nodes(max_nodes);
            r1.interpolate(&r2, t)
        }
    }
    /// Desloca todos os vértices da máscara por `(dx, dy)` em coordenadas normalizadas.
    pub fn translate(&mut self, dx: f32, dy: f32) {
        if !dx.is_finite() || !dy.is_finite() {
            return;
        }
        for v in &mut self.vertices {
            v.point[0] = (v.point[0] + dx).clamp(-1.0, 2.0);
            v.point[1] = (v.point[1] + dy).clamp(-1.0, 2.0);
        }
    }

    /// Verifica se o ponto normalizado `p` está no interior da máscara (ray-casting).
    pub fn contains_point(&self, p: [f32; 2]) -> bool {
        if !p[0].is_finite() || !p[1].is_finite() || self.vertices.len() < 3 {
            return false;
        }
        let poly = self.flatten(12);
        let n = poly.len();
        if n < 3 {
            return false;
        }
        let mut inside = false;
        let mut j = n - 1;
        for i in 0..n {
            let pi = poly[i];
            let pj = poly[j];
            let crosses = (pi[1] > p[1]) != (pj[1] > p[1]);
            if crosses {
                let dy = pj[1] - pi[1];
                if dy.abs() > 1e-6 {
                    let x_int = pi[0] + (p[1] - pi[1]) * (pj[0] - pi[0]) / dy;
                    if p[0] < x_int {
                        inside = !inside;
                    }
                }
            }
            j = i;
        }
        inside
    }

    /// Clique da ferramenta de criação de âncora, como no VEGAS Pro: num caminho
    /// vazio ou aberto (em desenho), o ponto entra no fim, ligado só ao anterior;
    /// num caminho fechado, entra no segmento mais próximo. Devolve o índice.
    pub fn add_anchor(&mut self, p: [f32; 2]) -> usize {
        if self.vertices.is_empty() {
            self.closed = false;
        }
        if self.closed {
            return self.insert_vertex_on_nearest_segment(p);
        }
        if self.vertices.len() < MAX_MASK_VERTICES {
            self.vertices.push(MaskVertex::corner(sanitize_point(p)));
        }
        self.vertices.len().saturating_sub(1)
    }

    /// Clique sobre a âncora `hit` de um caminho em desenho: o primeiro ponto
    /// fecha o caminho (com três ou mais pontos). Devolve se fechou.
    pub fn close_on_first(&mut self, hit: Option<usize>) -> bool {
        let fecha = !self.closed && hit == Some(0) && self.vertices.len() >= 3;
        if fecha {
            self.closed = true;
        }
        fecha
    }

    /// Insere um novo vértice no segmento mais próximo de `p` (evitando laços cruzados).
    /// Devolve o índice do vértice inserido.
    pub fn insert_vertex_on_nearest_segment(&mut self, p: [f32; 2]) -> usize {
        let p = sanitize_point(p);
        if self.vertices.len() >= MAX_MASK_VERTICES {
            return self.vertices.len().saturating_sub(1);
        }
        let n = self.vertices.len();
        if n < 2 {
            self.vertices.push(MaskVertex::corner(p));
            return self.vertices.len().saturating_sub(1);
        }
        let seg_count = if self.closed { n } else { n - 1 };
        let mut best_seg = n - 1;
        let mut best_dist2 = f32::INFINITY;
        for i in 0..seg_count {
            let a = self.vertices[i].point;
            let b = self.vertices[(i + 1) % n].point;
            let abx = b[0] - a[0];
            let aby = b[1] - a[1];
            let len2 = abx * abx + aby * aby;
            let t = if len2 > 1e-8 {
                (((p[0] - a[0]) * abx + (p[1] - a[1]) * aby) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let proj = [a[0] + abx * t, a[1] + aby * t];
            let d2 = (p[0] - proj[0]).powi(2) + (p[1] - proj[1]).powi(2);
            if d2 < best_dist2 {
                best_dist2 = d2;
                best_seg = i;
            }
        }
        let insert_idx = (best_seg + 1).min(self.vertices.len());
        self.vertices.insert(insert_idx, MaskVertex::corner(p));
        insert_idx
    }

    /// Alterna o vértice `idx` entre canto vivo (sem tangentes) e nó suave Bézier.
    pub fn toggle_vertex_tangent(&mut self, idx: usize) {
        let n = self.vertices.len();
        if idx >= n || n < 2 {
            return;
        }
        let v = self.vertices[idx];
        let has_handles = v.handle_in[0].abs() > 1e-4
            || v.handle_in[1].abs() > 1e-4
            || v.handle_out[0].abs() > 1e-4
            || v.handle_out[1].abs() > 1e-4;
        if has_handles {
            self.vertices[idx].handle_in = [0.0, 0.0];
            self.vertices[idx].handle_out = [0.0, 0.0];
        } else {
            let prev = self.vertices[(idx + n - 1) % n].point;
            let next = self.vertices[(idx + 1) % n].point;
            let tx = (next[0] - prev[0]) * 0.2;
            let ty = (next[1] - prev[1]) * 0.2;
            self.vertices[idx].handle_in = [-tx, -ty];
            self.vertices[idx].handle_out = [tx, ty];
        }
    }

    /// Caixa envolvente normalizada `(min, max)` da curva achatada e dos vértices.
    /// Devolve `None` quando não há vértices finitos.
    pub fn bounds(&self) -> Option<([f32; 2], [f32; 2])> {
        if self.vertices.is_empty() {
            return None;
        }
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        let mut acc = |p: [f32; 2]| {
            if p[0].is_finite() && p[1].is_finite() {
                min_x = min_x.min(p[0]);
                min_y = min_y.min(p[1]);
                max_x = max_x.max(p[0]);
                max_y = max_y.max(p[1]);
            }
        };
        for v in &self.vertices {
            acc(v.point);
        }
        for p in self.flatten(16) {
            acc(p);
        }
        if min_x.is_finite() && min_y.is_finite() && max_x.is_finite() && max_y.is_finite() {
            Some(([min_x, min_y], [max_x, max_y]))
        } else {
            None
        }
    }

    /// Centro geométrico (ponto médio da caixa envolvente) em coordenadas normalizadas.
    pub fn center(&self) -> Option<[f32; 2]> {
        self.bounds()
            .map(|(lo, hi)| [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5])
    }

    /// Espelha a máscara na horizontal em torno do próprio centro (incluindo tangentes).
    pub fn flip_horizontal(&mut self) {
        let Some([cx, _]) = self.center() else {
            return;
        };
        for v in &mut self.vertices {
            v.point[0] = (2.0 * cx - v.point[0]).clamp(-2.0, 3.0);
            v.handle_in[0] = (-v.handle_in[0]).clamp(-2.0, 2.0);
            v.handle_out[0] = (-v.handle_out[0]).clamp(-2.0, 2.0);
        }
    }

    /// Espelha a máscara na vertical em torno do próprio centro (incluindo tangentes).
    pub fn flip_vertical(&mut self) {
        let Some([_, cy]) = self.center() else {
            return;
        };
        for v in &mut self.vertices {
            v.point[1] = (2.0 * cy - v.point[1]).clamp(-2.0, 3.0);
            v.handle_in[1] = (-v.handle_in[1]).clamp(-2.0, 2.0);
            v.handle_out[1] = (-v.handle_out[1]).clamp(-2.0, 2.0);
        }
    }

    /// Escala vértices e tangentes em torno do pivô normalizado `pivot`.
    pub fn scale_about(&mut self, pivot: [f32; 2], sx: f32, sy: f32) {
        if !pivot[0].is_finite()
            || !pivot[1].is_finite()
            || !sx.is_finite()
            || !sy.is_finite()
            || sx.abs() < 1e-5
            || sy.abs() < 1e-5
        {
            return;
        }
        let sx = sx.clamp(-100.0, 100.0);
        let sy = sy.clamp(-100.0, 100.0);
        for v in &mut self.vertices {
            v.point[0] = (pivot[0] + (v.point[0] - pivot[0]) * sx).clamp(-2.0, 3.0);
            v.point[1] = (pivot[1] + (v.point[1] - pivot[1]) * sy).clamp(-2.0, 3.0);
            v.handle_in[0] = (v.handle_in[0] * sx).clamp(-2.0, 2.0);
            v.handle_in[1] = (v.handle_in[1] * sy).clamp(-2.0, 2.0);
            v.handle_out[0] = (v.handle_out[0] * sx).clamp(-2.0, 2.0);
            v.handle_out[1] = (v.handle_out[1] * sy).clamp(-2.0, 2.0);
        }
    }

    /// Gira vértices e tangentes em torno de `pivot` respeitando a proporção do
    /// quadro (`frame_w` × `frame_h`), para que quadros 16:9 não cisalhem a forma.
    pub fn rotate_in_frame(&mut self, pivot: [f32; 2], angle_deg: f32, frame_w: f32, frame_h: f32) {
        if !pivot[0].is_finite()
            || !pivot[1].is_finite()
            || !angle_deg.is_finite()
            || !frame_w.is_finite()
            || !frame_h.is_finite()
            || frame_w <= 0.0
            || frame_h <= 0.0
        {
            return;
        }
        let (sn, cs) = angle_deg.to_radians().sin_cos();
        let px = pivot[0] * frame_w;
        let py = pivot[1] * frame_h;
        let rot_vec = |vx: f32, vy: f32| -> [f32; 2] {
            let rx = vx * cs - vy * sn;
            let ry = vx * sn + vy * cs;
            [rx / frame_w, ry / frame_h]
        };
        for v in &mut self.vertices {
            let dx = v.point[0] * frame_w - px;
            let dy = v.point[1] * frame_h - py;
            let [nx, ny] = rot_vec(dx, dy);
            v.point[0] = (pivot[0] + nx).clamp(-2.0, 3.0);
            v.point[1] = (pivot[1] + ny).clamp(-2.0, 3.0);

            let hi = rot_vec(v.handle_in[0] * frame_w, v.handle_in[1] * frame_h);
            v.handle_in = [hi[0].clamp(-2.0, 2.0), hi[1].clamp(-2.0, 2.0)];

            let ho = rot_vec(v.handle_out[0] * frame_w, v.handle_out[1] * frame_h);
            v.handle_out = [ho[0].clamp(-2.0, 2.0), ho[1].clamp(-2.0, 2.0)];
        }
    }

    /// Verifica se o ponto normalizado `p` está perto do contorno da máscara
    /// (tolerâncias normalizadas `tol_x`, `tol_y`).
    pub fn hit_outline(&self, p: [f32; 2], tol_x: f32, tol_y: f32) -> bool {
        if !p[0].is_finite()
            || !p[1].is_finite()
            || !tol_x.is_finite()
            || !tol_y.is_finite()
            || tol_x <= 0.0
            || tol_y <= 0.0
        {
            return false;
        }
        let poly = self.flatten(16);
        let n = poly.len();
        if n < 2 {
            return false;
        }
        let seg_count = if self.closed { n } else { n - 1 };
        for i in 0..seg_count {
            let a = poly[i];
            let b = poly[(i + 1) % n];
            let ax = a[0] / tol_x;
            let ay = a[1] / tol_y;
            let bx = b[0] / tol_x;
            let by = b[1] / tol_y;
            let px = p[0] / tol_x;
            let py = p[1] / tol_y;
            let abx = bx - ax;
            let aby = by - ay;
            let len2 = abx * abx + aby * aby;
            let t = if len2 > 1e-8 {
                (((px - ax) * abx + (py - ay) * aby) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let qx = ax + abx * t;
            let qy = ay + aby * t;
            if (px - qx).powi(2) + (py - qy).powi(2) <= 1.0 {
                return true;
            }
        }
        false
    }

    /// Saneia vértices contra entradas hostis (NaN/infinito e quantidade excessiva).
    pub fn sanitize(&mut self) {
        if self.vertices.len() > MAX_MASK_VERTICES {
            self.vertices.truncate(MAX_MASK_VERTICES);
        }
        for v in &mut self.vertices {
            for c in &mut v.point {
                *c = if c.is_finite() {
                    c.clamp(-2.0, 3.0)
                } else {
                    0.5
                };
            }
            for c in v.handle_in.iter_mut().chain(v.handle_out.iter_mut()) {
                *c = if c.is_finite() {
                    c.clamp(-2.0, 2.0)
                } else {
                    0.0
                };
            }
        }
    }
}

/// Uma máscara individual (caminho + parâmetros próprios) em um conjunto multi-máscara.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaskLayer {
    pub path: MaskPath,
    #[serde(default)]
    pub feather: f32,
    #[serde(default = "default_opacity")]
    pub opacity: f32,
    #[serde(default)]
    pub expansion: f32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub invert: bool,
}

impl Default for MaskLayer {
    fn default() -> Self {
        Self::empty()
    }
}

impl MaskLayer {
    pub fn empty() -> Self {
        Self {
            path: MaskPath::empty(),
            feather: 0.0,
            opacity: 1.0,
            expansion: 0.0,
            invert: false,
        }
    }

    pub fn from_path(path: MaskPath) -> Self {
        Self {
            path,
            ..Self::empty()
        }
    }

    pub fn interpolate(&self, other: &Self, t: f32) -> Self {
        let t = if t.is_finite() {
            t.clamp(0.0, 1.0)
        } else {
            0.0
        };
        Self {
            path: self.path.interpolate(&other.path, t),
            feather: self.feather + (other.feather - self.feather) * t,
            opacity: self.opacity + (other.opacity - self.opacity) * t,
            expansion: self.expansion + (other.expansion - self.expansion) * t,
            invert: self.invert,
        }
    }

    pub fn sanitize(&mut self) {
        self.path.sanitize();
        self.feather = clamp_feather(self.feather);
        self.opacity = clamp_opacity(self.opacity);
        self.expansion = clamp_expansion(self.expansion);
    }
}

/// Quadro-chave de animação de máscara.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaskKeyframe {
    pub time: Ticks,
    pub path: MaskPath,
    #[serde(default)]
    pub feather: f32,
    #[serde(default = "default_opacity")]
    pub opacity: f32,
    #[serde(default)]
    pub expansion: f32,
    #[serde(default)]
    pub curve: Curve,
    /// Suavidade da curva de interpolação (`0..=100`, igual à linha de Posição).
    #[serde(default)]
    pub smoothness: f32,
    /// Máscaras adicionais animadas no mesmo quadro-chave (índices `1..`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_masks: Vec<MaskLayer>,
}

impl MaskKeyframe {
    pub fn smoothness_safe(&self) -> f32 {
        if self.smoothness.is_finite() {
            self.smoothness.clamp(0.0, 100.0)
        } else {
            0.0
        }
    }
}

fn default_opacity() -> f32 {
    1.0
}

/// De que lado da borda a suavização acontece (Pan/Crop do VEGAS Pro).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MaskFeatherType {
    /// A transição fica toda dentro da forma.
    Inside,
    /// A transição fica centrada na borda (comportamento anterior).
    #[default]
    Both,
    /// A transição fica toda fora da forma.
    Outside,
}

impl MaskFeatherType {
    /// Quanto a forma cresce (ou encolhe) antes de borrar com raio `feather`,
    /// para a transição cair do lado escolhido.
    pub fn expansion_shift(self, feather: f32) -> f32 {
        match self {
            Self::Inside => -feather,
            Self::Both => 0.0,
            Self::Outside => feather,
        }
    }
}

/// Dados completos do efeito de Máscara Bézier (suporta múltiplas máscaras e *Aplicar a FX*).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BezierMaskData {
    pub default_path: MaskPath,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keyframes: Vec<MaskKeyframe>,
    #[serde(default)]
    pub mode: MaskBlendMode,
    #[serde(default)]
    pub feather: f32,
    #[serde(default = "default_opacity")]
    pub opacity: f32,
    #[serde(default)]
    pub expansion: f32,
    #[serde(default)]
    pub invert: bool,
    /// De que lado da borda a suavização é aplicada (*Dentro*, *Nos dois lados*, *Fora*).
    #[serde(default)]
    pub feather_type: MaskFeatherType,
    /// Quando `true`, restringe os efeitos do evento (FX) à área mascarada em vez
    /// de recortar o alfa do evento (opção *Aplicar a FX* do Pan/Crop do VEGAS Pro).
    #[serde(default, skip_serializing_if = "is_false")]
    pub apply_to_fx: bool,
    /// Máscaras adicionais além da principal (`default_path`), combinadas por modo Positivo/Negativo.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_masks: Vec<MaskLayer>,
}

impl Default for BezierMaskData {
    fn default() -> Self {
        Self {
            default_path: MaskPath::default(),
            keyframes: Vec::new(),
            mode: MaskBlendMode::Add,
            feather: 0.0,
            opacity: 1.0,
            expansion: 0.0,
            invert: false,
            feather_type: MaskFeatherType::Both,
            apply_to_fx: false,
            extra_masks: Vec::new(),
        }
    }
}

impl BezierMaskData {
    /// Máscara do Pan/Crop recém-ligada: sem forma nenhuma, a área fica limpa
    /// até o usuário desenhar ou escolher uma forma.
    pub fn empty() -> Self {
        Self {
            default_path: MaskPath::empty(),
            ..Self::default()
        }
    }

    /// Saneia caminhos, máscaras extras e quadros-chave contra arquivos hostis (§0.4).
    pub fn sanitize(&mut self) {
        self.default_path.sanitize();
        self.feather = clamp_feather(self.feather);
        self.opacity = clamp_opacity(self.opacity);
        self.expansion = clamp_expansion(self.expansion);
        let max_extra = MAX_MASKS_PER_EVENT.saturating_sub(1);
        if self.extra_masks.len() > max_extra {
            self.extra_masks.truncate(max_extra);
        }
        for m in &mut self.extra_masks {
            m.sanitize();
        }
        if self.keyframes.len() > MAX_MASK_KEYFRAMES {
            self.keyframes.truncate(MAX_MASK_KEYFRAMES);
        }
        for k in &mut self.keyframes {
            k.time = k.time.clamp_safe(Ticks::ZERO, Ticks::MAX);
            k.path.sanitize();
            k.feather = clamp_feather(k.feather);
            k.opacity = clamp_opacity(k.opacity);
            k.expansion = clamp_expansion(k.expansion);
            k.smoothness = k.smoothness_safe();
            if k.extra_masks.len() > max_extra {
                k.extra_masks.truncate(max_extra);
            }
            for m in &mut k.extra_masks {
                m.sanitize();
            }
        }
        self.keyframes.sort_by_key(|k| k.time);
    }

    /// Quantidade de máscaras neste conjunto (sempre `1..=MAX_MASKS_PER_EVENT`).
    pub fn mask_count(&self) -> usize {
        let extra = self
            .extra_masks
            .len()
            .max(
                self.keyframes
                    .iter()
                    .map(|k| k.extra_masks.len())
                    .max()
                    .unwrap_or(0),
            )
            .min(MAX_MASKS_PER_EVENT.saturating_sub(1));
        1 + extra
    }

    /// Avalia todas as máscaras (principal + extras) no instante `t`.
    pub fn evaluate_layers_at(&self, t: Ticks) -> Vec<MaskLayer> {
        let count = self.mask_count();
        let (p0, f0, o0, e0) = self.evaluate_at(t);
        let mut out = Vec::with_capacity(count);
        out.push(MaskLayer {
            path: p0,
            feather: clamp_feather(f0),
            opacity: clamp_opacity(o0),
            expansion: clamp_expansion(e0),
            invert: self.invert,
        });

        let extra_count = count.saturating_sub(1);
        if extra_count == 0 {
            return out;
        }
        let default_extra = |idx: usize| -> MaskLayer {
            self.extra_masks
                .get(idx)
                .cloned()
                .unwrap_or_else(MaskLayer::empty)
        };

        if self.keyframes.is_empty() {
            for idx in 0..extra_count {
                out.push(default_extra(idx));
            }
            return out;
        }
        if t <= self.keyframes[0].time {
            let k = &self.keyframes[0];
            for idx in 0..extra_count {
                out.push(
                    k.extra_masks
                        .get(idx)
                        .cloned()
                        .unwrap_or_else(|| default_extra(idx)),
                );
            }
            return out;
        }
        let last_idx = self.keyframes.len() - 1;
        if t >= self.keyframes[last_idx].time {
            let k = &self.keyframes[last_idx];
            for idx in 0..extra_count {
                out.push(
                    k.extra_masks
                        .get(idx)
                        .cloned()
                        .unwrap_or_else(|| default_extra(idx)),
                );
            }
            return out;
        }

        for i in 0..last_idx {
            let k0 = &self.keyframes[i];
            let k1 = &self.keyframes[i + 1];
            if t >= k0.time && t <= k1.time {
                let lin = t.fraction_in(k0.time, k1.time);
                let progress = Self::shape_progress(k0.curve, k0.smoothness_safe(), lin);
                for idx in 0..extra_count {
                    let a = k0
                        .extra_masks
                        .get(idx)
                        .cloned()
                        .unwrap_or_else(|| default_extra(idx));
                    let b = k1
                        .extra_masks
                        .get(idx)
                        .cloned()
                        .unwrap_or_else(|| default_extra(idx));
                    out.push(a.interpolate(&b, progress));
                }
                return out;
            }
        }
        for idx in 0..extra_count {
            out.push(default_extra(idx));
        }
        out
    }

    /// Grava todas as máscaras avaliadas no instante `t` (atualiza quadro existente dentro de `tol`
    /// ou cria um novo quadro-chave quando já há animação).
    pub fn set_layers_at(&mut self, t: Ticks, tol: Ticks, mut layers: Vec<MaskLayer>) {
        if layers.is_empty() {
            layers.push(MaskLayer::empty());
        }
        layers.truncate(MAX_MASKS_PER_EVENT);
        for l in &mut layers {
            l.sanitize();
        }
        let first = layers.remove(0);
        self.invert = first.invert;
        let extras = layers;

        if self.keyframes.is_empty() {
            self.default_path = first.path;
            self.feather = first.feather;
            self.opacity = first.opacity;
            self.expansion = first.expansion;
            self.extra_masks = extras;
            return;
        }
        // Mantém a contagem e os modos (`invert`) das máscaras extras alinhados.
        if self.extra_masks.len() < extras.len() {
            self.extra_masks
                .extend(extras.iter().skip(self.extra_masks.len()).cloned());
        } else if self.extra_masks.len() > extras.len() {
            self.extra_masks.truncate(extras.len());
        }
        for (dst, src) in self.extra_masks.iter_mut().zip(extras.iter()) {
            dst.invert = src.invert;
        }
        // Propaga o flag Positiva/Negativa de cada máscara extra aos quadros-chave.
        for k in &mut self.keyframes {
            for (idx, src) in extras.iter().enumerate() {
                if let Some(km) = k.extra_masks.get_mut(idx) {
                    km.invert = src.invert;
                }
            }
        }
        if let Some(k) = self
            .keyframes
            .iter_mut()
            .find(|k| k.time.abs_diff(t) <= tol)
        {
            k.path = first.path;
            k.feather = first.feather;
            k.opacity = first.opacity;
            k.expansion = first.expansion;
            k.extra_masks = extras;
            return;
        }
        let (curve, smoothness) = self
            .active_key_index(t, tol)
            .and_then(|i| self.keyframes.get(i))
            .map(|k| (k.curve, k.smoothness_safe()))
            .unwrap_or((Curve::Smooth, 0.0));
        self.keyframes.push(MaskKeyframe {
            time: t.max(Ticks::ZERO),
            path: first.path,
            feather: first.feather,
            opacity: first.opacity,
            expansion: first.expansion,
            curve,
            smoothness,
            extra_masks: extras,
        });
        self.keyframes.sort_by_key(|k| k.time);
    }

    /// Acrescenta uma nova máscara ao conjunto (sincronizada em todos os quadros-chave).
    /// Devolve o índice da nova máscara (ou a última se já atingiu `MAX_MASKS_PER_EVENT`).
    pub fn add_mask(&mut self, mut layer: MaskLayer) -> usize {
        layer.sanitize();
        let max_extra = MAX_MASKS_PER_EVENT.saturating_sub(1);
        if self.extra_masks.len() >= max_extra {
            return self.mask_count().saturating_sub(1);
        }
        self.extra_masks.push(layer.clone());
        let target_extra = self.extra_masks.len();
        for k in &mut self.keyframes {
            while k.extra_masks.len() + 1 < target_extra {
                k.extra_masks.push(MaskLayer::empty());
            }
            if k.extra_masks.len() < target_extra {
                k.extra_masks.push(layer.clone());
            }
        }
        target_extra
    }

    /// Duplica a máscara de índice `idx` com deslocamento `offset`, preservando
    /// a animação de quadros-chave caso existam. Devolve o índice da cópia.
    pub fn duplicate_mask(&mut self, idx: usize, t: Ticks, offset: [f32; 2]) -> Option<usize> {
        let count = self.mask_count();
        if idx >= count || count >= MAX_MASKS_PER_EVENT {
            return None;
        }
        let layers_now = self.evaluate_layers_at(t);
        let mut copy_default = layers_now.get(idx)?.clone();
        copy_default.path.translate(offset[0], offset[1]);
        copy_default.sanitize();

        self.extra_masks.push(copy_default.clone());
        let target_extra = self.extra_masks.len();
        for k in &mut self.keyframes {
            let mut k_copy = if idx == 0 {
                MaskLayer {
                    path: k.path.clone(),
                    feather: k.feather,
                    opacity: k.opacity,
                    expansion: k.expansion,
                    invert: self.invert,
                }
            } else {
                k.extra_masks
                    .get(idx - 1)
                    .cloned()
                    .unwrap_or_else(|| copy_default.clone())
            };
            k_copy.path.translate(offset[0], offset[1]);
            k_copy.sanitize();
            while k.extra_masks.len() + 1 < target_extra {
                k.extra_masks.push(MaskLayer::empty());
            }
            if k.extra_masks.len() < target_extra {
                k.extra_masks.push(k_copy);
            }
        }
        Some(target_extra)
    }

    /// Remove a máscara de índice `idx` (ou limpa o caminho se for a única).
    /// Devolve o índice da máscara que deve ficar selecionada.
    pub fn remove_mask(&mut self, idx: usize) -> usize {
        let count = self.mask_count();
        if count <= 1 {
            self.default_path = MaskPath::empty();
            for k in &mut self.keyframes {
                k.path = MaskPath::empty();
            }
            return 0;
        }
        if idx == 0 {
            if !self.extra_masks.is_empty() {
                let next = self.extra_masks.remove(0);
                self.default_path = next.path;
                self.feather = next.feather;
                self.opacity = next.opacity;
                self.expansion = next.expansion;
                self.invert = next.invert;
            }
            for k in &mut self.keyframes {
                if !k.extra_masks.is_empty() {
                    let next = k.extra_masks.remove(0);
                    k.path = next.path;
                    k.feather = next.feather;
                    k.opacity = next.opacity;
                    k.expansion = next.expansion;
                } else {
                    k.path = MaskPath::empty();
                }
            }
            return 0;
        }
        let ex_idx = idx - 1;
        if ex_idx < self.extra_masks.len() {
            self.extra_masks.remove(ex_idx);
        }
        for k in &mut self.keyframes {
            if ex_idx < k.extra_masks.len() {
                k.extra_masks.remove(ex_idx);
            }
        }
        idx.saturating_sub(1)
            .min(self.mask_count().saturating_sub(1))
    }

    /// Indica se existe ao menos uma máscara fechada com área no instante `t`.
    pub fn has_any_area(&self, t: Ticks) -> bool {
        self.evaluate_layers_at(t).iter().any(|l| l.path.has_area())
    }

    /// Rasteriza e combina todas as máscaras ativas (Positivas e Negativas) em um
    /// mapa alfa `[0.0..=1.0]` de tamanho `w * h`. Devolve `None` se nenhuma máscara
    /// tiver área fechada.
    pub fn render_combined_alpha(&self, w: usize, h: usize, t: Ticks) -> Option<Vec<f32>> {
        if w == 0 || h == 0 {
            return None;
        }
        let layers = self.evaluate_layers_at(t);
        let active: Vec<&MaskLayer> = layers.iter().filter(|l| l.path.has_area()).collect();
        if active.is_empty() {
            return None;
        }
        let len = w.checked_mul(h)?;
        let has_positive = active.iter().any(|l| !l.invert);

        let raster_layer = |l: &MaskLayer| -> (Vec<f32>, f32) {
            let poly = l.path.flatten(16);
            let f = clamp_feather(l.feather);
            let feathered = f > 0.5;
            let shift = if feathered {
                self.feather_type.expansion_shift(f)
            } else {
                0.0
            };
            let mut cov = rasterize_mask(&poly, w, h, clamp_expansion(l.expansion) + shift);
            if feathered {
                apply_feather(&mut cov, w, h, f);
            }
            (cov, clamp_opacity(l.opacity))
        };

        let mut combined = if has_positive {
            let mut max_pos_op = 0.0_f32;
            let mut pos_cov = vec![0.0_f32; len];
            for l in active.iter().filter(|l| !l.invert) {
                let (cov, op) = raster_layer(l);
                max_pos_op = max_pos_op.max(op);
                for (dst, &c) in pos_cov.iter_mut().zip(cov.iter()) {
                    *dst = (*dst).max(c.clamp(0.0, 1.0) * op);
                }
            }
            let base = 1.0 - max_pos_op;
            for v in &mut pos_cov {
                *v = (base + *v).clamp(0.0, 1.0);
            }
            pos_cov
        } else {
            vec![1.0_f32; len]
        };

        for l in active.iter().filter(|l| l.invert) {
            let (cov, op) = raster_layer(l);
            for (dst, &c) in combined.iter_mut().zip(cov.iter()) {
                let cut = (1.0 - c.clamp(0.0, 1.0) * op).clamp(0.0, 1.0);
                *dst = (*dst * cut).clamp(0.0, 1.0);
            }
        }
        Some(combined)
    }

    /// Aplica a(s) máscara(s) no instante `t` sobre `f`. Sem área desenhada, o quadro
    /// fica intacto (devolve `false`): máscara vazia não esconde o evento.
    pub fn apply_to_frame(&self, f: &mut Frame, t: Ticks) -> bool {
        if self.extra_masks.is_empty() && self.mode != MaskBlendMode::Add {
            let (path, feather, opacity, expansion) = self.evaluate_at(t);
            if !path.has_area() {
                return false;
            }
            let poly = path.flatten(16);
            let feathered = feather > 0.5;
            let shift = if feathered {
                self.feather_type.expansion_shift(feather)
            } else {
                0.0
            };
            let mut mask = rasterize_mask(&poly, f.w, f.h, expansion + shift);
            if feathered {
                apply_feather(&mut mask, f.w, f.h, feather);
            }
            apply_mask_to_frame(f, &mask, self.mode, opacity, self.invert);
            return true;
        }
        let Some(combined) = self.render_combined_alpha(f.w, f.h, t) else {
            return false;
        };
        if f.px.len() != combined.len() {
            return false;
        }
        for (p, &m) in f.px.iter_mut().zip(combined.iter()) {
            let factor = m.clamp(0.0, 1.0);
            p[0] *= factor;
            p[1] *= factor;
            p[2] *= factor;
            p[3] *= factor;
        }
        true
    }

    /// Mistura o quadro com efeitos (`effected`) sobre o quadro original (`original`)
    /// usando a área mascarada em `t` (*Aplicar a FX* = Sim).
    pub fn blend_fx_with_mask(&self, original: &Frame, effected: &mut Frame, t: Ticks) -> bool {
        if original.w != effected.w
            || original.h != effected.h
            || original.px.len() != effected.px.len()
        {
            return false;
        }
        let Some(mask) = self.render_combined_alpha(effected.w, effected.h, t) else {
            return false;
        };
        if mask.len() != effected.px.len() {
            return false;
        }
        for ((dst, src), &m) in effected
            .px
            .iter_mut()
            .zip(original.px.iter())
            .zip(mask.iter())
        {
            let m = m.clamp(0.0, 1.0);
            let inv = 1.0 - m;
            dst[0] = src[0] * inv + dst[0] * m;
            dst[1] = src[1] * inv + dst[1] * m;
            dst[2] = src[2] * inv + dst[2] * m;
            dst[3] = src[3] * inv + dst[3] * m;
        }
        true
    }

    /// Aplica curva e suavidade (`0..=100`) sobre o progresso linear `[0, 1]`,
    /// com a mesma matemática de `eval_pan_crop_smooth`.
    pub fn shape_progress(curve: Curve, smoothness: f32, lin: f32) -> f32 {
        let mut u = curve.shape(lin.clamp(0.0, 1.0));
        let sm = if smoothness.is_finite() {
            (smoothness * 0.01).clamp(0.0, 1.0)
        } else {
            0.0
        };
        if sm > 0.0 && curve != Curve::Hold {
            let hermite = u * u * (3.0 - 2.0 * u);
            let quintic = u * u * u * (u * (u * 6.0 - 15.0) + 10.0);
            let target = hermite * (1.0 - sm) + quintic * sm;
            u = u + (target - u) * sm;
        }
        u.clamp(0.0, 1.0)
    }

    /// Índice do quadro-chave ativo no tempo `t` (último `<= t + tol`, ou 0).
    pub fn active_key_index(&self, t: Ticks, tol: Ticks) -> Option<usize> {
        if self.keyframes.is_empty() {
            return None;
        }
        Some(
            self.keyframes
                .iter()
                .rposition(|k| k.time <= t + tol)
                .unwrap_or(0),
        )
    }

    /// Atualiza o estado da máscara no tempo `t`: quando não há quadros-chave,
    /// altera o caminho padrão; quando já há quadros-chave, atualiza o quadro
    /// dentro de `tol` (preservando curva e suavidade) ou cria um novo quadro.
    pub fn set_at(
        &mut self,
        t: Ticks,
        tol: Ticks,
        path: MaskPath,
        feather: f32,
        opacity: f32,
        expansion: f32,
    ) {
        let feather = if feather.is_finite() {
            feather.clamp(0.0, 100.0)
        } else {
            0.0
        };
        let opacity = if opacity.is_finite() {
            opacity.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let expansion = if expansion.is_finite() {
            expansion.clamp(-100.0, 100.0)
        } else {
            0.0
        };
        if self.keyframes.is_empty() {
            self.default_path = path;
            self.feather = feather;
            self.opacity = opacity;
            self.expansion = expansion;
            return;
        }
        if let Some(k) = self
            .keyframes
            .iter_mut()
            .find(|k| k.time.abs_diff(t) <= tol)
        {
            k.path = path;
            k.feather = feather;
            k.opacity = opacity;
            k.expansion = expansion;
            return;
        }
        let (curve, smoothness) = self
            .active_key_index(t, tol)
            .and_then(|i| self.keyframes.get(i))
            .map(|k| (k.curve, k.smoothness_safe()))
            .unwrap_or((Curve::Smooth, 0.0));
        let extra_masks: Vec<MaskLayer> = self.evaluate_layers_at(t).into_iter().skip(1).collect();
        self.keyframes.push(MaskKeyframe {
            time: t.max(Ticks::ZERO),
            path,
            feather,
            opacity,
            expansion,
            curve,
            smoothness,
            extra_masks,
        });
        self.keyframes.sort_by_key(|k| k.time);
    }

    /// Garante que exista um quadro-chave em `t` (dentro de `tol`) e devolve o índice dele.
    pub fn ensure_key_at(&mut self, t: Ticks, tol: Ticks) -> usize {
        if let Some(idx) = self
            .keyframes
            .iter()
            .position(|k| k.time.abs_diff(t) <= tol)
        {
            return idx;
        }
        let mut layers = self.evaluate_layers_at(t);
        let first = if layers.is_empty() {
            MaskLayer::empty()
        } else {
            layers.remove(0)
        };
        let (curve, smoothness) = self
            .active_key_index(t, tol)
            .and_then(|i| self.keyframes.get(i))
            .map(|k| (k.curve, k.smoothness_safe()))
            .unwrap_or((Curve::Smooth, 0.0));
        let clamped_t = t.max(Ticks::ZERO);
        self.keyframes.push(MaskKeyframe {
            time: clamped_t,
            path: first.path,
            feather: first.feather,
            opacity: first.opacity,
            expansion: first.expansion,
            curve,
            smoothness,
            extra_masks: layers,
        });
        self.keyframes.sort_by_key(|k| k.time);
        self.keyframes
            .iter()
            .position(|k| k.time == clamped_t)
            .unwrap_or(0)
    }

    /// Avalia a máscara no instante de tempo `t`.
    pub fn evaluate_at(&self, t: Ticks) -> (MaskPath, f32, f32, f32) {
        if self.keyframes.is_empty() {
            return (
                self.default_path.clone(),
                self.feather,
                self.opacity,
                self.expansion,
            );
        }

        // Antes do primeiro quadro-chave
        if t <= self.keyframes[0].time {
            let k = &self.keyframes[0];
            return (k.path.clone(), k.feather, k.opacity, k.expansion);
        }

        // Depois do último quadro-chave
        let last_idx = self.keyframes.len() - 1;
        if t >= self.keyframes[last_idx].time {
            let k = &self.keyframes[last_idx];
            return (k.path.clone(), k.feather, k.opacity, k.expansion);
        }

        // Busca entre dois quadros-chave aplicando curva e suavidade
        for i in 0..last_idx {
            let k0 = &self.keyframes[i];
            let k1 = &self.keyframes[i + 1];
            if t >= k0.time && t <= k1.time {
                let lin = t.fraction_in(k0.time, k1.time);
                let progress = Self::shape_progress(k0.curve, k0.smoothness_safe(), lin);
                let path = k0.path.interpolate(&k1.path, progress);
                let feather = k0.feather + (k1.feather - k0.feather) * progress;
                let opacity = k0.opacity + (k1.opacity - k0.opacity) * progress;
                let expansion = k0.expansion + (k1.expansion - k0.expansion) * progress;
                return (path, feather, opacity, expansion);
            }
        }

        (
            self.default_path.clone(),
            self.feather,
            self.opacity,
            self.expansion,
        )
    }
}

// ---------------------------------------------------------------------------
// Rasterização, Suavização (Feathering) e Aplicação
// ---------------------------------------------------------------------------

/// Rasteriza um polígono normalizado (0.0..1.0) em uma máscara de cobertura com anti-aliasing.
pub fn rasterize_mask(
    polygon: &[[f32; 2]],
    width: usize,
    height: usize,
    expansion_px: f32,
) -> Vec<f32> {
    if width == 0 || height == 0 {
        return Vec::new();
    }
    if polygon.len() < 3 {
        return vec![0.0; width * height];
    }

    let w = width as f32;
    let h = height as f32;

    // Converte para coordenadas de pixel e aplica expansão simples se solicitada
    let mut poly_px = Vec::with_capacity(polygon.len());
    let (mut cx, mut cy) = (0.0f32, 0.0f32);
    for p in polygon {
        let px = p[0] * w;
        let py = p[1] * h;
        cx += px;
        cy += py;
        poly_px.push([px, py]);
    }
    let inv_len = 1.0 / polygon.len() as f32;
    cx *= inv_len;
    cy *= inv_len;

    if expansion_px.abs() > 1e-3 {
        for p in &mut poly_px {
            let dx = p[0] - cx;
            let dy = p[1] - cy;
            let len = (dx * dx + dy * dy).sqrt().max(1e-4);
            p[0] += (dx / len) * expansion_px;
            p[1] += (dy / len) * expansion_px;
        }
    }

    let mut mask = vec![0.0f32; width * height];
    let n = poly_px.len();
    let mut intersections = Vec::with_capacity(16);

    for y in 0..height {
        let y_scan = y as f32 + 0.5;
        intersections.clear();

        for i in 0..n {
            let j = if i + 1 < n { i + 1 } else { 0 };
            let p0 = poly_px[i];
            let p1 = poly_px[j];

            if (p0[1] <= y_scan && p1[1] > y_scan) || (p1[1] <= y_scan && p0[1] > y_scan) {
                let dy = p1[1] - p0[1];
                if dy.abs() > 1e-5 {
                    let t = (y_scan - p0[1]) / dy;
                    let x = p0[0] + t * (p1[0] - p0[0]);
                    intersections.push(x);
                }
            }
        }

        intersections.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));

        let row_start = y * width;
        let mut idx = 0;
        while idx + 1 < intersections.len() {
            let x0 = intersections[idx].clamp(0.0, w);
            let x1 = intersections[idx + 1].clamp(0.0, w);

            let i0 = x0.floor() as usize;
            let i1 = (x1.ceil() as usize).min(width);

            for x in i0..i1 {
                let pixel_left = x as f32;
                let pixel_right = pixel_left + 1.0;
                let overlap_start = x0.max(pixel_left);
                let overlap_end = x1.min(pixel_right);
                let coverage = (overlap_end - overlap_start).max(0.0);

                if let Some(target) = mask.get_mut(row_start + x) {
                    *target = (*target + coverage).clamp(0.0, 1.0);
                }
            }
            idx += 2;
        }
    }

    mask
}

/// Aplica suavização (feathering) na máscara via filtro de desfoque separável em dois passos.
pub fn apply_feather(mask: &mut [f32], width: usize, height: usize, radius_px: f32) {
    if width == 0 || height == 0 || radius_px <= 0.5 {
        return;
    }
    let r = (radius_px.round() as usize).clamp(1, 128);
    let mut temp = vec![0.0f32; width * height];

    // Passo 1: Desfoque horizontal
    let div_h = (2 * r + 1) as f32;
    for y in 0..height {
        let row_offset = y * width;
        let mut sum = 0.0f32;

        // Inicializa a janela com extensão de borda
        let first_val = mask[row_offset];
        sum += first_val * r as f32;
        for k in 0..=r.min(width.saturating_sub(1)) {
            sum += mask[row_offset + k];
        }

        for x in 0..width {
            temp[row_offset + x] = sum / div_h;

            let left = if x >= r {
                mask[row_offset + x - r]
            } else {
                first_val
            };

            let right = if x + r + 1 < width {
                mask[row_offset + x + r + 1]
            } else {
                mask[row_offset + width - 1]
            };

            sum += right - left;
        }
    }

    // Passo 2: Desfoque vertical
    let div_v = (2 * r + 1) as f32;
    for x in 0..width {
        let mut sum = 0.0f32;
        let first_val = temp[x];
        sum += first_val * r as f32;
        for k in 0..=r.min(height.saturating_sub(1)) {
            sum += temp[k * width + x];
        }

        for y in 0..height {
            mask[y * width + x] = (sum / div_v).clamp(0.0, 1.0);

            let top = if y >= r {
                temp[(y - r) * width + x]
            } else {
                first_val
            };

            let bottom = if y + r + 1 < height {
                temp[(y + r + 1) * width + x]
            } else {
                temp[(height - 1) * width + x]
            };

            sum += bottom - top;
        }
    }
}

/// Aplica o buffer de máscara sobre os pixels RGBA pré-multiplicados de um `Frame`.
pub fn apply_mask_to_frame(
    f: &mut Frame,
    mask: &[f32],
    mode: MaskBlendMode,
    opacity: f32,
    invert: bool,
) {
    if f.px.len() != mask.len() {
        return;
    }

    let op = opacity.clamp(0.0, 1.0);

    for (p, &raw_m) in f.px.iter_mut().zip(mask.iter()) {
        let mut m = raw_m.clamp(0.0, 1.0);
        if invert {
            m = 1.0 - m;
        }

        let factor = match mode {
            MaskBlendMode::Add => 1.0 - op * (1.0 - m),
            MaskBlendMode::Subtract => 1.0 - op * m,
            MaskBlendMode::Multiply => m * op + (1.0 - op),
            MaskBlendMode::Invert => 1.0 - op * m,
        };

        let factor = factor.clamp(0.0, 1.0);
        p[0] *= factor;
        p[1] *= factor;
        p[2] *= factor;
        p[3] *= factor;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unificacao_das_formas_de_mascara_bezier() {
        // 1. Elipse com 4 vértices cúbicos e tangentes de kappa
        let el = MaskPath::ellipse([0.5, 0.5], [0.2, 0.2]);
        assert_eq!(el.vertices.len(), 4);
        assert!(el.closed);
        assert!(el.vertices[0].handle_out[0] > 0.0);

        // 2. Retângulo com 4 cantos vivos
        let rc = MaskPath::rect([0.1, 0.1], [0.9, 0.9]);
        assert_eq!(rc.vertices.len(), 4);
        assert_eq!(rc.vertices[0].handle_in, [0.0, 0.0]);
        assert_eq!(rc.vertices[0].handle_out, [0.0, 0.0]);

        // 3. Retângulo arredondado com 8 nós
        let rrc = MaskPath::rounded_rect([0.1, 0.1], [0.9, 0.9], 0.05);
        assert_eq!(rrc.vertices.len(), 8);

        // 4. Polígono com 5 vértices
        let poly = MaskPath::polygon(&[[0.5, 0.1], [0.9, 0.4], [0.7, 0.9], [0.3, 0.9], [0.1, 0.4]]);
        assert_eq!(poly.vertices.len(), 5);

        // 5. Interpolação / morfing sem pânico mesmo com contagens diferentes de vértices
        let morphed = el.interpolate(&rrc, 0.5);
        assert!(!morphed.vertices.is_empty());
    }

    #[test]
    fn rasterizacao_feather_e_modos_de_mesclagem() {
        let rect = MaskPath::rect([0.25, 0.25], [0.75, 0.75]);
        let poly = rect.flatten(4);
        let (w, h) = (100, 100);

        let mut mask = rasterize_mask(&poly, w, h, 0.0);
        assert_eq!(mask.len(), w * h);

        // Centro (50, 50) deve estar coberto (1.0)
        assert!(mask[50 * w + 50] > 0.99);
        // Canto exterior (5, 5) deve ser 0.0
        assert_eq!(mask[5 * w + 5], 0.0);

        // Aplicação de feathering
        apply_feather(&mut mask, w, h, 3.0);
        // O centro permanece alto e as bordas suavizadas
        assert!(mask[50 * w + 50] > 0.9);
        assert!(mask[25 * w + 25] > 0.1 && mask[25 * w + 25] < 0.9);

        // Teste em Frame
        let mut frame = Frame::new(w, h);
        frame.px.fill([1.0, 1.0, 1.0, 1.0]);

        apply_mask_to_frame(&mut frame, &mask, MaskBlendMode::Add, 1.0, false);
        // Centro mantém cor/alfa quase intacto
        assert!(frame.px[50 * w + 50][3] > 0.9);
        // Canto exterior foi cortado para 0
        assert!(frame.px[5 * w + 5][3] < 0.01);
    }

    /// Os pontos ficam na ordem dos cliques, como no VEGAS Pro. Antes, o 4º clique
    /// perto do 1º segmento entrava no meio do caminho e embaralhava o contorno.
    #[test]
    fn ancoras_do_desenho_seguem_a_ordem_dos_cliques() {
        let cliques = [[0.1, 0.1], [0.9, 0.1], [0.9, 0.9], [0.5, 0.15]];
        let mut p = MaskPath::empty();
        for c in cliques {
            p.add_anchor(c);
        }
        let pts: Vec<[f32; 2]> = p.vertices.iter().map(|v| v.point).collect();
        assert_eq!(pts, cliques);

        // fechado, o clique volta a inserir no segmento mais próximo
        assert!(p.close_on_first(Some(0)));
        assert_eq!(p.add_anchor([0.95, 0.5]), 2, "entre (0.9,0.1) e (0.9,0.9)");

        // entrada hostil não trava nem passa do limite
        let mut h = MaskPath::empty();
        for _ in 0..(MAX_MASK_VERTICES + 5) {
            h.add_anchor([f32::NAN, f32::INFINITY]);
        }
        assert_eq!(h.vertices.len(), MAX_MASK_VERTICES);
        assert_eq!(h.vertices[0].point, [0.5, 0.5]);
    }

    /// A máscara do Pan/Crop vinha com uma elipse pronta. Ela começa limpa, e
    /// ligada sem forma não esconde nada do evento.
    #[test]
    fn mascara_do_pan_crop_comeca_vazia_e_nao_recorta_sem_area() {
        let md = BezierMaskData::empty();
        assert!(md.default_path.vertices.is_empty());
        assert!(!md.default_path.has_area());
        assert!(
            MaskPath::default().has_area(),
            "o efeito Bézier mantém a forma inicial"
        );

        let (w, h) = (40, 30);
        let mut frame = Frame::new(w, h);
        frame.px.fill([0.5, 0.4, 0.3, 1.0]);
        let antes = frame.px.clone();
        assert!(!md.apply_to_frame(&mut frame, Ticks::ZERO));
        assert_eq!(frame.px, antes, "máscara vazia deixa o quadro intacto");

        // como no VEGAS Pro, cada clique acrescenta um ponto no fim do caminho
        // aberto, e nada é recortado enquanto o desenho não fecha
        let mut desenho = md.clone();
        for p in [[0.2, 0.2], [0.8, 0.2], [0.5, 0.9]] {
            desenho.default_path.add_anchor(p);
            assert!(!desenho.default_path.closed);
            assert!(!desenho.apply_to_frame(&mut frame, Ticks::ZERO));
        }
        assert_eq!(frame.px, antes);

        // clicar num ponto que não é o primeiro não fecha; o primeiro fecha
        assert!(!desenho.default_path.close_on_first(Some(2)));
        assert!(!desenho.default_path.has_area());
        assert!(desenho.default_path.close_on_first(Some(0)));
        assert!(desenho.default_path.has_area());
        assert!(desenho.apply_to_frame(&mut frame, Ticks::ZERO));
        assert!(frame.px[1][3] < 0.01, "fora do triângulo foi recortado");
        assert!(
            frame.px[(h / 2) * w + w / 2][3] > 0.9,
            "dentro continua visível"
        );
    }

    /// Suavizar dentro, nos dois lados ou fora (Pan/Crop do VEGAS Pro): a
    /// transição anda para dentro ou para fora da borda da forma.
    #[test]
    fn tipo_de_suavizacao_move_a_transicao_para_o_lado_escolhido() {
        let (w, h) = (40, 40);
        let alfa = |tipo: MaskFeatherType, x: usize| {
            let md = BezierMaskData {
                default_path: MaskPath::rect([0.25, 0.25], [0.75, 0.75]),
                feather: 4.0,
                feather_type: tipo,
                ..BezierMaskData::default()
            };
            let mut f = Frame::new(w, h);
            f.px.fill([1.0, 1.0, 1.0, 1.0]);
            assert!(md.apply_to_frame(&mut f, Ticks::ZERO));
            f.px[(h / 2) * w + x][3]
        };
        // borda direita em x = 30: um pixel dentro (28) e um fora (31)
        for x in [28, 31] {
            let (i, b, o) = (
                alfa(MaskFeatherType::Inside, x),
                alfa(MaskFeatherType::Both, x),
                alfa(MaskFeatherType::Outside, x),
            );
            assert!(i < b && b < o, "x={x}: dentro {i}, ambos {b}, fora {o}");
        }
        // projetos antigos (sem o campo) continuam com a borda centrada
        let antigo: BezierMaskData =
            serde_json::from_str(r#"{"default_path":{"vertices":[]}}"#).expect("json");
        assert_eq!(antigo.feather_type, MaskFeatherType::Both);
    }

    #[test]
    fn mascara_curva_suavidade_e_edicao_com_keyframes() {
        let mut md = BezierMaskData {
            default_path: MaskPath::rect([0.2, 0.2], [0.6, 0.6]),
            ..BezierMaskData::default()
        };
        let tol = Ticks::from_millis_i64(16);
        md.keyframes = vec![
            MaskKeyframe {
                time: Ticks::ZERO,
                path: MaskPath::rect([0.1, 0.1], [0.3, 0.3]),
                feather: 0.0,
                opacity: 1.0,
                expansion: 0.0,
                curve: Curve::Fast,
                smoothness: 0.0,
                extra_masks: Vec::new(),
            },
            MaskKeyframe {
                time: Ticks::from_secs_i64(2),
                path: MaskPath::rect([0.5, 0.5], [0.9, 0.9]),
                feather: 20.0,
                opacity: 1.0,
                expansion: 0.0,
                curve: Curve::Linear,
                smoothness: 0.0,
                extra_masks: Vec::new(),
            },
        ];
        // Em t=1s (metade), Curve::Fast deve avançar mais que 0.5 (feather > 10)
        let (_, f_fast, _, _) = md.evaluate_at(Ticks::from_secs_i64(1));
        assert!(f_fast > 14.0, "Curve::Fast esperado > 14, veio {f_fast}");

        // Curve::Hold mantém o valor inicial até o próximo quadro-chave
        md.keyframes[0].curve = Curve::Hold;
        let (_, f_hold, _, _) = md.evaluate_at(Ticks::from_secs_i64(1));
        assert!(f_hold < 0.01, "Curve::Hold esperado ~0, veio {f_hold}");

        // Suavidade > 0 muda a curva em t=0.25s em relação a Linear puro
        md.keyframes[0].curve = Curve::Linear;
        let (_, f_lin, _, _) = md.evaluate_at(Ticks::from_millis_i64(500));
        md.keyframes[0].smoothness = 100.0;
        let (_, f_sm, _, _) = md.evaluate_at(Ticks::from_millis_i64(500));
        assert!(
            f_sm < f_lin - 1.0,
            "suavidade 100 em 25% deve desacelerar no início: lin={f_lin}, sm={f_sm}"
        );

        // Editar em t=1s quando existem keyframes cria um keyframe novo e se reflete em evaluate_at
        let mut p_mid = MaskPath::rect([0.2, 0.2], [0.8, 0.8]);
        assert!(p_mid.contains_point([0.5, 0.5]));
        assert!(!p_mid.contains_point([0.05, 0.05]));
        p_mid.translate(0.1, 0.0);
        assert!((p_mid.vertices[0].point[0] - 0.3).abs() < 1e-5);
        let ins = p_mid.insert_vertex_on_nearest_segment([0.6, 0.2]);
        assert_eq!(ins, 1);
        assert_eq!(p_mid.vertices.len(), 5);
        p_mid.toggle_vertex_tangent(ins);
        assert!(p_mid.vertices[ins].handle_out[0].abs() > 1e-3);
        p_mid.toggle_vertex_tangent(ins);
        assert_eq!(p_mid.vertices[ins].handle_out, [0.0, 0.0]);

        md.set_at(Ticks::from_secs_i64(1), tol, p_mid.clone(), 5.0, 0.8, 2.0);
        assert_eq!(md.keyframes.len(), 3);
        let (eval_p, eval_f, eval_o, eval_e) = md.evaluate_at(Ticks::from_secs_i64(1));
        assert_eq!(eval_p.vertices.len(), 5);
        assert!((eval_f - 5.0).abs() < 1e-4);
        assert!((eval_o - 0.8).abs() < 1e-4);
        assert!((eval_e - 2.0).abs() < 1e-4);
    }

    #[test]
    fn transformar_mascara_espelhar_escalar_e_girar_sem_cisalhar() {
        // Espelhamento preserva o centro e inverte pontos e tangentes
        let mut tri = MaskPath::freeform(
            vec![
                MaskVertex::smooth([0.2, 0.2], [-0.05, 0.0], [0.05, 0.0]),
                MaskVertex::corner([0.8, 0.2]),
                MaskVertex::corner([0.2, 0.8]),
            ],
            true,
        );
        let c0 = tri.center().expect("centro");
        let p0_before = tri.vertices[0].point[0];
        tri.flip_horizontal();
        assert!((tri.center().unwrap()[0] - c0[0]).abs() < 1e-4);
        assert!((tri.vertices[0].point[0] - (2.0 * c0[0] - p0_before)).abs() < 1e-4);
        assert!((tri.vertices[0].handle_out[0] - (-0.05)).abs() < 1e-4);
        let c1 = tri.center().expect("centro 2");
        let p2_y_before = tri.vertices[2].point[1];
        tri.flip_vertical();
        assert!((tri.vertices[2].point[1] - (2.0 * c1[1] - p2_y_before)).abs() < 1e-4);
        // Espelhar duas vezes devolve os pontos originais
        tri.flip_vertical();
        tri.flip_horizontal();
        assert!((tri.vertices[0].point[0] - p0_before).abs() < 1e-3);
        assert!((tri.vertices[2].point[1] - p2_y_before).abs() < 1e-3);

        // Escala em torno do centro mantém o centro e dobra largura/altura
        let mut r = MaskPath::rect([0.4, 0.4], [0.6, 0.6]);
        r.scale_about([0.5, 0.5], 2.0, 0.5);
        let (lo, hi) = r.bounds().expect("caixa");
        assert!((lo[0] - 0.3).abs() < 1e-4 && (hi[0] - 0.7).abs() < 1e-4);
        assert!((lo[1] - 0.45).abs() < 1e-4 && (hi[1] - 0.55).abs() < 1e-4);

        // Rotação de 90° em quadro 16:9 preserva o comprimento em pixels (sem cisalhar)
        let (fw, fh) = (1920.0_f32, 1080.0_f32);
        let mut line = MaskPath::polygon(&[[0.5, 0.5], [0.5 + 100.0 / fw, 0.5], [0.5, 0.6]]);
        line.rotate_in_frame([0.5, 0.5], 90.0, fw, fh);
        let p = line.vertices[1].point;
        let dx_px = (p[0] - 0.5) * fw;
        let dy_px = (p[1] - 0.5) * fh;
        assert!(dx_px.abs() < 0.05 && (dy_px - 100.0).abs() < 0.05);

        // Entrada hostil não trava
        line.scale_about([f32::NAN, 0.5], f32::INFINITY, 0.0);
        line.rotate_in_frame([0.5, 0.5], f32::NAN, 0.0, -10.0);
        assert!(line.hit_outline([0.5, 0.5], 0.02, 0.02));
        assert!(!line.hit_outline([f32::NAN, 0.5], 0.02, 0.02));
    }

    #[test]
    fn varias_mascaras_duplicar_remover_e_compatibilidade_json() {
        let mut md = BezierMaskData {
            default_path: MaskPath::rect([0.1, 0.1], [0.4, 0.4]),
            ..BezierMaskData::default()
        };
        assert_eq!(md.mask_count(), 1);
        let dup_idx = md
            .duplicate_mask(0, Ticks::ZERO, [0.45, 0.45])
            .expect("duplicar");
        assert_eq!(dup_idx, 1);
        assert_eq!(md.mask_count(), 2);

        // Duas máscaras positivas: união cobre ambos os quadrantes
        let alpha = md.render_combined_alpha(40, 40, Ticks::ZERO).expect("alfa");
        assert!(alpha[10 * 40 + 10] > 0.9, "quadrante 1 coberto");
        assert!(alpha[28 * 40 + 28] > 0.9, "quadrante 2 coberto");
        assert!(alpha[38 * 40 + 2] < 0.05, "fora de ambas fica vazio");

        // Remover a máscara 0 promove a máscara 1 para 0
        let next_sel = md.remove_mask(0);
        assert_eq!(next_sel, 0);
        assert_eq!(md.mask_count(), 1);
        let (lo, _) = md.default_path.bounds().expect("bounds");
        assert!(lo[0] > 0.5, "máscara 1 promovida para 0: {lo:?}");

        // Compatibilidade: JSON antigo sem apply_to_fx nem extra_masks abre normalmente
        let legacy_json = r#"{
            "default_path": {"vertices": [], "closed": true},
            "mode": "Add",
            "feather": 2.0,
            "opacity": 1.0,
            "expansion": 0.0,
            "invert": false
        }"#;
        let parsed: BezierMaskData = serde_json::from_str(legacy_json).expect("json antigo");
        assert!(!parsed.apply_to_fx);
        assert!(parsed.extra_masks.is_empty());

        // Limite de máscaras e saneamento contra payload hostil (§0.4)
        let mut hostile = BezierMaskData::empty();
        for _ in 0..(MAX_MASKS_PER_EVENT + 10) {
            hostile.extra_masks.push(MaskLayer {
                path: MaskPath::rect([f32::NAN, 0.2], [0.8, f32::INFINITY]),
                feather: f32::NAN,
                opacity: -5.0,
                expansion: 9999.0,
                invert: false,
            });
        }
        hostile.sanitize();
        assert_eq!(hostile.mask_count(), MAX_MASKS_PER_EVENT);
        assert!(hostile.extra_masks[0].feather.is_finite());
        assert_eq!(hostile.extra_masks[0].opacity, 0.0);
        assert_eq!(hostile.extra_masks[0].expansion, 100.0);
    }
}
