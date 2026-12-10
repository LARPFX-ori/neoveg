//! Janela Geradores de Mídia no formato do manual do VEGAS Pro 21 (p. 56):
//! categorias no alto (com Todos, Terceiros e Favoritos), busca, os tipos de
//! gerador à esquerda e as miniaturas dos presets do tipo escolhido à
//! direita. Arrastar uma miniatura para a timeline cria o evento; o botão
//! insere no cursor.

use crate::app::{App, DndPayload};
use crate::fx_browser::{category_row, BrowserCat};
use eframe::egui;
use neoveg_common::{tr, tr_args, Language};
use neoveg_engine::engine::fx_preview::{THUMB_H, THUMB_W};
use neoveg_engine::media::generate;
use neoveg_engine::model::{
    BroadcastBarsStandard, ColorGradientSpec, CounterFormat, CounterSpec, CreditRollSpec, GenSpec,
    GradientKind, ProNoiseSpec, ProNoiseStyle, ShapeKind, ShapeSpec, TextAlign, TextAnim, TextSpec,
};
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver};

/// Categoria de um tipo de gerador (nomes do Neoveg).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum GenCategory {
    Text,
    Shapes,
    Backgrounds,
    Utility,
}

impl GenCategory {
    pub(crate) const ALL: [GenCategory; 4] = [
        GenCategory::Text,
        GenCategory::Shapes,
        GenCategory::Backgrounds,
        GenCategory::Utility,
    ];

    pub(crate) fn name_in(self, lang: Language) -> &'static str {
        let key = match self {
            GenCategory::Text => "Texto e títulos",
            GenCategory::Shapes => "Formas e gráficos",
            GenCategory::Backgrounds => "Fundos e cores",
            GenCategory::Utility => "Utilitários",
        };
        tr(lang, key)
    }

    pub(crate) fn name(self) -> &'static str {
        self.name_in(Language::PtBr)
    }
}

/// Tipo de gerador: a lista da esquerda.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum GenKind {
    Text,
    CreditRoll,
    Counter,
    Shape,
    SolidColor,
    Gradient,
    Checkerboard,
    ColorBars,
    BroadcastBars,
    Noise,
    TestPattern,
    NoiseTexture,
    Ofx,
}

impl GenKind {
    pub(crate) const ALL: [GenKind; 12] = [
        GenKind::Text,
        GenKind::CreditRoll,
        GenKind::Counter,
        GenKind::Shape,
        GenKind::SolidColor,
        GenKind::Gradient,
        GenKind::Checkerboard,
        GenKind::ColorBars,
        GenKind::BroadcastBars,
        GenKind::Noise,
        GenKind::TestPattern,
        GenKind::NoiseTexture,
    ];

    /// O tipo de um gerador (exaustivo: um tipo novo de `GenSpec` obriga a
    /// escolher o lugar dele aqui).
    pub(crate) fn of(spec: &GenSpec) -> Self {
        match spec {
            GenSpec::Text(_) => GenKind::Text,
            GenSpec::CreditRoll(_) => GenKind::CreditRoll,
            GenSpec::Counter(_) => GenKind::Counter,
            GenSpec::Shape(_) => GenKind::Shape,
            GenSpec::SolidColor { .. } => GenKind::SolidColor,
            GenSpec::Gradient { .. } | GenSpec::ColorGradient(_) => GenKind::Gradient,
            GenSpec::Checkerboard { .. } => GenKind::Checkerboard,
            GenSpec::ColorBars => GenKind::ColorBars,
            GenSpec::BroadcastBars { .. } => GenKind::BroadcastBars,
            GenSpec::Noise { .. } => GenKind::Noise,
            GenSpec::TestPattern { .. } => GenKind::TestPattern,
            GenSpec::NoiseTexture { .. } | GenSpec::ProNoise(_) => GenKind::NoiseTexture,
            GenSpec::Ofx(_) => GenKind::Ofx,
        }
    }

    pub(crate) fn name_in(self, lang: Language) -> &'static str {
        let key = match self {
            GenKind::Text => "Texto",
            GenKind::CreditRoll => "Rolagem de créditos",
            GenKind::Counter => "Contador / Cronômetro",
            GenKind::Shape => "Formas geométricas",
            GenKind::SolidColor => "Cor sólida",
            GenKind::Gradient => "Gradiente",
            GenKind::Checkerboard => "Quadriculado",
            GenKind::ColorBars => "Barras de teste",
            GenKind::BroadcastBars => "Barras broadcast",
            GenKind::Noise => "Ruído",
            GenKind::TestPattern => "Padrão de teste",
            GenKind::NoiseTexture => "Textura de ruído",
            GenKind::Ofx => "OFX",
        };
        tr(lang, key)
    }

    pub(crate) fn name(self) -> &'static str {
        self.name_in(Language::PtBr)
    }

    pub(crate) fn category(self) -> GenCategory {
        match self {
            GenKind::Text | GenKind::CreditRoll | GenKind::Counter => GenCategory::Text,
            GenKind::Shape => GenCategory::Shapes,
            GenKind::SolidColor | GenKind::Gradient | GenKind::NoiseTexture => {
                GenCategory::Backgrounds
            }
            GenKind::Checkerboard
            | GenKind::ColorBars
            | GenKind::BroadcastBars
            | GenKind::Noise
            | GenKind::TestPattern
            | GenKind::Ofx => GenCategory::Utility,
        }
    }

    fn fav_id(self) -> String {
        format!("{self:?}")
    }
}

/// Presets dos geradores (os mesmos que a aba já oferecia, agora agrupados
/// pelo tipo na lista da esquerda).
pub(crate) fn gen_presets() -> Vec<(&'static str, GenSpec)> {
    vec![
        ("Texto simples", GenSpec::Text(TextSpec::default())),
        (
            "Rolagem vertical de créditos",
            GenSpec::CreditRoll(CreditRollSpec::default()),
        ),
        (
            "Faixa horizontal de créditos",
            GenSpec::CreditRoll(CreditRollSpec {
                crawl_horizontal: true,
                scroll_duration: 12.0,
                ..CreditRollSpec::default()
            }),
        ),
        (
            "Título com contorno",
            GenSpec::Text(TextSpec {
                text: "TÍTULO".into(),
                size: 16.0,
                outline: 0.6,
                outline_color: [0.0, 0.0, 0.0, 1.0],
                color: [1.0, 0.85, 0.2, 1.0],
                ..TextSpec::default()
            }),
        ),
        (
            "Terço inferior (lower third)",
            GenSpec::Text(TextSpec {
                text: "Nome Sobrenome\nCargo ou descrição".into(),
                size: 5.5,
                align: TextAlign::Left,
                x: 0.3,
                y: 0.82,
                background: [0.0, 0.0, 0.0, 0.0],
                ..TextSpec::default()
            }),
        ),
        (
            "Créditos rolando",
            GenSpec::Text(TextSpec {
                text: "Direção\nFulano de Tal\n\nEdição\nNeoveg\n\nObrigado por assistir".into(),
                size: 6.0,
                anim: TextAnim::ScrollUp,
                anim_duration: 10.0,
                ..TextSpec::default()
            }),
        ),
        (
            "Letreiro (crawl)",
            GenSpec::Text(TextSpec {
                text: "Notícia urgente: texto passando na parte inferior da tela".into(),
                size: 5.0,
                y: 0.9,
                anim: TextAnim::CrawlLeft,
                anim_duration: 8.0,
                background: [0.0, 0.0, 0.0, 0.0],
                ..TextSpec::default()
            }),
        ),
        (
            "Máquina de escrever",
            GenSpec::Text(TextSpec {
                text: "Era uma vez...".into(),
                anim: TextAnim::Typewriter,
                anim_duration: 3.0,
                ..TextSpec::default()
            }),
        ),
        (
            "Entrada Pop-in",
            GenSpec::Text(TextSpec {
                text: "DESTAQUE".into(),
                size: 14.0,
                anim: TextAnim::PopIn,
                anim_duration: 2.0,
                ..TextSpec::default()
            }),
        ),
        (
            "Deslizar para cima",
            GenSpec::Text(TextSpec {
                text: "Subtítulo animado".into(),
                size: 9.0,
                anim: TextAnim::SlideUp,
                anim_duration: 2.5,
                ..TextSpec::default()
            }),
        ),
        (
            "Glitch digital",
            GenSpec::Text(TextSpec {
                text: "GLITCH".into(),
                size: 15.0,
                color: [0.35, 0.95, 1.0, 1.0],
                anim: TextAnim::Glitch,
                anim_duration: 3.0,
                ..TextSpec::default()
            }),
        ),
        (
            "Terço inferior animado",
            GenSpec::Text(TextSpec {
                text: "Nome do Entrevistado\nEspecialista / Função".into(),
                size: 5.5,
                align: TextAlign::Left,
                x: 0.28,
                y: 0.82,
                anim: TextAnim::LowerThirdBar,
                anim_duration: 3.0,
                ..TextSpec::default()
            }),
        ),
        (
            "Contagem regressiva (10s)",
            GenSpec::Counter(CounterSpec::default()),
        ),
        (
            "Cronômetro (MM:SS)",
            GenSpec::Counter(CounterSpec {
                start_value: 0.0,
                end_value: 60.0,
                duration: 60.0,
                format: CounterFormat::MmSs,
                ..CounterSpec::default()
            }),
        ),
        (
            "Relógio (HH:MM:SS)",
            GenSpec::Counter(CounterSpec {
                start_value: 0.0,
                end_value: 3600.0,
                duration: 3600.0,
                format: CounterFormat::HhMmSs,
                ..CounterSpec::default()
            }),
        ),
        (
            "Placar / Número animado",
            GenSpec::Counter(CounterSpec {
                start_value: 0.0,
                end_value: 100.0,
                duration: 5.0,
                format: CounterFormat::Integer,
                suffix: "%".into(),
                ..CounterSpec::default()
            }),
        ),
        (
            "Retângulo",
            GenSpec::Shape(ShapeSpec {
                kind: ShapeKind::Rect,
                ..ShapeSpec::default()
            }),
        ),
        (
            "Retângulo arredondado",
            GenSpec::Shape(ShapeSpec::default()),
        ),
        (
            "Elipse / Círculo",
            GenSpec::Shape(ShapeSpec {
                kind: ShapeKind::Ellipse,
                fill: [0.92, 0.35, 0.25, 0.92],
                ..ShapeSpec::default()
            }),
        ),
        (
            "Linha",
            GenSpec::Shape(ShapeSpec {
                kind: ShapeKind::Line,
                width: 0.65,
                height: 0.12,
                fill: [1.0, 0.85, 0.2, 1.0],
                ..ShapeSpec::default()
            }),
        ),
        (
            "Seta",
            GenSpec::Shape(ShapeSpec {
                kind: ShapeKind::Arrow,
                width: 0.50,
                height: 0.28,
                fill: [0.95, 0.28, 0.22, 0.95],
                ..ShapeSpec::default()
            }),
        ),
        (
            "Estrela",
            GenSpec::Shape(ShapeSpec {
                kind: ShapeKind::Star,
                width: 0.36,
                height: 0.36,
                fill: [1.0, 0.82, 0.18, 0.95],
                sides: 5,
                ..ShapeSpec::default()
            }),
        ),
        (
            "Polígono",
            GenSpec::Shape(ShapeSpec {
                kind: ShapeKind::Polygon,
                width: 0.36,
                height: 0.36,
                fill: [0.22, 0.78, 0.58, 0.95],
                sides: 6,
                ..ShapeSpec::default()
            }),
        ),
        (
            "Balão (Callout)",
            GenSpec::Shape(ShapeSpec {
                kind: ShapeKind::Callout,
                width: 0.48,
                height: 0.34,
                fill: [0.14, 0.18, 0.26, 0.92],
                stroke: [0.35, 0.78, 1.0, 1.0],
                ..ShapeSpec::default()
            }),
        ),
        (
            "Cor sólida (preto)",
            GenSpec::SolidColor {
                color: [0.0, 0.0, 0.0, 1.0],
            },
        ),
        (
            "Cor sólida (branco)",
            GenSpec::SolidColor {
                color: [1.0, 1.0, 1.0, 1.0],
            },
        ),
        (
            "Gradiente linear",
            GenSpec::Gradient {
                a: [0.05, 0.1, 0.35, 1.0],
                b: [0.6, 0.2, 0.5, 1.0],
                angle: 90.0,
                radial: false,
            },
        ),
        (
            "Gradiente radial",
            GenSpec::Gradient {
                a: [1.0, 0.9, 0.6, 1.0],
                b: [0.3, 0.05, 0.0, 1.0],
                angle: 0.0,
                radial: true,
            },
        ),
        (
            "Gradiente elíptico",
            GenSpec::ColorGradient(ColorGradientSpec::default()),
        ),
        (
            "Gradiente retangular",
            GenSpec::ColorGradient(ColorGradientSpec {
                kind: GradientKind::Rectangular,
                a: [0.10, 0.75, 0.95, 1.0],
                b: [0.18, 0.24, 0.65, 1.0],
                c: [0.04, 0.06, 0.14, 1.0],
                ..ColorGradientSpec::default()
            }),
        ),
        (
            "Pôr do sol (3 cores)",
            GenSpec::ColorGradient(ColorGradientSpec {
                kind: GradientKind::Linear,
                a: [0.10, 0.12, 0.36, 1.0],
                b: [0.88, 0.32, 0.30, 1.0],
                c: [1.0, 0.82, 0.30, 1.0],
                angle: 90.0,
                ..ColorGradientSpec::default()
            }),
        ),
        (
            "Xadrez",
            GenSpec::Checkerboard {
                a: [0.85, 0.85, 0.85, 1.0],
                b: [0.35, 0.35, 0.35, 1.0],
                cells: 9,
            },
        ),
        ("Barras de cor", GenSpec::ColorBars),
        (
            "SMPTE 75% (SD)",
            GenSpec::BroadcastBars {
                standard: BroadcastBarsStandard::Smpte75,
            },
        ),
        (
            "EBU 75% (PAL)",
            GenSpec::BroadcastBars {
                standard: BroadcastBarsStandard::Ebu75,
            },
        ),
        (
            "ARIB STD-B28 (HD)",
            GenSpec::BroadcastBars {
                standard: BroadcastBarsStandard::AribStdB28,
            },
        ),
        (
            "SMPTE RP 219 (HD)",
            GenSpec::BroadcastBars {
                standard: BroadcastBarsStandard::SmpteRp219,
            },
        ),
        (
            "Ruído (estático)",
            GenSpec::Noise {
                mono: true,
                animated: true,
            },
        ),
        ("Grade de convergência", GenSpec::TestPattern { pattern: 0 }),
        ("Rampa de cinza", GenSpec::TestPattern { pattern: 1 }),
        ("Placa de zona", GenSpec::TestPattern { pattern: 2 }),
        ("Grade de pixels", GenSpec::TestPattern { pattern: 3 }),
        (
            "Nuvens",
            GenSpec::NoiseTexture {
                a: [0.2, 0.35, 0.7, 1.0],
                b: [0.95, 0.95, 1.0, 1.0],
                scale: 0.4,
                octaves: 5,
                animated: true,
            },
        ),
        (
            "Mármore escuro",
            GenSpec::NoiseTexture {
                a: [0.05, 0.05, 0.06, 1.0],
                b: [0.55, 0.5, 0.45, 1.0],
                scale: 0.15,
                octaves: 6,
                animated: false,
            },
        ),
        (
            "Nuvens volumosas",
            GenSpec::ProNoise(ProNoiseSpec {
                style: ProNoiseStyle::Clouds,
                a: [0.14, 0.28, 0.58, 1.0],
                b: [0.62, 0.76, 0.92, 1.0],
                c: [0.98, 0.98, 1.0, 1.0],
                ..ProNoiseSpec::default()
            }),
        ),
        (
            "Madeira",
            GenSpec::ProNoise(ProNoiseSpec {
                style: ProNoiseStyle::Wood,
                a: [0.24, 0.12, 0.05, 1.0],
                b: [0.46, 0.25, 0.11, 1.0],
                c: [0.64, 0.40, 0.20, 1.0],
                freq_x: 3.0,
                freq_y: 12.0,
                animated: false,
                ..ProNoiseSpec::default()
            }),
        ),
        (
            "Anéis",
            GenSpec::ProNoise(ProNoiseSpec {
                style: ProNoiseStyle::Rings,
                a: [0.06, 0.08, 0.18, 1.0],
                b: [0.18, 0.62, 0.92, 1.0],
                c: [0.92, 0.96, 1.0, 1.0],
                ..ProNoiseSpec::default()
            }),
        ),
        ("Plasma", GenSpec::ProNoise(ProNoiseSpec::default())),
        (
            "Células / Lava",
            GenSpec::ProNoise(ProNoiseSpec {
                style: ProNoiseStyle::Cellular,
                a: [1.0, 0.85, 0.22, 1.0],
                b: [0.85, 0.22, 0.06, 1.0],
                c: [0.10, 0.04, 0.04, 1.0],
                freq_x: 6.0,
                freq_y: 6.0,
                ..ProNoiseSpec::default()
            }),
        ),
    ]
}

/// Instante mostrado na miniatura: no meio da animação, para o texto
/// animado aparecer (no início, os créditos e o letreiro ainda estão fora).
fn thumb_time(spec: &GenSpec) -> f64 {
    match spec {
        GenSpec::Text(t) if t.anim != TextAnim::None => f64::from(t.anim_duration.max(0.0)) * 0.5,
        GenSpec::CreditRoll(cr) => f64::from(cr.scroll_duration.max(0.5)) * 0.45,
        _ => 0.0,
    }
}

/// Compõe pixels com transparência (`a < 255`) sobre um tabuleiro alfa escuro
/// no padrão do VEGAS Pro, mantendo miniaturas opacas inalteradas.
pub(crate) fn composite_over_checkerboard(rgba: &mut [u8], w: usize, h: usize) {
    if w == 0 || h == 0 || rgba.len() < w.saturating_mul(h).saturating_mul(4) {
        return;
    }
    let has_alpha = rgba.as_chunks::<4>().0.iter().any(|px| px[3] < 250);
    if !has_alpha {
        return;
    }
    for y in 0..h {
        for x in 0..w {
            let idx = (y * w + x) * 4;
            let a = rgba[idx + 3] as u32;
            let bg: u32 = if ((x / 8) + (y / 8)) % 2 == 0 { 54 } else { 74 };
            let inv = 255 - a;
            rgba[idx] = ((rgba[idx] as u32 * a + bg * inv) / 255) as u8;
            rgba[idx + 1] = ((rgba[idx + 1] as u32 * a + bg * inv) / 255) as u8;
            rgba[idx + 2] = ((rgba[idx + 2] as u32 * a + bg * inv) / 255) as u8;
            rgba[idx + 3] = 255;
        }
    }
}

/// Miniatura de um preset (RGBA 8 bits), usada pela thread e pelos testes.
pub(crate) fn render_thumb(spec: &GenSpec, fonts: &generate::Fonts) -> egui::ColorImage {
    let img = generate::render(
        spec,
        thumb_time(spec),
        THUMB_W as u32,
        THUMB_H as u32,
        fonts,
    );
    let size = [img.width() as usize, img.height() as usize];
    let mut raw = img.into_raw();
    composite_over_checkerboard(&mut raw, size[0], size[1]);
    egui::ColorImage::from_rgba_unmultiplied(size, &raw)
}

/// Estado da janela Geradores de Mídia.
#[derive(Default)]
pub(crate) struct GenBrowser {
    pub(crate) cat: BrowserCat<GenCategory>,
    pub(crate) search: String,
    pub(crate) selected: Option<GenKind>,
    /// Preset escolhido (índice em `gen_presets`).
    pub(crate) preset: Option<usize>,
    thumbs: HashMap<usize, egui::TextureHandle>,
    hover_fonts: Option<generate::Fonts>,
    hover_anim: Option<(usize, egui::TextureHandle, std::time::Instant, u64)>,
    rx: Option<Receiver<(usize, egui::ColorImage)>>,
    started: bool,
}

impl GenBrowser {
    /// Gera as miniaturas uma vez, fora da thread da interface (§3.6); um
    /// pânico num gerador fica isolado (§0.6).
    fn start_thumbs(&mut self) {
        if self.started {
            return;
        }
        self.started = true;
        let (tx, rx) = channel();
        self.rx = Some(rx);
        let spawned = crate::util::spawn("miniaturas-geradores", move || {
            let fonts = generate::Fonts::default();
            for (i, (_, spec)) in gen_presets().into_iter().enumerate() {
                let img =
                    crate::util::guard("miniatura de gerador", || render_thumb(&spec, &fonts));
                if let Ok(img) = img {
                    if tx.send((i, img)).is_err() {
                        return;
                    }
                }
            }
        });
        if spawned.is_err() {
            self.rx = None;
        }
    }

    fn poll(&mut self, ctx: &egui::Context, total: usize) {
        let Some(rx) = &self.rx else {
            return;
        };
        let mut got = Vec::new();
        while let Ok(x) = rx.try_recv() {
            got.push(x);
        }
        for (i, img) in got {
            let tex = ctx.load_texture(format!("gen_thumb_{i}"), img, egui::TextureOptions::LINEAR);
            self.thumbs.insert(i, tex);
        }
        if self.thumbs.len() < total {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
}

impl App {
    pub(crate) fn generators_browser(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang();
        let presets = gen_presets();
        self.gen_browser.start_thumbs();
        self.gen_browser.poll(ui.ctx(), presets.len());

        let cats: Vec<(GenCategory, &str)> = GenCategory::ALL
            .iter()
            .map(|c| (*c, c.name_in(lang)))
            .collect();
        category_row(ui, lang, &mut self.gen_browser.cat, &cats);
        ui.add(
            egui::TextEdit::singleline(&mut self.gen_browser.search)
                .hint_text(tr(lang, "Buscar plug-ins"))
                .desired_width(220.0),
        );
        ui.separator();

        if self.gen_browser.cat == BrowserCat::ThirdParty {
            self.third_party_generators(ui);
            return;
        }

        let q = self.gen_browser.search.trim().to_lowercase();
        let favs = &self.prefs.gen_favorites;
        let cat = self.gen_browser.cat;
        // a busca olha o tipo, o grupo e os nomes dos presets (manual, p. 56)
        let list: Vec<GenKind> = GenKind::ALL
            .into_iter()
            .filter(|k| match cat {
                BrowserCat::All => true,
                BrowserCat::ThirdParty => false,
                BrowserCat::Favorites => favs.contains(&k.fav_id()),
                BrowserCat::Cat(c) => k.category() == c,
            })
            .filter(|k| {
                q.is_empty()
                    || k.name_in(lang).to_lowercase().contains(&q)
                    || k.name().to_lowercase().contains(&q)
                    || k.category().name_in(lang).to_lowercase().contains(&q)
                    || k.category().name().to_lowercase().contains(&q)
                    || presets.iter().any(|(n, s)| {
                        GenKind::of(s) == *k
                            && (tr(lang, n).to_lowercase().contains(&q)
                                || n.to_lowercase().contains(&q))
                    })
            })
            .collect();
        if self.focused_pane == Some(crate::dock::DockPane::Tab(crate::DockTab::Generators)) {
            if let Some(p) = self.type_ahead.take() {
                if let Some(k) =
                    crate::type_ahead::first_match(list.iter().map(|k| (*k, k.name_in(lang))), &p)
                {
                    self.gen_browser.selected = Some(k);
                }
            }
        }
        if !self.gen_browser.selected.is_some_and(|k| list.contains(&k)) {
            self.gen_browser.selected = list.first().copied();
        }
        if list.is_empty() {
            ui.label(
                egui::RichText::new(if cat == BrowserCat::Favorites {
                    tr(
                        lang,
                        "Nenhum favorito. Clique na estrela de um gerador para marcá-lo.",
                    )
                } else {
                    tr(lang, "Nenhum gerador encontrado.")
                })
                .small()
                .weak(),
            );
            return;
        }
        let Some(kind) = self.gen_browser.selected else {
            return;
        };
        // o preset escolhido precisa ser do tipo escolhido
        if !self
            .gen_browser
            .preset
            .and_then(|i| presets.get(i))
            .is_some_and(|(_, s)| GenKind::of(s) == kind)
        {
            self.gen_browser.preset = presets.iter().position(|(_, s)| GenKind::of(s) == kind);
        }

        let left_w = (ui.available_width() * 0.32).clamp(130.0, 200.0);
        // o resto da largura visível, para a fileira de miniaturas quebrar
        // de linha (a aba fica numa área com rolagem horizontal, onde a
        // largura disponível não tem limite)
        let visible_w = (ui.clip_rect().right() - ui.cursor().left()).min(ui.available_width());
        let right_w = (visible_w - left_w - 24.0).max(THUMB_W as f32 + 8.0);
        let mut toggle_fav: Option<GenKind> = None;
        let mut select: Option<GenKind> = None;
        let mut pick: Option<usize> = None;
        let mut insert: Option<GenSpec> = None;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(left_w);
                egui::ScrollArea::vertical()
                    .id_salt("genb_lista")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for k in &list {
                            let fav = self.prefs.gen_favorites.contains(&k.fav_id());
                            ui.horizontal(|ui| {
                                if ui
                                    .selectable_label(fav, if fav { "★" } else { "☆" })
                                    .on_hover_text(if fav {
                                        tr(lang, "Tirar dos favoritos")
                                    } else {
                                        tr(lang, "Marcar como favorito")
                                    })
                                    .clicked()
                                {
                                    toggle_fav = Some(*k);
                                }
                                if ui.selectable_label(kind == *k, k.name_in(lang)).clicked() {
                                    select = Some(*k);
                                }
                            });
                        }
                    });
            });
            ui.separator();
            ui.vertical(|ui| {
                ui.set_max_width(right_w);
                ui.strong(tr_args(
                    lang,
                    "Presets: {name}",
                    &[("name", &kind.name_in(lang))],
                ));
                // linhas montadas aqui: o `horizontal_wrapped` do egui não
                // quebra antes de grupos (miniatura + nome) de tamanho
                // desconhecido
                let idxs: Vec<usize> = presets
                    .iter()
                    .enumerate()
                    .filter(|(_, (_, s))| GenKind::of(s) == kind)
                    .map(|(i, _)| i)
                    .collect();
                let per_row = ((right_w + 8.0) / (THUMB_W as f32 + 24.0)).floor().max(1.0) as usize;
                let (widget_bg, accent) = (self.theme.widget_bg, self.theme.accent);
                let mut any_hovered = false;
                for row in idxs.chunks(per_row) {
                    ui.horizontal(|ui| {
                        for &i in row {
                            let Some((name, spec)) = presets.get(i) else {
                                continue;
                            };
                            let chosen = self.gen_browser.preset == Some(i);
                            let static_thumb = self.gen_browser.thumbs.get(&i).cloned();
                            let mut thumb_rect = egui::Rect::NOTHING;
                            let r = ui.dnd_drag_source(
                                egui::Id::new(("genb_preset", i)),
                                DndPayload::Generator(spec.clone()),
                                |ui| {
                                    ui.vertical(|ui| {
                                        let size = egui::vec2(THUMB_W as f32, THUMB_H as f32);
                                        let (r, _) =
                                            ui.allocate_exact_size(size, egui::Sense::hover());
                                        thumb_rect = r;
                                        // Xadrez alfa sob geradores de texto/créditos (como no VEGAS Pro),
                                        // reutilizando a função protegida de `project_media` para destacar
                                        // fundos transparentes em vez de quadrados pretos.
                                        if matches!(
                                            spec,
                                            GenSpec::Text(_)
                                                | GenSpec::CreditRoll(_)
                                                | GenSpec::Shape(_)
                                                | GenSpec::Counter(_)
                                        ) {
                                            crate::project_media::paint_alpha_checkerboard(
                                                ui.painter(),
                                                r,
                                            );
                                        } else {
                                            ui.painter().rect_filled(
                                                r,
                                                2.0,
                                                egui::Color32::from_gray(16),
                                            );
                                        }
                                        let thumb = if ui.rect_contains_pointer(r) {
                                            any_hovered = true;
                                            let fonts = self
                                                .gen_browser
                                                .hover_fonts
                                                .get_or_insert_with(generate::Fonts::default);
                                            let needs_new = self
                                                .gen_browser
                                                .hover_anim
                                                .as_ref()
                                                .is_none_or(|(pi, _, _, _)| *pi != i);
                                            if needs_new {
                                                let img_raw = generate::render(
                                                    spec,
                                                    0.0,
                                                    THUMB_W as u32,
                                                    THUMB_H as u32,
                                                    fonts,
                                                );
                                                let img = egui::ColorImage::from_rgba_unmultiplied(
                                                    [
                                                        img_raw.width() as usize,
                                                        img_raw.height() as usize,
                                                    ],
                                                    img_raw.as_raw(),
                                                );
                                                let tex = ui.ctx().load_texture(
                                                    format!("gen_hover_anim_{i}"),
                                                    img,
                                                    egui::TextureOptions::LINEAR,
                                                );
                                                self.gen_browser.hover_anim =
                                                    Some((i, tex, std::time::Instant::now(), 0));
                                            }
                                            if let Some((_, tex, started, prev_bucket)) =
                                                self.gen_browser.hover_anim.as_mut()
                                            {
                                                let bucket =
                                                    (started.elapsed().as_millis() / 80) as u64;
                                                if bucket != *prev_bucket {
                                                    *prev_bucket = bucket;
                                                    let t = ((bucket % 60) as f64) * 0.1;
                                                    let img_raw = generate::render(
                                                        spec,
                                                        t,
                                                        THUMB_W as u32,
                                                        THUMB_H as u32,
                                                        fonts,
                                                    );
                                                    let img =
                                                        egui::ColorImage::from_rgba_unmultiplied(
                                                            [
                                                                img_raw.width() as usize,
                                                                img_raw.height() as usize,
                                                            ],
                                                            img_raw.as_raw(),
                                                        );
                                                    tex.set(img, egui::TextureOptions::LINEAR);
                                                }
                                                ui.ctx().request_repaint_after(
                                                    std::time::Duration::from_millis(80),
                                                );
                                                Some(tex.clone())
                                            } else {
                                                static_thumb.clone()
                                            }
                                        } else {
                                            static_thumb.clone()
                                        };
                                        match &thumb {
                                            Some(t) => {
                                                egui::Image::new((t.id(), size)).paint_at(ui, r);
                                            }
                                            None => {
                                                ui.painter().rect_filled(r, 2.0, widget_bg);
                                            }
                                        }
                                        if chosen {
                                            ui.painter().rect_stroke(
                                                r,
                                                2.0,
                                                egui::Stroke::new(2.0_f32, accent),
                                                egui::StrokeKind::Outside,
                                            );
                                        }
                                        ui.selectable_label(
                                            chosen,
                                            egui::RichText::new(tr(lang, name)).small(),
                                        )
                                    })
                                    .inner
                                },
                            );
                            // O `dnd_drag_source` registra por cima da célula uma
                            // área que só sente arrastar, e o egui descarta o clique
                            // dos widgets embaixo dela. A área de clique e os botões
                            // vêm depois, por cima, para receberem o clique.
                            let cell = ui.interact(
                                r.response.rect,
                                egui::Id::new(("genb_preset_click", i)),
                                egui::Sense::click(),
                            );
                            if r.inner.clicked() || cell.clicked() {
                                pick = Some(i);
                            }
                            cell.on_hover_text(tr(lang, "Arraste para a timeline"));
                            // ao passar o mouse, + (inserir no cursor) e
                            // ★ (favorito) sobre a miniatura, como no VEGAS Pro
                            if ui.rect_contains_pointer(thumb_rect) {
                                let kind_fav = GenKind::of(spec);
                                let fav = self.prefs.gen_favorites.contains(&kind_fav.fav_id());
                                let bsz = egui::vec2(18.0, 18.0);
                                let plus_r = egui::Rect::from_min_size(
                                    thumb_rect.right_top() + egui::vec2(-bsz.x - 2.0, 2.0),
                                    bsz,
                                );
                                let star_r = plus_r.translate(egui::vec2(-bsz.x - 2.0, 0.0));
                                // ids fixos: o arraste começa já no aperto e muda a
                                // ordem dos ids automáticos, e o egui só entrega o
                                // clique se o widget apertado ainda existir no soltar
                                let mais = ui.push_id(("genb_preset_plus", i), |ui| {
                                    ui.put(plus_r, egui::Button::new("+").small())
                                        .on_hover_text(tr(lang, "Inserir no cursor"))
                                });
                                if mais.inner.clicked() {
                                    insert = Some(spec.clone());
                                }
                                let estrela = ui.push_id(("genb_preset_fav", i), |ui| {
                                    ui.put(
                                        star_r,
                                        egui::Button::new(if fav { "★" } else { "☆" }).small(),
                                    )
                                    .on_hover_text(if fav {
                                        tr(lang, "Tirar dos favoritos")
                                    } else {
                                        tr(lang, "Marcar como favorito")
                                    })
                                });
                                if estrela.inner.clicked() {
                                    toggle_fav = Some(kind_fav);
                                }
                            }
                        }
                    });
                }
                if !any_hovered {
                    self.gen_browser.hover_anim = None;
                }
                ui.separator();
                let cur = self.gen_browser.preset.and_then(|i| presets.get(i));
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            cur.is_some(),
                            egui::Button::new(tr(lang, "Inserir no cursor")),
                        )
                        .clicked()
                    {
                        insert = cur.map(|(_, s)| s.clone());
                    }
                    if ui
                        .button(tr(lang, "Inserir Evento de Ajuste"))
                        .on_hover_text(tr(
                            lang,
                            "Insere um Evento de Ajuste (Adjustment Event) no cursor para aplicar FX às trilhas abaixo",
                        ))
                        .clicked()
                    {
                        let ctx = ui.ctx().clone();
                        self.exec_cmd(Some(&ctx), "insert.adjustment_event");
                    }
                });
            });
        });
        if let Some(k) = select {
            self.gen_browser.selected = Some(k);
        }
        if let Some(i) = pick {
            self.gen_browser.preset = Some(i);
        }
        if let Some(k) = toggle_fav {
            let id = k.fav_id();
            if let Some(pos) = self.prefs.gen_favorites.iter().position(|x| *x == id) {
                self.prefs.gen_favorites.remove(pos);
            } else {
                self.prefs.gen_favorites.push(id);
            }
            let _ = self.prefs.save();
        }
        if let Some(spec) = insert {
            self.insert_generated(spec);
        }
    }

    /// Categoria Terceiros: plug-ins OFX e instrumentos VST3 de terceiros
    /// (com varredura direta, agrupamento por módulo, favoritos, prévia e arraste).
    fn third_party_generators(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang();
        let q = self.gen_browser.search.trim().to_lowercase();
        let fav_only_id = egui::Id::new("genb_tp_fav_only");
        let mut fav_only: bool = ui.data(|d| d.get_temp(fav_only_id)).unwrap_or(false);
        ui.horizontal(|ui| {
            if ui
                .button(tr(lang, "Escanear plug-ins OFX/VST3"))
                .on_hover_text(tr(
                    lang,
                    "Procura geradores OFX e instrumentos VST3 instalados nas pastas configuradas",
                ))
                .clicked()
            {
                self.start_plugin_autoscan(ui.ctx());
            }
            if ui
                .selectable_label(fav_only, tr(lang, "★ Favoritos"))
                .clicked()
            {
                fav_only = !fav_only;
                ui.data_mut(|d| d.insert_temp(fav_only_id, fav_only));
            }
            if ui.button(tr(lang, "Abrir o Plug-In Manager")).clicked() {
                let ctx = ui.ctx().clone();
                self.exec_cmd(Some(&ctx), "view.tab.plugin_manager");
            }
        });
        ui.separator();

        let ofx_list: Vec<_> = crate::plugin_manager::probed_ofx_plugins(ui.ctx())
            .into_iter()
            .filter(|(bin, info)| {
                let fav_key = format!("ofx_gen:{}", info.identifier);
                if fav_only && !self.prefs.gen_favorites.contains(&fav_key) {
                    return false;
                }
                if q.is_empty() {
                    return true;
                }
                let mod_name = bin
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_lowercase())
                    .unwrap_or_default();
                info.identifier.to_lowercase().contains(&q) || mod_name.contains(&q)
            })
            .collect();
        let vst_instruments: Vec<_> = crate::plugin_manager::probed_vst3_plugins(ui.ctx())
            .into_iter()
            .filter(|(bin, info)| {
                if !info.is_instrument() {
                    return false;
                }
                let fav_key = format!("vst3_gen:{}", info.class_id);
                if fav_only && !self.prefs.gen_favorites.contains(&fav_key) {
                    return false;
                }
                if q.is_empty() {
                    return true;
                }
                let mod_name = bin
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_lowercase())
                    .unwrap_or_default();
                info.name.to_lowercase().contains(&q)
                    || info.vendor.to_lowercase().contains(&q)
                    || mod_name.contains(&q)
            })
            .collect();

        if ofx_list.is_empty() && vst_instruments.is_empty() {
            ui.label(
                egui::RichText::new(tr(
                    lang,
                    "Nenhum gerador de terceiros consultado ainda. Clique em \"Escanear plug-ins OFX/VST3\" ou consulte os módulos no Plug-In Manager.",
                ))
                .small()
                .weak(),
            );
            return;
        }

        let thumb_sz = egui::vec2(THUMB_W as f32, THUMB_H as f32);
        let mut insert_spec: Option<GenSpec> = None;
        let mut apply_vst: Option<(
            std::path::PathBuf,
            neoveg_engine::plugin_host::Vst3ClassInfo,
        )> = None;
        let mut toggle_fav_key: Option<String> = None;

        egui::ScrollArea::vertical()
            .id_salt("genb_terceiros")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if !ofx_list.is_empty() {
                    ui.strong(tr(lang, "Geradores de vídeo OFX (Terceiros)"));
                    let mut last_mod = String::new();
                    for (idx, (bin, info)) in ofx_list.iter().enumerate() {
                        let mod_name = bin
                            .file_stem()
                            .map(|s| s.to_string_lossy().to_string())
                            .unwrap_or_else(|| "OFX".to_string());
                        if mod_name != last_mod {
                            last_mod = mod_name.clone();
                            ui.add_space(4.0);
                            ui.label(
                                egui::RichText::new(&mod_name)
                                    .small()
                                    .strong()
                                    .color(self.theme.accent),
                            );
                        }
                        let bin_s = bin.to_string_lossy().to_string();
                        let fav_key = format!("ofx_gen:{}", info.identifier);
                        let is_fav = self.prefs.gen_favorites.contains(&fav_key);
                        let spec = GenSpec::Ofx(neoveg_engine::model::OfxFxRef {
                            binary: bin_s.clone(),
                            plugin_id: info.identifier.clone(),
                            label: info.identifier.clone(),
                            params: Vec::new(),
                        });
                        ui.horizontal(|ui| {
                            ui.dnd_drag_source(
                                egui::Id::new(("genb_ofx_drag", idx, &info.identifier)),
                                DndPayload::Generator(spec.clone()),
                                |ui| {
                                    let ctx = ui.ctx().clone();
                                    match self.fx_browser.ofx.get(&ctx, &bin_s, &info.identifier) {
                                        crate::fx_browser::OfxThumb::Ready(tex) => {
                                            ui.image((tex.id(), thumb_sz));
                                        }
                                        crate::fx_browser::OfxThumb::Pending => {
                                            let (r, _) = ui.allocate_exact_size(
                                                thumb_sz,
                                                egui::Sense::hover(),
                                            );
                                            ui.painter().rect_filled(r, 2.0, self.theme.extreme_bg);
                                            ui.painter().text(
                                                r.center(),
                                                egui::Align2::CENTER_CENTER,
                                                tr(lang, "Gerando prévia..."),
                                                egui::FontId::proportional(9.0),
                                                self.theme.text_muted,
                                            );
                                        }
                                        crate::fx_browser::OfxThumb::Failed(e) => {
                                            let e = e.clone();
                                            let (r, resp) = ui.allocate_exact_size(
                                                thumb_sz,
                                                egui::Sense::hover(),
                                            );
                                            ui.painter().rect_filled(r, 2.0, self.theme.extreme_bg);
                                            ui.painter().text(
                                                r.center(),
                                                egui::Align2::CENTER_CENTER,
                                                tr(lang, "sem prévia"),
                                                egui::FontId::proportional(9.0),
                                                self.theme.text_muted,
                                            );
                                            resp.on_hover_text(e);
                                        }
                                    }
                                },
                            );
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    if ui
                                        .selectable_label(is_fav, if is_fav { "★" } else { "☆" })
                                        .clicked()
                                    {
                                        toggle_fav_key = Some(fav_key);
                                    }
                                    ui.label(egui::RichText::new(&info.identifier).small());
                                });
                                if ui
                                    .add(egui::Button::new(tr(lang, "Inserir no cursor")).small())
                                    .clicked()
                                {
                                    insert_spec = Some(spec);
                                }
                            });
                        });
                    }
                }

                if !vst_instruments.is_empty() {
                    ui.add_space(6.0);
                    ui.separator();
                    ui.strong(tr(
                        lang,
                        "Instrumentos / Geradores de áudio VST3 (Terceiros)",
                    ));
                    for (bin, info) in &vst_instruments {
                        let fav_key = format!("vst3_gen:{}", info.class_id);
                        let is_fav = self.prefs.gen_favorites.contains(&fav_key);
                        ui.horizontal(|ui| {
                            if ui
                                .selectable_label(is_fav, if is_fav { "★" } else { "☆" })
                                .clicked()
                            {
                                toggle_fav_key = Some(fav_key);
                            }
                            ui.label(
                                egui::RichText::new("[VST3]")
                                    .small()
                                    .color(self.theme.accent),
                            );
                            ui.label(egui::RichText::new(&info.name).small());
                            if !info.vendor.is_empty() {
                                ui.label(
                                    egui::RichText::new(format!("({})", info.vendor))
                                        .small()
                                        .weak(),
                                );
                            }
                            if ui
                                .add(egui::Button::new(tr(lang, "Aplicar instrumento")).small())
                                .clicked()
                            {
                                apply_vst = Some((bin.clone(), info.clone()));
                            }
                        });
                    }
                }
            });

        if let Some(key) = toggle_fav_key {
            if let Some(pos) = self.prefs.gen_favorites.iter().position(|x| *x == key) {
                self.prefs.gen_favorites.remove(pos);
            } else {
                self.prefs.gen_favorites.push(key);
            }
            let _ = self.prefs.save();
        }
        if let Some(spec) = insert_spec {
            self.insert_generated(spec);
        }
        if let Some((bin, info)) = apply_vst {
            self.apply_vst3_to_selection(&bin, &info);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Miniaturas dos presets não saem pretas: todo preset (menos texto,
    /// que depende das fontes do sistema, e o preto de propósito) tem pixels
    /// claros e opacos.
    #[test]
    fn miniaturas_dos_presets_nao_saem_pretas() {
        let fonts = generate::Fonts::default();
        for (name, spec) in gen_presets() {
            if matches!(spec, GenSpec::Text(_) | GenSpec::Ofx(_))
                || (matches!(spec, GenSpec::CreditRoll(_) | GenSpec::Counter(_))
                    && fonts.get("").is_none())
                || name.contains("preto")
            {
                continue;
            }
            let img = render_thumb(&spec, &fonts);
            assert_eq!(img.size, [THUMB_W, THUMB_H], "{name}");
            let visible = img
                .pixels
                .iter()
                .any(|p| p.a() > 200 && (p.r() as u32 + p.g() as u32 + p.b() as u32) > 60);
            assert!(visible, "miniatura preta: {name}");
        }
    }

    #[test]
    fn todo_preset_de_gerador_tem_tipo_e_miniatura_do_tamanho_certo() {
        let fonts = generate::Fonts::default();
        for (name, spec) in gen_presets() {
            let img = render_thumb(&spec, &fonts);
            assert_eq!(img.size, [THUMB_W, THUMB_H], "{name}");
            assert!(GenKind::ALL.contains(&GenKind::of(&spec)), "{name}");
        }
        // todo tipo tem ao menos um preset e uma categoria com tipos
        for k in GenKind::ALL {
            assert!(
                gen_presets().iter().any(|(_, s)| GenKind::of(s) == k),
                "{} sem preset",
                k.name()
            );
        }
        for c in GenCategory::ALL {
            assert!(
                GenKind::ALL.iter().any(|k| k.category() == c),
                "{}",
                c.name()
            );
        }
    }

    #[test]
    fn texto_animado_aparece_no_meio_da_animacao() {
        let spec = GenSpec::Text(TextSpec {
            anim: TextAnim::ScrollUp,
            anim_duration: 10.0,
            ..TextSpec::default()
        });
        assert!((thumb_time(&spec) - 5.0).abs() < 1e-9);
        assert_eq!(thumb_time(&GenSpec::ColorBars), 0.0);
    }

    #[test]
    fn tabuleiro_alfa_compoe_transparencia_e_preserva_opacos() {
        // Imagem opaca não é alterada
        let mut opaque = vec![10, 20, 30, 255, 40, 50, 60, 255];
        let orig = opaque.clone();
        composite_over_checkerboard(&mut opaque, 2, 1);
        assert_eq!(opaque, orig);

        // Imagem transparente ganha tabuleiro alternado opaco
        let mut trans = vec![0u8; 16 * 8 * 4];
        composite_over_checkerboard(&mut trans, 16, 8);
        assert_eq!(trans[3], 255);
        assert_ne!(trans[0], trans[8 * 4]);

        // Buffer curto ou dimensões nulas nunca entram em pânico
        let mut empty = vec![];
        composite_over_checkerboard(&mut empty, 0, 0);
        composite_over_checkerboard(&mut empty, 10, 10);
    }
}
