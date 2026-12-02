//! Janela *Pan/Crop do evento* com a disposição do VEGAS Pro (manual do
//! VEGAS Pro 21, pp. 250–251; `docs_obsidian/ui_references/
//! referencia_visual_janelas.md`): predefinição no alto, barra de
//! ferramentas vertical, grade de propriedades, área de trabalho clara com o
//! retângulo de enquadramento e a linha do tempo de quadros-chave embaixo.

use crate::icons::{self, Icon};
use crate::kf_window::{self, KfNav, KfRow, Workspace};
use crate::pan_crop_geom::{self, BoxGeom, Hit, MoveMode};
use crate::App;
use eframe::egui::{self, pos2, vec2, Color32, CursorIcon, Pos2, Rect, Sense, Shape, Stroke, Vec2};
use neoveg_common::curve::{Curve, Keyframe, Keyframes};
use neoveg_common::i18n::{tr, tr_args, Language};
use neoveg_common::time::Ticks;
use neoveg_engine::mask::MaskFeatherType;
use neoveg_engine::model::PanCropKey;

/// Ferramenta da barra vertical.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum PcTool {
    #[default]
    Normal,
    Zoom,
    /// Mão: arrastar desloca a vista (também com Espaço segurado).
    Hand,
}

/// Ferramenta ativa quando a linha *Máscara* está selecionada.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum MaskTool {
    #[default]
    Normal,
    AddAnchor,
    DelAnchor,
    SplitTangent,
    /// Arrastar desenha um retângulo (Shift quadrado, Ctrl do centro, Alt arredondado).
    Rect,
    /// Arrastar desenha uma oval (Shift círculo, Ctrl do centro).
    Oval,
}

/// Arrasto em andamento no modo de máscara Bézier.
#[derive(Clone, Debug, PartialEq)]
enum MaskDrag {
    Vertex(usize),
    HandleIn(usize),
    HandleOut(usize),
    /// Arrasto imediatamente após inserir nova âncora: puxa tangentes simétricas.
    NewAnchorTangents(usize),
    /// Retângulo ou oval sendo desenhado a partir de `start` (pixels do quadro).
    NewShape {
        start: Vec2,
        oval: bool,
        /// Quando `true`, o primeiro quadro válido cria uma nova máscara em vez de
        /// substituir a máscara já preenchida.
        add_new: bool,
    },
    Whole {
        start_ptr: Vec2,
        start_path: neoveg_engine::mask::MaskPath,
    },
    /// Arrasto de uma das 8 alças da caixa envolvente da máscara selecionada.
    BoxResize {
        handle: usize,
        start_box: BoxGeom,
        start_path: neoveg_engine::mask::MaskPath,
    },
    /// Arrasto no círculo de rotação da máscara selecionada.
    BoxRotate {
        center_px: Vec2,
        start_ptr: Vec2,
        start_path: neoveg_engine::mask::MaskPath,
    },
}

/// Arrasto em andamento na área de trabalho.
#[derive(Clone, Copy, Debug, PartialEq)]
struct PcDrag {
    hit: Hit,
    start: BoxGeom,
    start_ptr: Vec2,
}

/// Estado da janela (não vai para o projeto).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PanCropUi {
    pub show_props: bool,
    pub tool: PcTool,
    pub mask_tool: MaskTool,
    pub snap: bool,
    pub lock_aspect: bool,
    pub about_center: bool,
    pub move_mode: MoveMode,
    pub sync_cursor: bool,
    /// Cursor próprio da linha de quadros-chave quando não sincronizado.
    pub local: Ticks,
    pub ws: Workspace,
    pub preset: usize,
    /// Linha ativa na trilha de quadros-chave: `false` = Posição, `true` = Máscara.
    pub mask_mode: bool,
    /// Modo compacto da janela (arranjo sem linha de predefinições/título extra).
    pub compact_header: bool,
    /// Nome digitado para salvar nova predefinição própria.
    pub preset_name_draft: String,
    /// Índice da máscara ativa quando o evento possui múltiplas máscaras (`0..`).
    pub selected_mask: usize,
    /// Exibe a caixa de 8 alças e o círculo de rotação na máscara selecionada.
    pub mask_box_selected: bool,
    /// Ângulo acumulado no controle numérico / arraste de rotação da máscara.
    pub mask_rot_deg: f32,
    /// Solicita expandir e rolar até a seção *Máscara Bézier* (duplo clique na máscara).
    pub scroll_to_mask_props: bool,
    /// Vértice Bézier selecionado para exibir alças tangentes e atalho Delete.
    pub selected_mask_vertex: Option<usize>,
    /// Arrasto ativo na máscara Bézier.
    drag_mask: Option<MaskDrag>,
    /// Posição e vértice sob o ponteiro ao abrir o menu de contexto da máscara.
    mask_menu_vertex: Option<usize>,
    mask_menu_pos: Option<[f32; 2]>,
    drag: Option<PcDrag>,
}

impl Default for PanCropUi {
    fn default() -> Self {
        PanCropUi {
            show_props: true,
            tool: PcTool::Normal,
            mask_tool: MaskTool::Normal,
            snap: false,
            lock_aspect: true,
            about_center: true,
            move_mode: MoveMode::Free,
            sync_cursor: true,
            local: Ticks::ZERO,
            ws: Workspace::default(),
            preset: 0,
            mask_mode: false,
            compact_header: false,
            preset_name_draft: String::new(),
            selected_mask: 0,
            mask_box_selected: false,
            mask_rot_deg: 0.0,
            scroll_to_mask_props: false,
            selected_mask_vertex: None,
            drag_mask: None,
            mask_menu_vertex: None,
            mask_menu_pos: None,
            drag: None,
        }
    }
}

/// Predefinições embutidas da lista do alto.
const PRESETS: [&str; 4] = [
    "(Padrão)",
    "Preencher o quadro",
    "Ken Burns: aproximar",
    "Ken Burns: afastar",
];

/// Comandos que mexem no evento, aplicados depois de desenhar.
#[derive(Clone, Debug, PartialEq)]
enum PcAction {
    Restore,
    Center,
    FlipH,
    FlipV,
    MatchOutput,
    MatchSource,
    Preset(usize),
    ApplyUserPreset(usize),
    SaveUserPreset(String),
    DeleteUserPreset(usize),
    OpenEventFx,
    Nav(KfNav),
    MoveKey(usize, Ticks),
    DeleteKey(usize),
    SetCurve(usize, Curve),
    /// Bézier do quadro-chave de posição (índice, Bézier, alça de saída mexida).
    SetEase(usize, neoveg_common::ease::KeyEase, bool),
    MaintainAspect(bool),
    StretchToFill(bool),
    ToggleMaskEnabled(bool),
    UpdateMask(neoveg_engine::mask::BezierMaskData),
    AddMaskKey,
    DeleteMaskKey(usize),
    DeleteMaskKeyAtCursor,
    MoveMaskKey(usize, Ticks),
    SetMaskCurve(Option<usize>, Curve),
    SetMaskSmoothness(f32),
}

/// Contorno da letra "F" no espaço do retângulo (−1..1 nos dois eixos),
/// que mostra a orientação e o espelhamento da imagem.
const F_SHAPE: [(f32, f32); 10] = [
    (-0.30, -0.45),
    (0.30, -0.45),
    (0.30, -0.33),
    (-0.18, -0.33),
    (-0.18, -0.06),
    (0.15, -0.06),
    (0.15, 0.06),
    (-0.18, 0.06),
    (-0.18, 0.45),
    (-0.30, 0.45),
];

/// Tamanho da barrinha flutuante da máscara (botões + controle deslizante).
const MASK_BAR_SIZE: Vec2 = vec2(150.0, 52.0);

/// Onde fica a barrinha da máscara: centrada logo abaixo da forma `bb` ou, sem
/// espaço embaixo, logo acima; sempre dentro da área de trabalho `area`.
fn mask_bar_rect(bb: Rect, area: Rect) -> Rect {
    let gap = 8.0;
    let y = if bb.bottom() + gap + MASK_BAR_SIZE.y <= area.bottom() {
        bb.bottom() + gap
    } else {
        bb.top() - gap - MASK_BAR_SIZE.y
    };
    let x = bb.center().x - MASK_BAR_SIZE.x * 0.5;
    // sem clamp: os limites podem se cruzar numa área menor que a barrinha
    let x = x.min(area.right() - MASK_BAR_SIZE.x).max(area.left());
    let y = y.min(area.bottom() - MASK_BAR_SIZE.y).max(area.top());
    Rect::from_min_size(pos2(x, y), MASK_BAR_SIZE)
}

/// Altura em pixels de cada faixa do escurecimento fora da máscara.
const MASK_SHADE_ROW: f32 = 2.0;

/// Trechos `(xa, xb)` da linha horizontal `y`, entre `x0` e `x1`, que ficam fora
/// do polígono fechado (ou dentro, com `inside`), pela regra par-ímpar.
fn scanline_spans(poly: &[Pos2], y: f32, x0: f32, x1: f32, inside: bool) -> Vec<(f32, f32)> {
    let n = poly.len();
    let mut xs: Vec<f32> = Vec::new();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        if (a.y > y) != (b.y > y) {
            let x = a.x + (y - a.y) * (b.x - a.x) / (b.y - a.y);
            if x.is_finite() {
                xs.push(x.clamp(x0, x1));
            }
        }
    }
    xs.sort_by(f32::total_cmp);
    let dentro: Vec<(f32, f32)> = xs.as_chunks::<2>().0.iter().map(|&[a, b]| (a, b)).collect();
    if inside {
        return dentro.into_iter().filter(|(a, b)| b > a).collect();
    }
    let mut fora = Vec::with_capacity(dentro.len() + 1);
    let mut cur = x0;
    for (a, b) in dentro {
        if a > cur {
            fora.push((cur, a));
        }
        cur = cur.max(b);
    }
    if x1 > cur {
        fora.push((cur, x1));
    }
    fora
}

/// Forma desenhada arrastando de `a` até `b` (pixels do quadro `frame`) com as
/// ferramentas de retângulo/oval, como no VEGAS Pro: Shift força quadrado ou
/// círculo, Ctrl desenha a partir do centro e Alt arredonda os cantos do
/// retângulo. Arraste curto demais não cria nada.
fn mask_shape_from_drag(
    oval: bool,
    a: Vec2,
    b: Vec2,
    frame: Vec2,
    shift: bool,
    ctrl: bool,
    alt: bool,
) -> Option<neoveg_engine::mask::MaskPath> {
    use neoveg_engine::mask::MaskPath;
    let (fw, fh) = (frame.x.max(1.0), frame.y.max(1.0));
    let mut d = b - a;
    if !d.is_finite() {
        return None;
    }
    if shift {
        let m = d.x.abs().max(d.y.abs());
        d = vec2(m.copysign(d.x), m.copysign(d.y));
    }
    let (c, h) = if ctrl {
        (a, d.abs())
    } else {
        (a + d * 0.5, d.abs() * 0.5)
    };
    if h.x < 2.0 || h.y < 2.0 {
        return None;
    }
    let (cn, hn) = ([c.x / fw, c.y / fh], [h.x / fw, h.y / fh]);
    Some(if oval {
        MaskPath::ellipse(cn, hn)
    } else {
        let p0 = [cn[0] - hn[0], cn[1] - hn[1]];
        let p1 = [cn[0] + hn[0], cn[1] + hn[1]];
        if alt {
            MaskPath::rounded_rect(p0, p1, hn[0].min(hn[1]) * 0.3)
        } else {
            MaskPath::rect(p0, p1)
        }
    })
}

fn dashed_closed(painter: &egui::Painter, pts: &[Pos2], stroke: Stroke) {
    let mut v = pts.to_vec();
    if let Some(first) = pts.first() {
        v.push(*first);
    }
    painter.extend(Shape::dashed_line(&v, stroke, 4.0, 3.0));
}

/// Abre o painel de propriedades focado na seção *Máscara Bézier* para a máscara `mask_idx`
/// (duplo clique sobre a máscara na área de trabalho).
fn open_mask_properties(st: &mut PanCropUi, mask_idx: usize) {
    st.selected_mask = mask_idx;
    st.mask_box_selected = true;
    st.mask_mode = true;
    st.show_props = true;
    st.scroll_to_mask_props = true;
}

/// Cores do caminho do movimento desenhado na área de trabalho.
struct MotionPathStyle {
    line: Color32,
    dot: Color32,
    active: Color32,
    outline: Color32,
}

/// Desenha o caminho do movimento entre quadros-chave na área de trabalho:
/// segmentos interpolados, marcas de velocidade ao longo do percurso e losangos nos quadros-chave.
fn paint_motion_path(
    painter: &egui::Painter,
    pts: &[pan_crop_geom::MotionPathPoint],
    active_key_idx: Option<usize>,
    to_screen: impl Fn(Vec2) -> Pos2,
    style: MotionPathStyle,
) {
    if pts.len() < 2 {
        return;
    }
    let stroke = Stroke::new(1.5_f32, style.line);
    let hold_stroke = Stroke::new(1.0_f32, style.line.gamma_multiply(0.55));
    for pair in pts.windows(2) {
        let a = to_screen(pair[0].pos);
        let b = to_screen(pair[1].pos);
        if pair[1].is_hold {
            painter.extend(Shape::dashed_line(&[a, b], hold_stroke, 3.0, 4.0));
        } else {
            painter.line_segment([a, b], stroke);
        }
    }
    for pt in pts {
        let sp = to_screen(pt.pos);
        if pt.is_keyframe {
            let is_active = active_key_idx.is_some() && active_key_idx == pt.key_index;
            let r = if is_active { 5.0_f32 } else { 4.0_f32 };
            let diamond = vec![
                pos2(sp.x, sp.y - r),
                pos2(sp.x + r, sp.y),
                pos2(sp.x, sp.y + r),
                pos2(sp.x - r, sp.y),
            ];
            painter.add(Shape::convex_polygon(
                diamond,
                if is_active { style.active } else { style.dot },
                Stroke::new(1.0_f32, style.outline),
            ));
        } else {
            painter.circle_filled(sp, 2.0_f32, style.dot);
        }
    }
}

impl App {
    pub(crate) fn pan_crop_window(&mut self, ctx: &egui::Context) {
        let Some(id) = self.dlg.pan_crop else { return };
        let Some(ev) = self.project.event(id).cloned() else {
            self.dlg.pan_crop = None;
            return;
        };
        let Some(m) = self.project.media(ev.media_id).cloned() else {
            return;
        };
        let s = self.project.settings.clone();
        let frame = vec2(s.width.max(1) as f32, s.height.max(1) as f32);
        let src_size = if m.width > 0 && m.height > 0 {
            vec2(m.width as f32, m.height as f32)
        } else {
            frame
        };
        let tol = s.frame_dur().div_i64(2);
        let mut st = self.dlg.pc.clone();
        let timeline_local = (self.cursor - ev.start).clamp_safe(Ticks::ZERO, ev.length);
        if st.sync_cursor {
            st.local = timeline_local;
        }
        let local = st.local.clamp_safe(Ticks::ZERO, ev.length);
        self.load_pan_crop_texture(ctx, id, &ev, &m, local);
        let lang = self.lang();
        let cur = neoveg_engine::model::eval_pan_crop_smooth(&ev.pan_crop, local);
        let user_presets = self.prefs.pan_crop_presets.clone();
        let mut open = true;
        let mut new_key: Option<PanCropKey> = None;
        let mut actions: Vec<PcAction> = Vec::new();
        let mut seek: Option<Ticks> = None;
        let theme = self.theme.clone();
        let key_idx = ev
            .pan_crop
            .keys
            .iter()
            .rposition(|k| k.t <= local + tol)
            .unwrap_or(0);
        crate::dialog_window::DialogWindow::new(tr_args(
            lang,
            "Pan/Crop do evento — {name}",
            &[("name", &ev.name)],
        ))
        .id(egui::Id::new("pan_crop_win"))
        .open(&mut open)
        .default_size([1080.0, 700.0])
        .min_size([640.0, 420.0])
        .resizable(true)
        .show(ctx, |ui| {
            // Cabeçalho com cadeia em pílulas `●—[Pan/Crop]—[FX]—●` e 3 arranjos de janela
            ui.horizontal(|ui| {
                icons::paint_inline(ui, Icon::PanCrop, 14.0, &theme);
                ui.label(egui::RichText::new("●—").weak());
                let _ = ui.selectable_label(true, tr(lang, "Pan/Crop"));
                ui.label(egui::RichText::new("—").weak());
                let fx_lbl = if ev.fx.is_empty() {
                    tr(lang, "FX").to_string()
                } else {
                    format!("FX ({})", ev.fx.len())
                };
                if ui
                    .selectable_label(false, fx_lbl)
                    .on_hover_text(tr(lang, "Abrir cadeia de efeitos do evento"))
                    .clicked()
                {
                    actions.push(PcAction::OpenEventFx);
                }
                ui.label(egui::RichText::new("—●").weak());
                ui.separator();
                ui.add(egui::Label::new(&ev.name).truncate());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icons::small_icon_button(ui, Icon::ViewList, None, st.compact_header, &theme)
                        .on_hover_text(tr(lang, "Arranjo compacto"))
                        .clicked()
                    {
                        st.compact_header = !st.compact_header;
                    }
                    if icons::small_icon_button(
                        ui,
                        Icon::LayoutWindow,
                        None,
                        !st.show_props && !st.compact_header,
                        &theme,
                    )
                    .on_hover_text(tr(lang, "Somente área de trabalho"))
                    .clicked()
                    {
                        st.show_props = false;
                        st.compact_header = false;
                    }
                    if icons::small_icon_button(
                        ui,
                        Icon::GearProps,
                        None,
                        st.show_props && !st.compact_header,
                        &theme,
                    )
                    .on_hover_text(tr(lang, "Propriedades e área de trabalho"))
                    .clicked()
                    {
                        st.show_props = true;
                        st.compact_header = false;
                    }
                });
            });
            if !st.compact_header {
                ui.horizontal(|ui| {
                    ui.label(tr(lang, "Predefinição:"));
                    let sel_text = if st.preset < PRESETS.len() {
                        tr(lang, PRESETS[st.preset]).to_string()
                    } else {
                        user_presets
                            .get(st.preset - PRESETS.len())
                            .map(|p| p.name.clone())
                            .unwrap_or_else(|| tr(lang, PRESETS[0]).to_string())
                    };
                    egui::ComboBox::from_id_salt("pc_preset")
                        .width((ui.available_width() - 250.0).max(140.0))
                        .selected_text(sel_text)
                        .show_ui(ui, |ui| {
                            for (i, p) in PRESETS.iter().enumerate() {
                                if ui.selectable_label(st.preset == i, tr(lang, p)).clicked() {
                                    st.preset = i;
                                    actions.push(PcAction::Preset(i));
                                }
                            }
                            if !user_presets.is_empty() {
                                ui.separator();
                                for (ui_i, up) in user_presets.iter().enumerate() {
                                    let idx = PRESETS.len() + ui_i;
                                    if ui.selectable_label(st.preset == idx, &up.name).clicked() {
                                        st.preset = idx;
                                        actions.push(PcAction::ApplyUserPreset(ui_i));
                                    }
                                }
                            }
                        });
                    ui.add(
                        egui::TextEdit::singleline(&mut st.preset_name_draft)
                            .desired_width(120.0)
                            .hint_text(tr(lang, "Nome da predefinição")),
                    );
                    if ui
                        .button(tr(lang, "Salvar"))
                        .on_hover_text(tr(lang, "Salvar predefinição própria de Pan/Crop"))
                        .clicked()
                    {
                        let n = st.preset_name_draft.trim().to_string();
                        if !n.is_empty() {
                            actions.push(PcAction::SaveUserPreset(n));
                            st.preset_name_draft.clear();
                        }
                    }
                    if st.preset >= PRESETS.len() {
                        let ui_i = st.preset - PRESETS.len();
                        if ui
                            .button("×")
                            .on_hover_text(tr(lang, "Excluir predefinição selecionada"))
                            .clicked()
                        {
                            actions.push(PcAction::DeleteUserPreset(ui_i));
                            st.preset = 0;
                        }
                    }
                });
            }
            ui.separator();
            let strip_h = kf_window::keyframe_strip_height(
                ui.ctx(),
                egui::Id::new("pc_strip"),
                2,
                true,
                156.0,
            );
            let top_h = (ui.available_height() - strip_h).max(200.0);
            let top_w = ui.available_width();
            ui.allocate_ui(vec2(top_w, top_h), |ui| {
                ui.horizontal_top(|ui| {
                    self.pc_toolbar(ui, top_h, &mut st, lang);
                    if st.show_props {
                        // coluna das propriedades: layout vertical explícito; herdando o
                        // horizontal do pai, as seções saíam lado a lado e se sobrepunham
                        ui.allocate_ui_with_layout(
                            vec2(272.0, top_h),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_width(272.0);
                                egui::ScrollArea::vertical()
                                    .id_salt("pc_props")
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        if let Some(k) = self.pc_properties(
                                            ui,
                                            &ev,
                                            &cur,
                                            key_idx,
                                            local,
                                            tol,
                                            frame,
                                            &mut st,
                                            &mut actions,
                                            lang,
                                        ) {
                                            new_key = Some(k);
                                        }
                                    });
                            },
                        );
                    }
                    let canvas = vec2(ui.available_width().max(120.0), top_h.max(64.0));
                    if let Some(k) = self.pc_workspace(
                        ui,
                        canvas,
                        &ev,
                        &cur,
                        frame,
                        src_size,
                        local,
                        tol,
                        &mut st,
                        &mut actions,
                        lang,
                    ) {
                        new_key = Some(k);
                    }
                });
            });
            ui.add_space(2.0);
            let mask_keys: Vec<(Ticks, Curve)> = ev
                .pan_crop_mask
                .as_deref()
                .map(|m| m.keyframes.iter().map(|k| (k.time, k.curve)).collect())
                .unwrap_or_default();
            let rows = [
                KfRow {
                    label: tr(lang, "Posição"),
                    keys: ev.pan_crop.keys.iter().map(|k| (k.t, k.curve)).collect(),
                    eases: ev.pan_crop.keys.iter().map(|k| k.ease).collect(),
                    values: Vec::new(),
                    removable: false,
                    bypassed: false,
                    bezier: true,
                    checked: None,
                    selected: !st.mask_mode,
                },
                KfRow {
                    label: tr(lang, "Máscara"),
                    keys: mask_keys,
                    eases: Vec::new(),
                    values: Vec::new(),
                    removable: false,
                    bypassed: false,
                    bezier: false,
                    checked: Some(ev.pan_crop_mask_enabled),
                    selected: st.mask_mode,
                },
            ];
            let mut sync = st.sync_cursor;
            let fmt = |t: Ticks| self.fmt_time(t);
            let out = kf_window::keyframe_strip(
                ui,
                egui::Id::new("pc_strip"),
                &rows,
                ev.length,
                local,
                &mut sync,
                &fmt,
                &theme,
                lang,
            );
            if let Some(ri) = out.select_row {
                st.mask_mode = ri == 1;
            }
            if out.toggle_row == Some(1) {
                actions.push(PcAction::ToggleMaskEnabled(!ev.pan_crop_mask_enabled));
                st.mask_mode = true;
            }
            if sync != st.sync_cursor {
                st.sync_cursor = sync;
                if sync {
                    seek = Some(local);
                }
            }
            if let Some(t) = out.seek {
                seek = Some(t);
            }
            if let Some(n) = out.nav {
                if st.mask_mode {
                    match n {
                        KfNav::Add => actions.push(PcAction::AddMaskKey),
                        KfNav::Delete => actions.push(PcAction::DeleteMaskKeyAtCursor),
                        other => actions.push(PcAction::Nav(other)),
                    }
                } else {
                    actions.push(PcAction::Nav(n));
                }
            }
            if let Some((ri, ki, t)) = out.move_key {
                if ri == 1 {
                    actions.push(PcAction::MoveMaskKey(ki, t));
                } else {
                    actions.push(PcAction::MoveKey(ki, t));
                }
            }
            if let Some((ri, ki, c)) = out.set_curve {
                if ri == 1 {
                    actions.push(PcAction::SetMaskCurve(Some(ki), c));
                } else {
                    actions.push(PcAction::SetCurve(ki, c));
                }
            }
            if let Some((ri, ki, e, edited_out)) = out.set_ease {
                if ri == 0 {
                    actions.push(PcAction::SetEase(ki, e, edited_out));
                }
            }
            if let Some((ri, ki)) = out.delete_key {
                if ri == 1 {
                    actions.push(PcAction::DeleteMaskKey(ki));
                } else {
                    actions.push(PcAction::DeleteKey(ki));
                }
            }
        });

        // tempo dos botões de navegação (segue a linha ativa: Posição ou Máscara)
        let times: Vec<Ticks> = if st.mask_mode {
            ev.pan_crop_mask
                .as_deref()
                .map(|m| m.keyframes.iter().map(|k| k.time).collect())
                .unwrap_or_default()
        } else {
            ev.pan_crop.keys.iter().map(|k| k.t).collect()
        };
        for a in &actions {
            if let PcAction::Nav(n) = a {
                if let Some(t) = kf_window::nav_target(&times, local, *n) {
                    seek = Some(t);
                }
            }
        }
        if let Some(t) = seek {
            let q = s.fps.quantize(ev.start + t);
            let t = (q - ev.start).clamp_safe(Ticks::ZERO, ev.length);
            st.local = t;
            if st.sync_cursor {
                self.set_cursor(ev.start + t);
            }
        }
        let changed = self.apply_pan_crop(id, &ev, local, tol, frame, src_size, new_key, &actions);
        self.dlg.pc = st;
        if changed {
            self.dialog_change();
        }
        if !open {
            self.dlg.pan_crop = None;
            self.dlg.pc_tex = None;
            self.dlg.pc.drag = None;
            self.dlg.pc.drag_mask = None;
        }
    }

    /// Textura da imagem de origem no tempo local, refeita quando o quadro muda.
    fn load_pan_crop_texture(
        &mut self,
        ctx: &egui::Context,
        id: neoveg_common::curve::Id,
        ev: &neoveg_engine::model::Event,
        m: &neoveg_engine::model::MediaItem,
        local: Ticks,
    ) {
        let s = &self.project.settings;
        let frame_key = (id, s.fps.ticks_to_frame_round(local));
        let stale = self
            .dlg
            .pc_tex
            .as_ref()
            .map(|t| t.1 != frame_key)
            .unwrap_or(true)
            || self.generation.is_multiple_of(97);
        if !stale {
            return;
        }
        let mt = ev
            .media_time(ev.start + local, m.duration)
            .unwrap_or(Ticks::ZERO);
        let (gw, gh) = (s.width / 2, s.height / 2);
        if let Some(img) = self.media.video_frame(m, mt, gw.max(1), gh.max(1)) {
            let max = 960u32;
            let sc = (max as f32 / img.width().max(img.height()).max(1) as f32).min(1.0);
            let small = if sc < 1.0 {
                image::imageops::resize(
                    &*img,
                    ((img.width() as f32 * sc) as u32).max(1),
                    ((img.height() as f32 * sc) as u32).max(1),
                    image::imageops::FilterType::Triangle,
                )
            } else {
                (*img).clone()
            };
            let ci = crate::rgba_to_color_image(&small);
            let tex = ctx.load_texture("pancrop_src", ci, egui::TextureOptions::LINEAR);
            self.dlg.pc_tex = Some((tex, frame_key));
        }
    }

    /// Barra de ferramentas vertical (manual do VEGAS Pro 21, pp. 250–251).
    /// Largura fixa de 34 px para que separadores internos nunca expandam a
    /// coluna sobre as propriedades e a área de trabalho.
    fn pc_toolbar(&self, ui: &mut egui::Ui, height: f32, st: &mut PanCropUi, lang: Language) {
        let th = &self.theme;
        let paint_bar_sep = |ui: &mut egui::Ui| {
            let (r, _) = ui.allocate_exact_size(vec2(24.0, 6.0), Sense::hover());
            ui.painter().line_segment(
                [
                    pos2(r.left() + 2.0, r.center().y),
                    pos2(r.right() - 2.0, r.center().y),
                ],
                Stroke::new(1.0_f32, th.border),
            );
        };
        ui.allocate_ui_with_layout(
            vec2(34.0, height.max(64.0)),
            egui::Layout::top_down(egui::Align::Center),
            |ui| {
                ui.set_width(34.0);
                ui.set_max_width(34.0);
                ui.spacing_mut().item_spacing.y = 2.0;
                if icons::icon_button(ui, Icon::GearProps, None, st.show_props, true, th)
                    .on_hover_text(tr(lang, "Mostrar propriedades"))
                    .clicked()
                {
                    st.show_props = !st.show_props;
                }
                if icons::icon_button(
                    ui,
                    Icon::NormalTool,
                    None,
                    st.tool == PcTool::Normal,
                    true,
                    th,
                )
                .on_hover_text(tr(lang, "Ferramenta de edição normal"))
                .clicked()
                {
                    st.tool = PcTool::Normal;
                }
                if icons::icon_button(ui, Icon::ZoomGlass, None, st.tool == PcTool::Zoom, true, th)
                    .on_hover_text(tr(
                        lang,
                        "Ferramenta de zoom (clique amplia, botão direito reduz)",
                    ))
                    .clicked()
                {
                    st.tool = PcTool::Zoom;
                }
                if icons::icon_button(ui, Icon::HandPan, None, st.tool == PcTool::Hand, true, th)
                    .on_hover_text(tr(lang, "Ferramenta mão (ou segure Espaço)"))
                    .clicked()
                {
                    st.tool = PcTool::Hand;
                }
                if icons::icon_button(ui, Icon::MagnetSnap, None, st.snap, true, th)
                    .on_hover_text(tr(lang, "Encaixar na grade"))
                    .clicked()
                {
                    st.snap = !st.snap;
                }
                if icons::icon_button(ui, Icon::LockClosed, None, st.lock_aspect, true, th)
                    .on_hover_text(tr(
                        lang,
                        "Travar proporção (segure Ctrl ao arrastar para alternar)",
                    ))
                    .clicked()
                {
                    st.lock_aspect = !st.lock_aspect;
                }
                if icons::icon_button(ui, Icon::ScaleAboutCenter, None, st.about_center, true, th)
                    .on_hover_text(tr(
                        lang,
                        "Dimensionar em torno do centro (segure Alt ao arrastar para alternar)",
                    ))
                    .clicked()
                {
                    st.about_center = !st.about_center;
                }
                let (icon, tip, next) = match st.move_mode {
                    MoveMode::Free => (Icon::MoveFree, "Mover livremente", MoveMode::XOnly),
                    MoveMode::XOnly => (Icon::MoveXOnly, "Mover só em X", MoveMode::YOnly),
                    MoveMode::YOnly => (Icon::MoveYOnly, "Mover só em Y", MoveMode::Free),
                };
                if icons::icon_button(ui, icon, None, false, true, th)
                    .on_hover_text(tr(lang, tip))
                    .clicked()
                {
                    st.move_mode = next;
                }
                if st.mask_mode {
                    paint_bar_sep(ui);
                    if icons::icon_button(
                        ui,
                        Icon::TrackMask,
                        None,
                        st.tool == PcTool::Normal && st.mask_tool == MaskTool::Normal,
                        true,
                        th,
                    )
                    .on_hover_text(tr(
                        lang,
                        "Máscara: selecionar e mover vértices, tangentes ou a máscara inteira",
                    ))
                    .clicked()
                    {
                        st.tool = PcTool::Normal;
                        st.mask_tool = MaskTool::Normal;
                    }
                    if icons::icon_button(
                        ui,
                        Icon::InsertMarker,
                        None,
                        st.tool == PcTool::Normal && st.mask_tool == MaskTool::AddAnchor,
                        true,
                        th,
                    )
                    .on_hover_text(tr(
                        lang,
                        "Máscara: criar âncora (clique na borda ou arraste para curvar)",
                    ))
                    .clicked()
                    {
                        st.tool = PcTool::Normal;
                        st.mask_tool = MaskTool::AddAnchor;
                    }
                    if icons::icon_button(
                        ui,
                        Icon::KeyframeDelete,
                        None,
                        st.tool == PcTool::Normal && st.mask_tool == MaskTool::DelAnchor,
                        true,
                        th,
                    )
                    .on_hover_text(tr(lang, "Máscara: excluir âncora"))
                    .clicked()
                    {
                        st.tool = PcTool::Normal;
                        st.mask_tool = MaskTool::DelAnchor;
                    }
                    if icons::icon_button(
                        ui,
                        Icon::Envelopes,
                        None,
                        st.tool == PcTool::Normal && st.mask_tool == MaskTool::SplitTangent,
                        true,
                        th,
                    )
                    .on_hover_text(tr(lang, "Máscara: alternar tangente suave/canto"))
                    .clicked()
                    {
                        st.tool = PcTool::Normal;
                        st.mask_tool = MaskTool::SplitTangent;
                    }
                    for (tool, icon, tip) in [
                        (
                            MaskTool::Rect,
                            Icon::MaskRect,
                            "Máscara retangular ou quadrada: arraste (Shift quadrado, Ctrl a partir do centro, Alt cantos arredondados)",
                        ),
                        (
                            MaskTool::Oval,
                            Icon::MaskOval,
                            "Máscara oval ou circular: arraste (Shift círculo, Ctrl a partir do centro)",
                        ),
                    ] {
                        if icons::icon_button(
                            ui,
                            icon,
                            None,
                            st.tool == PcTool::Normal && st.mask_tool == tool,
                            true,
                            th,
                        )
                        .on_hover_text(tr(lang, tip))
                        .clicked()
                        {
                            st.tool = PcTool::Normal;
                            st.mask_tool = tool;
                        }
                    }
                }
                paint_bar_sep(ui);
                if ui
                    .small_button("+")
                    .on_hover_text(tr(lang, "Ampliar zoom"))
                    .clicked()
                {
                    st.ws.zoom_pct = (st.ws.zoom_pct * 1.25)
                        .clamp(kf_window::WS_MIN_ZOOM, kf_window::WS_MAX_ZOOM);
                }
                if ui
                    .small_button("−")
                    .on_hover_text(tr(lang, "Reduzir zoom"))
                    .clicked()
                {
                    st.ws.zoom_pct = (st.ws.zoom_pct * 0.8)
                        .clamp(kf_window::WS_MIN_ZOOM, kf_window::WS_MAX_ZOOM);
                }
            },
        );
    }

    /// Grade de propriedades. Devolve o quadro-chave editado, se houver.
    #[allow(clippy::too_many_arguments)]
    fn pc_properties(
        &self,
        ui: &mut egui::Ui,
        ev: &neoveg_engine::model::Event,
        cur: &PanCropKey,
        key_idx: usize,
        local: Ticks,
        tol: Ticks,
        frame: Vec2,
        st: &mut PanCropUi,
        actions: &mut Vec<PcAction>,
        lang: Language,
    ) -> Option<PanCropKey> {
        let th = &self.theme;
        let g = BoxGeom::from_key(cur, frame);
        let mut out = None;
        let sec = |name: &str| egui::Id::new(("pc_sec", name.to_string()));
        kf_window::prop_section(ui, sec("pos"), tr(lang, "Posição"), true, th, |ui| {
            let (mut w, mut h) = (g.half.x * 2.0, g.half.y * 2.0);
            let (mut x, mut y) = (g.center.x, g.center.y);
            let big = frame.x.max(frame.y) * 20.0;
            let mut ng = g;
            if kf_window::prop_num(ui, tr(lang, "Largura:"), &mut w, 1.0, 1, 2.0..=big) {
                let k = w / (g.half.x * 2.0).max(1e-3);
                ng.half = if st.lock_aspect {
                    g.half * k
                } else {
                    vec2(w * 0.5, g.half.y)
                };
                out = Some(ng.to_key(cur, frame));
            }
            if kf_window::prop_num(ui, tr(lang, "Altura:"), &mut h, 1.0, 1, 2.0..=big) {
                let k = h / (g.half.y * 2.0).max(1e-3);
                ng.half = if st.lock_aspect {
                    g.half * k
                } else {
                    vec2(g.half.x, h * 0.5)
                };
                out = Some(ng.to_key(cur, frame));
            }
            if kf_window::prop_num(ui, tr(lang, "Centro X:"), &mut x, 1.0, 1, -big..=big) {
                ng.center.x = x;
                out = Some(ng.to_key(cur, frame));
            }
            if kf_window::prop_num(ui, tr(lang, "Centro Y:"), &mut y, 1.0, 1, -big..=big) {
                ng.center.y = y;
                out = Some(ng.to_key(cur, frame));
            }
        });
        kf_window::prop_section(ui, sec("rot"), tr(lang, "Rotação"), true, th, |ui| {
            let mut a = g.rot_deg;
            if kf_window::prop_num(ui, tr(lang, "Ângulo:"), &mut a, 0.5, 1, -360.0..=360.0) {
                out = Some(PanCropKey {
                    rot: a,
                    ..out.clone().unwrap_or_else(|| cur.clone())
                });
            }
            // a rotação é sempre em torno do centro do retângulo
            kf_window::prop_row(ui, tr(lang, "Centro X:"), |ui| {
                ui.add_enabled(false, egui::Label::new(format!("{:.1}", g.center.x)));
            });
            kf_window::prop_row(ui, tr(lang, "Centro Y:"), |ui| {
                ui.add_enabled(false, egui::Label::new(format!("{:.1}", g.center.y)));
            });
        });
        kf_window::prop_section(
            ui,
            sec("interp"),
            tr(lang, "Interpolação de quadros-chave"),
            true,
            th,
            |ui| {
                let target_lbl = if st.mask_mode {
                    tr(lang, "Animação de máscara")
                } else {
                    tr(lang, "Animação de posição")
                };
                kf_window::prop_row(ui, tr(lang, "Linha ativa:"), |ui| {
                    ui.label(egui::RichText::new(target_lbl).strong().small());
                });
                if st.mask_mode {
                    let md = ev.pan_crop_mask.as_deref();
                    let m_idx = md.and_then(|m| m.active_key_index(local, tol));
                    let current = m_idx
                        .and_then(|i| md.and_then(|m| m.keyframes.get(i)))
                        .map(|k| k.curve);
                    let mut c = current.unwrap_or(Curve::Smooth);
                    kf_window::prop_row(ui, tr(lang, "Tipo:"), |ui| {
                        egui::ComboBox::from_id_salt("pc_mask_curve")
                            .selected_text(c.name_in(lang))
                            .show_ui(ui, |ui| {
                                for k in Curve::ALL.iter().take(6) {
                                    ui.selectable_value(&mut c, *k, k.name_in(lang));
                                }
                            });
                        if Some(c) != current {
                            actions.push(PcAction::SetMaskCurve(m_idx, c));
                        }
                    });
                    let mut sm = m_idx
                        .and_then(|i| md.and_then(|m| m.keyframes.get(i)))
                        .map(|k| k.smoothness_safe())
                        .unwrap_or(0.0);
                    if kf_window::prop_num(ui, tr(lang, "Suavidade:"), &mut sm, 1.0, 0, 0.0..=100.0)
                    {
                        actions.push(PcAction::SetMaskSmoothness(sm));
                    }
                    kf_window::paint_curve_preview(ui, c, sm, th);
                } else {
                    let current = ev.pan_crop.keys.get(key_idx).map(|k| k.curve);
                    let cur_ease = ev.pan_crop.keys.get(key_idx).and_then(|k| k.ease);
                    let c = current.unwrap_or_default();
                    kf_window::prop_row(ui, tr(lang, "Tipo:"), |ui| {
                        let choice =
                            kf_window::interp_combo(ui, "pc_curve", current, cur_ease, lang);
                        match choice {
                            _ if current.is_none() => {}
                            Some(kf_window::InterpChoice::Curve(nc)) => {
                                actions.push(PcAction::SetCurve(key_idx, nc));
                            }
                            Some(kf_window::InterpChoice::Ease(e)) => {
                                actions.push(PcAction::SetEase(key_idx, e, true));
                            }
                            None => {}
                        }
                    });
                    if let Some(e) = cur_ease {
                        // Bézier: velocidade e influência no lugar da suavidade
                        if let Some((ne, edited_out)) = kf_window::ease_fields(ui, e, lang) {
                            actions.push(PcAction::SetEase(key_idx, ne, edited_out));
                        }
                        let sides =
                            neoveg_common::ease::segment_sides(&ev.pan_crop.ease_keys(), key_idx);
                        kf_window::paint_progress_preview(ui, th, |u| match sides {
                            Some((o, i)) => neoveg_common::ease::bezier_progress(o, i, u),
                            None => u,
                        });
                    } else {
                        let mut sm = cur.smoothness_safe();
                        if kf_window::prop_num(
                            ui,
                            tr(lang, "Suavidade:"),
                            &mut sm,
                            1.0,
                            0,
                            0.0..=100.0,
                        ) {
                            out = Some(PanCropKey {
                                smoothness: sm,
                                ..out.clone().unwrap_or_else(|| cur.clone())
                            });
                        }
                        kf_window::paint_curve_preview(ui, c, sm, th);
                    }
                }
            },
        );
        kf_window::prop_section(ui, sec("src"), tr(lang, "Origem"), false, th, |ui| {
            kf_window::prop_row(ui, tr(lang, "Manter proporção:"), |ui| {
                let mut v = ev.maintain_aspect;
                if ui.checkbox(&mut v, "").changed() {
                    actions.push(PcAction::MaintainAspect(v));
                }
            });
            kf_window::prop_row(ui, tr(lang, "Esticar para preencher:"), |ui| {
                let mut v = ev.pan_crop_stretch_to_fill;
                if ui.checkbox(&mut v, "").changed() {
                    actions.push(PcAction::StretchToFill(v));
                }
            });
        });
        if st.mask_mode || ev.pan_crop_mask_enabled {
            let mask_sec_id = sec("mask");
            if st.scroll_to_mask_props {
                ui.data_mut(|d| d.insert_temp(mask_sec_id, true));
                ui.scroll_to_cursor(Some(egui::Align::TOP));
                st.scroll_to_mask_props = false;
            }
            kf_window::prop_section(
                ui,
                mask_sec_id,
                tr(lang, "Máscara Bézier"),
                true,
                th,
                |ui| {
                    let mut mask_on = ev.pan_crop_mask_enabled;
                    kf_window::prop_row(ui, tr(lang, "Ativar máscara:"), |ui| {
                        if ui.checkbox(&mut mask_on, "").changed() {
                            actions.push(PcAction::ToggleMaskEnabled(mask_on));
                        }
                    });
                    let mut md = ev
                        .pan_crop_mask
                        .as_deref()
                        .cloned()
                        .unwrap_or_else(neoveg_engine::mask::BezierMaskData::empty);
                    let mut m_changed = false;
                    let mut layers_changed = false;
                    kf_window::prop_row(ui, tr(lang, "Aplicar a FX:"), |ui| {
                        if ui
                            .checkbox(&mut md.apply_to_fx, "")
                            .on_hover_text(tr(
                                lang,
                                "Restringe os efeitos do evento à área mascarada em vez de recortar o vídeo",
                            ))
                            .changed()
                        {
                            m_changed = true;
                        }
                    });
                    let mut layers = md.evaluate_layers_at(local);
                    if layers.is_empty() {
                        layers.push(neoveg_engine::mask::MaskLayer::empty());
                    }
                    let sel_idx = st.selected_mask.min(layers.len().saturating_sub(1));
                    st.selected_mask = sel_idx;

                    // Seletor de múltiplas máscaras por evento (+, Duplicar, ×)
                    kf_window::prop_row(ui, tr(lang, "Máscara:"), |ui| {
                        let sel_n = (sel_idx + 1).to_string();
                        let sel_lbl = tr_args(lang, "Máscara {n}", &[("n", &sel_n)]);
                        egui::ComboBox::from_id_salt("pc_mask_sel")
                            .width(86.0)
                            .selected_text(sel_lbl)
                            .show_ui(ui, |ui| {
                                for (i, l) in layers.iter().enumerate() {
                                    let n = (i + 1).to_string();
                                    let lbl = tr_args(lang, "Máscara {n}", &[("n", &n)]);
                                    if ui.selectable_label(sel_idx == i, lbl).clicked() {
                                        st.selected_mask = i;
                                        st.selected_mask_vertex = None;
                                        st.mask_rot_deg = 0.0;
                                        st.mask_box_selected =
                                            l.path.closed && l.path.vertices.len() >= 2;
                                    }
                                }
                            });
                    });
                    ui.horizontal_wrapped(|ui| {
                        let can_add = md.mask_count() < neoveg_engine::mask::MAX_MASKS_PER_EVENT;
                        if ui
                            .add_enabled(
                                can_add,
                                egui::Button::new(tr(lang, "Nova máscara")).small(),
                            )
                            .clicked()
                        {
                            let ni = md.add_mask(neoveg_engine::mask::MaskLayer::empty());
                            layers = md.evaluate_layers_at(local);
                            st.selected_mask = ni;
                            st.selected_mask_vertex = None;
                            st.mask_box_selected = false;
                            st.mask_rot_deg = 0.0;
                            st.mask_mode = true;
                            st.mask_tool = MaskTool::AddAnchor;
                            m_changed = true;
                        }
                        if ui
                            .add_enabled(can_add, egui::Button::new(tr(lang, "Duplicar")).small())
                            .on_hover_text(tr(lang, "Duplicar a máscara selecionada"))
                            .clicked()
                        {
                            if let Some(ni) = md.duplicate_mask(sel_idx, local, [0.03, 0.03]) {
                                layers = md.evaluate_layers_at(local);
                                st.selected_mask = ni;
                                st.selected_mask_vertex = None;
                                st.mask_box_selected = true;
                                st.mask_rot_deg = 0.0;
                                m_changed = true;
                            }
                        }
                        if ui.small_button(tr(lang, "Excluir máscara")).clicked() {
                            let next = md.remove_mask(sel_idx);
                            layers = md.evaluate_layers_at(local);
                            st.selected_mask = next;
                            st.selected_mask_vertex = None;
                            st.mask_box_selected = false;
                            st.mask_rot_deg = 0.0;
                            m_changed = true;
                        }
                    });

                    let sel_idx = st.selected_mask.min(layers.len().saturating_sub(1));
                    st.selected_mask = sel_idx;
                    if let Some(layer) = layers.get_mut(sel_idx) {
                        kf_window::prop_row(ui, tr(lang, "Modo:"), |ui| {
                            let lbl = if layer.invert {
                                tr(lang, "Negativa (recorte)")
                            } else {
                                tr(lang, "Positiva (manter interior)")
                            };
                            egui::ComboBox::from_id_salt("pc_mask_inv")
                                .selected_text(lbl)
                                .show_ui(ui, |ui| {
                                    if ui
                                        .selectable_label(
                                            !layer.invert,
                                            tr(lang, "Positiva (manter interior)"),
                                        )
                                        .clicked()
                                    {
                                        layer.invert = false;
                                        layers_changed = true;
                                    }
                                    if ui
                                        .selectable_label(
                                            layer.invert,
                                            tr(lang, "Negativa (recorte)"),
                                        )
                                        .clicked()
                                    {
                                        layer.invert = true;
                                        layers_changed = true;
                                    }
                                });
                        });
                        if let Some(mb) = pan_crop_geom::mask_box_geom(&layer.path, frame) {
                            let big = frame.x.max(frame.y) * 4.0;
                            let mut px = mb.center.x;
                            let mut py = mb.center.y;
                            let mut mw = mb.half.x * 2.0;
                            let mut mh = mb.half.y * 2.0;
                            let fw = frame.x.max(1.0);
                            let fh = frame.y.max(1.0);
                            if kf_window::prop_num(
                                ui,
                                tr(lang, "Posição X:"),
                                &mut px,
                                1.0,
                                1,
                                -big..=big,
                            ) {
                                layer.path.translate((px - mb.center.x) / fw, 0.0);
                                layers_changed = true;
                            }
                            if kf_window::prop_num(
                                ui,
                                tr(lang, "Posição Y:"),
                                &mut py,
                                1.0,
                                1,
                                -big..=big,
                            ) {
                                layer.path.translate(0.0, (py - mb.center.y) / fh);
                                layers_changed = true;
                            }
                            if kf_window::prop_num(
                                ui,
                                tr(lang, "Largura:"),
                                &mut mw,
                                1.0,
                                1,
                                2.0..=big,
                            ) {
                                let sx = mw / (mb.half.x * 2.0).max(1.0);
                                let sy = if st.lock_aspect { sx } else { 1.0 };
                                layer.path.scale_about(
                                    [mb.center.x / fw, mb.center.y / fh],
                                    sx,
                                    sy,
                                );
                                layers_changed = true;
                            }
                            if kf_window::prop_num(
                                ui,
                                tr(lang, "Altura:"),
                                &mut mh,
                                1.0,
                                1,
                                2.0..=big,
                            ) {
                                let sy = mh / (mb.half.y * 2.0).max(1.0);
                                let sx = if st.lock_aspect { sy } else { 1.0 };
                                layer.path.scale_about(
                                    [mb.center.x / fw, mb.center.y / fh],
                                    sx,
                                    sy,
                                );
                                layers_changed = true;
                            }
                            let mut rot = st.mask_rot_deg;
                            if kf_window::prop_num(
                                ui,
                                tr(lang, "Ângulo:"),
                                &mut rot,
                                0.5,
                                1,
                                -360.0..=360.0,
                            ) {
                                let delta = rot - st.mask_rot_deg;
                                st.mask_rot_deg = rot;
                                layer.path.rotate_in_frame(
                                    [mb.center.x / fw, mb.center.y / fh],
                                    delta,
                                    fw,
                                    fh,
                                );
                                layers_changed = true;
                            }
                        }
                        if kf_window::prop_num(
                            ui,
                            tr(lang, "Suavização:"),
                            &mut layer.feather,
                            0.5,
                            1,
                            0.0..=100.0,
                        ) {
                            layers_changed = true;
                        }
                        kf_window::prop_row(ui, tr(lang, "Tipo de suavização:"), |ui| {
                            let nome = |t: MaskFeatherType| match t {
                                MaskFeatherType::Inside => tr(lang, "Dentro"),
                                MaskFeatherType::Both => tr(lang, "Nos dois lados"),
                                MaskFeatherType::Outside => tr(lang, "Fora"),
                            };
                            egui::ComboBox::from_id_salt("pc_mask_feather_type")
                                .selected_text(nome(md.feather_type))
                                .show_ui(ui, |ui| {
                                    for t in [
                                        MaskFeatherType::Inside,
                                        MaskFeatherType::Both,
                                        MaskFeatherType::Outside,
                                    ] {
                                        if ui
                                            .selectable_label(md.feather_type == t, nome(t))
                                            .clicked()
                                        {
                                            md.feather_type = t;
                                            m_changed = true;
                                        }
                                    }
                                });
                        });
                        let mut op_pct = layer.opacity * 100.0;
                        if kf_window::prop_num(
                            ui,
                            tr(lang, "Opacidade (%):"),
                            &mut op_pct,
                            1.0,
                            0,
                            0.0..=100.0,
                        ) {
                            layer.opacity = (op_pct * 0.01).clamp(0.0, 1.0);
                            layers_changed = true;
                        }
                        if kf_window::prop_num(
                            ui,
                            tr(lang, "Expansão:"),
                            &mut layer.expansion,
                            0.5,
                            1,
                            -100.0..=100.0,
                        ) {
                            layers_changed = true;
                        }
                        kf_window::prop_row(ui, tr(lang, "Fechar caminho:"), |ui| {
                            if ui.checkbox(&mut layer.path.closed, "").changed() {
                                layers_changed = true;
                            }
                        });
                        ui.horizontal_wrapped(|ui| {
                            if ui.small_button(tr(lang, "Retângulo")).clicked() {
                                layer.path =
                                    neoveg_engine::mask::MaskPath::rect([0.2, 0.2], [0.8, 0.8]);
                                st.selected_mask_vertex = None;
                                st.mask_box_selected = true;
                                st.mask_rot_deg = 0.0;
                                layers_changed = true;
                            }
                            if ui.small_button(tr(lang, "Elipse")).clicked() {
                                layer.path = neoveg_engine::mask::MaskPath::ellipse(
                                    [0.5, 0.5],
                                    [0.35, 0.30],
                                );
                                st.selected_mask_vertex = None;
                                st.mask_box_selected = true;
                                st.mask_rot_deg = 0.0;
                                layers_changed = true;
                            }
                            if ui.small_button(tr(lang, "Arredondado")).clicked() {
                                layer.path = neoveg_engine::mask::MaskPath::rounded_rect(
                                    [0.2, 0.2],
                                    [0.8, 0.8],
                                    0.08,
                                );
                                st.selected_mask_vertex = None;
                                st.mask_box_selected = true;
                                st.mask_rot_deg = 0.0;
                                layers_changed = true;
                            }
                            if ui.small_button(tr(lang, "Limpar (desenhar)")).clicked() {
                                layer.path =
                                    neoveg_engine::mask::MaskPath::freeform(Vec::new(), true);
                                st.selected_mask_vertex = None;
                                st.mask_box_selected = false;
                                st.mask_rot_deg = 0.0;
                                st.mask_mode = true;
                                st.mask_tool = MaskTool::AddAnchor;
                                layers_changed = true;
                            }
                        });
                    }
                    if layers_changed {
                        md.set_layers_at(local, tol, layers);
                        m_changed = true;
                    }
                    if m_changed {
                        actions.push(PcAction::UpdateMask(md));
                    }
                },
            );
        }
        kf_window::prop_section(
            ui,
            sec("ws"),
            tr(lang, "Área de trabalho"),
            true,
            th,
            |ui| {
                let mut z = st.ws.zoom_pct;
                if kf_window::prop_num(
                    ui,
                    tr(lang, "Zoom (%):"),
                    &mut z,
                    0.5,
                    1,
                    kf_window::WS_MIN_ZOOM..=kf_window::WS_MAX_ZOOM,
                ) {
                    st.ws.zoom_pct = z;
                }
                kf_window::prop_num(
                    ui,
                    tr(lang, "Deslocamento X:"),
                    &mut st.ws.offset.x,
                    1.0,
                    1,
                    -1e5..=1e5,
                );
                kf_window::prop_num(
                    ui,
                    tr(lang, "Deslocamento Y:"),
                    &mut st.ws.offset.y,
                    1.0,
                    1,
                    -1e5..=1e5,
                );
                kf_window::prop_num(
                    ui,
                    tr(lang, "Espaçamento da grade:"),
                    &mut st.ws.grid,
                    1.0,
                    0,
                    1.0..=1024.0,
                );
            },
        );
        out
    }

    /// Área de trabalho com a imagem de origem e o retângulo de
    /// enquadramento. Devolve o quadro-chave editado, se houver.
    #[allow(clippy::too_many_arguments)]
    fn pc_workspace(
        &self,
        ui: &mut egui::Ui,
        size: Vec2,
        ev: &neoveg_engine::model::Event,
        cur: &PanCropKey,
        frame: Vec2,
        src_size: Vec2,
        local: Ticks,
        tol: Ticks,
        st: &mut PanCropUi,
        actions: &mut Vec<PcAction>,
        lang: Language,
    ) -> Option<PanCropKey> {
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        if !st.ws.fitted {
            st.ws.fit(rect, frame);
        }
        let ws = st.ws;
        st.ws.paint_background(&painter, rect, frame, &self.theme);
        // imagem de origem no retângulo de ajuste do quadro
        let fit = if ev.maintain_aspect {
            let k = (frame.x / src_size.x).min(frame.y / src_size.y);
            src_size * k
        } else {
            frame
        };
        let fit_min = (frame - fit) * 0.5;
        if let Some((tex, _)) = &self.dlg.pc_tex {
            let r = Rect::from_min_max(
                ws.to_screen(rect, frame, fit_min),
                ws.to_screen(rect, frame, fit_min + fit),
            );
            painter.image(
                tex.id(),
                r,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        // retângulo de enquadramento
        let g = BoxGeom::from_key(cur, frame);
        let sc = |p: Vec2| ws.to_screen(rect, frame, p);
        let ink = if self.theme.high_contrast {
            self.theme.text_primary
        } else {
            Color32::BLACK
        };
        let stroke_w = if self.theme.high_contrast {
            1.5_f32
        } else {
            1.0_f32
        };
        let thin = Stroke::new(stroke_w, ink);

        // caminho do movimento entre quadros-chave de posição (desenhado sob o retângulo atual)
        if !st.mask_mode && ev.pan_crop.keys.len() >= 2 {
            let path_pts = pan_crop_geom::sample_pan_crop_motion_path(&ev.pan_crop, frame, 24);
            let active_ki = ev.pan_crop.keys.iter().rposition(|k| k.t <= local + tol);
            let (line_col, dot_col) = if self.theme.high_contrast {
                (self.theme.accent, self.theme.text_primary)
            } else {
                (
                    Color32::from_rgba_unmultiplied(40, 125, 220, 210),
                    Color32::from_rgb(70, 165, 255),
                )
            };
            paint_motion_path(
                &painter,
                &path_pts,
                active_ki,
                sc,
                MotionPathStyle {
                    line: line_col,
                    dot: dot_col,
                    active: self.theme.accent,
                    outline: ink,
                },
            );
        }
        let ptr_screen = resp.hover_pos().or_else(|| resp.interact_pointer_pos());
        let ptr = ptr_screen.map(|p| ws.to_frame(rect, frame, p));
        let tol_px = ws.frame_len(13.0);
        let active_hit = if !st.mask_mode && st.tool == PcTool::Normal {
            st.drag
                .map(|d| d.hit)
                .or_else(|| ptr.map(|p| g.hit(p, tol_px)))
        } else {
            None
        };
        let corners: Vec<Pos2> = g.corners().iter().map(|p| sc(*p)).collect();
        dashed_closed(&painter, &corners, thin);
        // destaca a borda sob o ponteiro para feedback claro ao pegar largura/altura
        if let Some(Hit::Handle(h_idx @ (1 | 3 | 5 | 7))) = active_hit {
            let (a, b) = match h_idx {
                1 => (corners[0], corners[1]),
                3 => (corners[1], corners[2]),
                5 => (corners[2], corners[3]),
                _ => (corners[3], corners[0]),
            };
            painter.line_segment([a, b], Stroke::new(2.5_f32, self.theme.accent));
        }
        let r = ws.frame_len(1.0).recip() * g.rotate_radius();
        let ring: Vec<Pos2> = (0..72)
            .map(|i| {
                let a = i as f32 / 72.0 * std::f32::consts::TAU;
                sc(g.center) + vec2(a.cos(), a.sin()) * r
            })
            .collect();
        dashed_closed(&painter, &ring, thin);
        let (fx, fy) = (
            if cur.flip_h { -1.0 } else { 1.0 },
            if cur.flip_v { -1.0 } else { 1.0 },
        );
        let f_pts: Vec<Pos2> = F_SHAPE
            .iter()
            .map(|(x, y)| sc(g.to_frame(vec2(x * fx * g.half.x, y * fy * g.half.y))))
            .collect();
        dashed_closed(&painter, &f_pts, thin);
        painter.circle_stroke(sc(g.center), 4.0, thin);
        let handle_fill = if self.theme.high_contrast {
            self.theme.accent
        } else {
            Color32::WHITE
        };
        for i in 0..8 {
            let is_hot = active_hit == Some(Hit::Handle(i));
            let sz = if is_hot { 12.0 } else { 10.0 };
            let h = Rect::from_center_size(sc(g.handle(i)), vec2(sz, sz));
            painter.rect_filled(
                h,
                0.0,
                if is_hot {
                    self.theme.accent
                } else {
                    handle_fill
                },
            );
            painter.rect_stroke(
                h,
                0.0,
                Stroke::new(if is_hot { 1.5_f32 } else { stroke_w }, ink),
                egui::StrokeKind::Inside,
            );
        }

        // contorno das máscaras Bézier (desenhado quando habilitada ou em modo Máscara)
        if ev.pan_crop_mask_enabled || st.mask_mode {
            let mask_data = ev
                .pan_crop_mask
                .as_deref()
                .cloned()
                .unwrap_or_else(neoveg_engine::mask::BezierMaskData::empty);
            let layers = mask_data.evaluate_layers_at(local);
            let sel_idx = st.selected_mask.min(layers.len().saturating_sub(1));

            // como no VEGAS Pro, a área de trabalho escurece o que a máscara selecionada esconde
            if let Some(active_layer) = layers.get(sel_idx) {
                if ev.pan_crop_mask_enabled && active_layer.path.has_area() {
                    let spoly: Vec<Pos2> = active_layer
                        .path
                        .flatten(16)
                        .iter()
                        .map(|p| sc(vec2(p[0] * frame.x, p[1] * frame.y)))
                        .collect();
                    let fr = Rect::from_two_pos(sc(Vec2::ZERO), sc(frame)).intersect(rect);
                    let shade = Color32::from_black_alpha(130);
                    let mut y = fr.top();
                    while y < fr.bottom() {
                        let y1 = (y + MASK_SHADE_ROW).min(fr.bottom());
                        let mid = (y + y1) * 0.5;
                        for (xa, xb) in
                            scanline_spans(&spoly, mid, fr.left(), fr.right(), active_layer.invert)
                        {
                            painter.rect_filled(
                                Rect::from_min_max(pos2(xa, y), pos2(xb, y1)),
                                0.0,
                                shade,
                            );
                        }
                        y = y1;
                    }
                }
            }

            // caminho do movimento da máscara selecionada entre quadros-chave
            if st.mask_mode && mask_data.keyframes.len() >= 2 {
                let m_pts = pan_crop_geom::sample_mask_motion_path(&mask_data, sel_idx, frame, 24);
                let active_mki = mask_data.active_key_index(local, tol);
                let m_line = if self.theme.high_contrast {
                    self.theme.accent
                } else {
                    Color32::from_rgba_unmultiplied(235, 165, 30, 200)
                };
                paint_motion_path(
                    &painter,
                    &m_pts,
                    active_mki,
                    sc,
                    MotionPathStyle {
                        line: m_line,
                        dot: Color32::from_rgb(255, 205, 70),
                        active: self.theme.accent,
                        outline: ink,
                    },
                );
            }

            let mcol_active = if self.theme.high_contrast {
                self.theme.accent
            } else {
                Color32::from_rgb(240, 175, 40)
            };
            let mcol_inactive = if self.theme.high_contrast {
                self.theme.text_muted
            } else {
                Color32::from_rgba_unmultiplied(200, 155, 55, 150)
            };
            for (mi, layer) in layers.iter().enumerate() {
                let poly = layer.path.flatten(16);
                if poly.len() < 2 {
                    continue;
                }
                let pts: Vec<Pos2> = poly
                    .iter()
                    .map(|p| sc(vec2(p[0] * frame.x, p[1] * frame.y)))
                    .collect();
                let is_active_mask = mi == sel_idx;
                let col = if is_active_mask {
                    mcol_active
                } else {
                    mcol_inactive
                };
                let w = if is_active_mask { 1.8_f32 } else { 1.2_f32 };
                if layer.path.closed {
                    dashed_closed(&painter, &pts, Stroke::new(w, col));
                } else {
                    painter.extend(Shape::dashed_line(&pts, Stroke::new(w, col), 4.0, 3.0));
                }
            }

            if st.mask_mode {
                if let Some(sel_layer) = layers.get(sel_idx) {
                    let mpath = &sel_layer.path;
                    // caixa de 8 alças e círculo de rotação da máscara selecionada
                    let show_box = mpath.closed
                        && mpath.vertices.len() >= 2
                        && (st.mask_box_selected
                            || matches!(
                                st.drag_mask,
                                Some(MaskDrag::BoxResize { .. } | MaskDrag::BoxRotate { .. })
                            ));
                    if show_box {
                        if let Some(mb) = pan_crop_geom::mask_box_geom(mpath, frame) {
                            let box_stroke = Stroke::new(
                                stroke_w,
                                if self.theme.high_contrast {
                                    self.theme.accent
                                } else {
                                    Color32::from_rgb(205, 130, 15)
                                },
                            );
                            let mb_corners: Vec<Pos2> =
                                mb.corners().iter().map(|p| sc(*p)).collect();
                            dashed_closed(&painter, &mb_corners, box_stroke);
                            let mr = ws.frame_len(1.0).recip() * mb.rotate_radius();
                            let mring: Vec<Pos2> = (0..64)
                                .map(|i| {
                                    let a = i as f32 / 64.0 * std::f32::consts::TAU;
                                    sc(mb.center) + vec2(a.cos(), a.sin()) * mr
                                })
                                .collect();
                            dashed_closed(&painter, &mring, box_stroke);
                            painter.circle_stroke(sc(mb.center), 3.5, box_stroke);

                            let mb_hot = match &st.drag_mask {
                                Some(MaskDrag::BoxResize { handle, .. }) => {
                                    Some(Hit::Handle(*handle))
                                }
                                Some(MaskDrag::BoxRotate { .. }) => Some(Hit::Rotate),
                                None if st.mask_tool == MaskTool::Normal => {
                                    ptr.and_then(|p| pan_crop_geom::hit_mask_box(&mb, p, tol_px))
                                }
                                _ => None,
                            };
                            for hi in 0..8 {
                                let is_hot = mb_hot == Some(Hit::Handle(hi));
                                let sz = if is_hot { 10.0 } else { 8.0 };
                                let hr = Rect::from_center_size(sc(mb.handle(hi)), vec2(sz, sz));
                                painter.rect_filled(
                                    hr,
                                    0.0,
                                    if is_hot {
                                        self.theme.accent
                                    } else {
                                        handle_fill
                                    },
                                );
                                painter.rect_stroke(
                                    hr,
                                    0.0,
                                    Stroke::new(if is_hot { 1.5_f32 } else { stroke_w }, ink),
                                    egui::StrokeKind::Inside,
                                );
                            }
                        }
                    }

                    let vcol = Color32::from_rgb(255, 200, 60);
                    let tan_col = Color32::from_rgb(70, 195, 255);
                    for (vi, v) in mpath.vertices.iter().enumerate() {
                        let vp = sc(vec2(v.point[0] * frame.x, v.point[1] * frame.y));
                        let is_sel = st.selected_mask_vertex == Some(vi);
                        // desenha alças tangentes Bézier quando não nulas ou vértice selecionado
                        for h in [v.handle_in, v.handle_out] {
                            if h[0].abs() > 1e-4 || h[1].abs() > 1e-4 {
                                let hp = sc(vec2(
                                    (v.point[0] + h[0]) * frame.x,
                                    (v.point[1] + h[1]) * frame.y,
                                ));
                                painter.line_segment([vp, hp], Stroke::new(1.2_f32, tan_col));
                                painter.circle_filled(hp, if is_sel { 4.5 } else { 3.5 }, tan_col);
                                painter.circle_stroke(hp, if is_sel { 4.5 } else { 3.5 }, thin);
                            }
                        }
                        // como no VEGAS Pro: âncoras vazadas, a selecionada preenchida
                        let vsz = if is_sel { 9.0 } else { 7.0 };
                        let vr = Rect::from_center_size(vp, vec2(vsz, vsz));
                        if is_sel {
                            let sel = if self.theme.high_contrast {
                                self.theme.accent
                            } else {
                                vcol
                            };
                            painter.rect_filled(vr, 0.0, sel);
                            painter.rect_stroke(vr, 0.0, thin, egui::StrokeKind::Inside);
                        } else {
                            painter.rect_filled(vr, 0.0, Color32::from_black_alpha(120));
                            painter.rect_stroke(
                                vr,
                                0.0,
                                Stroke::new(1.0_f32, Color32::WHITE),
                                egui::StrokeKind::Inside,
                            );
                        }
                    }
                }
            }
        }

        // barra flutuante de zoom (sempre visível em Posição e Máscara)
        let zoom_bar_rect = kf_window::workspace_zoom_bar(
            ui,
            ui.id().with("pc_zoom_bar"),
            rect,
            frame,
            &mut st.ws,
            &self.theme,
            lang,
        );
        let over_zoom_bar = ptr_screen.is_some_and(|p| zoom_bar_rect.contains(p));

        // roda = zoom da área; pinça/+/- = zoom; botão do meio = deslocar (em Posição E Máscara)
        kf_window::handle_workspace_wheel_and_zoom(ui, &resp, rect, frame, &mut st.ws);

        if !over_zoom_bar
            && kf_window::workspace_hand(
                ui,
                &resp,
                &mut st.ws,
                st.tool == PcTool::Hand,
                &self.theme,
                self.prefs.custom_cursors,
            )
        {
            return None;
        }

        if st.tool == PcTool::Zoom && !over_zoom_bar {
            if resp.hovered() {
                let cur = if ui.input(|i| i.modifiers.shift || i.modifiers.alt) {
                    crate::cursors::NeovegCursor::ZoomOut
                } else {
                    crate::cursors::NeovegCursor::ZoomIn
                };
                crate::cursors::render_cursor(
                    ui.ctx(),
                    cur,
                    &self.theme,
                    self.prefs.custom_cursors,
                );
            }
            if let Some(hp) = resp.interact_pointer_pos() {
                let zoom_out = ui.input(|i| i.modifiers.shift || i.modifiers.alt);
                if resp.clicked() {
                    st.ws
                        .zoom_at(rect, frame, hp, if zoom_out { 0.8 } else { 1.25 });
                } else if resp.secondary_clicked() {
                    st.ws.zoom_at(rect, frame, hp, 0.8);
                }
            }
            return None;
        }

        if st.mask_mode {
            let mut md = ev
                .pan_crop_mask
                .as_deref()
                .cloned()
                .unwrap_or_else(neoveg_engine::mask::BezierMaskData::empty);
            let mut layers = md.evaluate_layers_at(local);
            if layers.is_empty() {
                layers.push(neoveg_engine::mask::MaskLayer::empty());
            }
            let mut sel_idx = st.selected_mask.min(layers.len().saturating_sub(1));
            st.selected_mask = sel_idx;
            let mut mpath = layers
                .get(sel_idx)
                .map(|l| l.path.clone())
                .unwrap_or_else(neoveg_engine::mask::MaskPath::empty);
            let fw = frame.x.max(1.0);
            let fh = frame.y.max(1.0);
            let v_tol = ws.frame_len(11.5);
            let h_tol = ws.frame_len(9.5);
            let (shift, alt, ctrl) = ui.input(|i| {
                (
                    i.modifiers.shift,
                    i.modifiers.alt,
                    i.modifiers.ctrl || i.modifiers.command,
                )
            });

            // detecta alça tangente sob o ponteiro
            let hit_handle = ptr.and_then(|p| {
                for (i, v) in mpath.vertices.iter().enumerate() {
                    for (is_out, h) in [(false, v.handle_in), (true, v.handle_out)] {
                        if h[0].abs() <= 1e-4 && h[1].abs() <= 1e-4 {
                            continue;
                        }
                        let hp = vec2((v.point[0] + h[0]) * fw, (v.point[1] + h[1]) * fh);
                        if (hp - p).length() <= h_tol {
                            return Some((i, is_out));
                        }
                    }
                }
                None
            });
            // detecta vértice mais próximo sob o ponteiro
            let hit_v = ptr.and_then(|p| {
                mpath
                    .vertices
                    .iter()
                    .enumerate()
                    .filter_map(|(i, v)| {
                        let vp = vec2(v.point[0] * fw, v.point[1] * fh);
                        let d = (vp - p).length();
                        (d <= v_tol).then_some((i, d))
                    })
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(i, _)| i)
            });
            let ptr_norm = ptr.map(|p| [(p.x / fw).clamp(-1.0, 2.0), (p.y / fh).clamp(-1.0, 2.0)]);
            let outline_tol_x = ws.frame_len(8.0) / fw;
            let outline_tol_y = ws.frame_len(8.0) / fh;
            let mask_hits = |path: &neoveg_engine::mask::MaskPath, pn: [f32; 2]| -> bool {
                (path.closed && path.contains_point(pn))
                    || path.hit_outline(pn, outline_tol_x, outline_tol_y)
            };
            let hit_any_mask = ptr_norm.and_then(|pn| {
                if mask_hits(&mpath, pn) {
                    return Some(sel_idx);
                }
                layers
                    .iter()
                    .enumerate()
                    .find(|(mi, l)| *mi != sel_idx && mask_hits(&l.path, pn))
                    .map(|(mi, _)| mi)
            });
            let inside_mask = ptr_norm.is_some_and(|pn| mpath.contains_point(pn));
            let mask_box = pan_crop_geom::mask_box_geom(&mpath, frame);
            let hit_box =
                if st.mask_box_selected && mpath.closed && st.mask_tool == MaskTool::Normal {
                    mask_box.and_then(|mb| {
                        ptr.and_then(|p| pan_crop_geom::hit_mask_box(&mb, p, tol_px))
                    })
                } else {
                    None
                };

            let handle_cursor = |hi: usize| match hi {
                1 | 5 => crate::cursors::NeovegCursor::System(CursorIcon::ResizeVertical),
                3 | 7 => crate::cursors::NeovegCursor::System(CursorIcon::ResizeHorizontal),
                0 | 4 => crate::cursors::NeovegCursor::System(CursorIcon::ResizeNwSe),
                _ => crate::cursors::NeovegCursor::System(CursorIcon::ResizeNeSw),
            };
            if (resp.hovered() && !over_zoom_bar) || st.drag_mask.is_some() {
                let cur = match (&st.drag_mask, st.mask_tool) {
                    (Some(MaskDrag::Whole { .. }), _) => crate::cursors::NeovegCursor::Move,
                    (Some(MaskDrag::BoxResize { handle, .. }), _) => handle_cursor(*handle),
                    (Some(MaskDrag::BoxRotate { .. }), _) => crate::cursors::NeovegCursor::Rotate,
                    (Some(_), _) => crate::cursors::NeovegCursor::MaskVertex,
                    (None, MaskTool::AddAnchor) => crate::cursors::NeovegCursor::MaskPenAdd,
                    (None, MaskTool::DelAnchor) => crate::cursors::NeovegCursor::MaskPenDel,
                    (None, MaskTool::SplitTangent) => crate::cursors::NeovegCursor::MaskVertex,
                    (None, MaskTool::Rect | MaskTool::Oval) => {
                        crate::cursors::NeovegCursor::System(egui::CursorIcon::Crosshair)
                    }
                    (None, MaskTool::Normal) => {
                        if hit_handle.is_some() {
                            crate::cursors::NeovegCursor::MaskVertex
                        } else if hit_v.is_some() && shift {
                            crate::cursors::NeovegCursor::MaskPenDel
                        } else if hit_v.is_some() {
                            crate::cursors::NeovegCursor::MaskVertex
                        } else if let Some(Hit::Handle(hi)) = hit_box {
                            handle_cursor(hi)
                        } else if hit_box == Some(Hit::Rotate) {
                            crate::cursors::NeovegCursor::Rotate
                        } else if inside_mask || hit_any_mask.is_some() {
                            crate::cursors::NeovegCursor::Move
                        } else if !mpath.closed || mpath.vertices.is_empty() {
                            crate::cursors::NeovegCursor::MaskPenAdd
                        } else {
                            crate::cursors::NeovegCursor::System(CursorIcon::Default)
                        }
                    }
                };
                crate::cursors::render_cursor(
                    ui.ctx(),
                    cur,
                    &self.theme,
                    self.prefs.custom_cursors,
                );
            }

            let mut layers_dirty = false;
            let mut md_dirty = false;
            // tecla Delete/Backspace remove vértice selecionado (se > 3 vértices)
            if !ui.ctx().wants_keyboard_input()
                && ui.input(|i| {
                    i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace)
                })
            {
                if let Some(vi) = st.selected_mask_vertex {
                    if vi < mpath.vertices.len() && mpath.vertices.len() > 3 {
                        mpath.vertices.remove(vi);
                        st.selected_mask_vertex = None;
                        layers_dirty = true;
                    }
                }
            }

            if !over_zoom_bar {
                if resp.drag_started_by(egui::PointerButton::Primary) {
                    if let (Some(p), Some(pn)) = (ptr, ptr_norm) {
                        match st.mask_tool {
                            MaskTool::Normal => {
                                if let Some((vi, is_out)) = hit_handle {
                                    st.selected_mask_vertex = Some(vi);
                                    st.drag_mask = Some(if is_out {
                                        MaskDrag::HandleOut(vi)
                                    } else {
                                        MaskDrag::HandleIn(vi)
                                    });
                                } else if let Some(vi) = hit_v {
                                    st.selected_mask_vertex = Some(vi);
                                    st.drag_mask = Some(MaskDrag::Vertex(vi));
                                } else if let (Some(Hit::Handle(hi)), Some(mb)) =
                                    (hit_box, mask_box)
                                {
                                    st.drag_mask = Some(MaskDrag::BoxResize {
                                        handle: hi,
                                        start_box: mb,
                                        start_path: mpath.clone(),
                                    });
                                } else if let (Some(Hit::Rotate), Some(mb)) = (hit_box, mask_box) {
                                    st.drag_mask = Some(MaskDrag::BoxRotate {
                                        center_px: mb.center,
                                        start_ptr: p,
                                        start_path: mpath.clone(),
                                    });
                                } else if let Some(mi) = hit_any_mask {
                                    let is_closed = layers.get(mi).is_some_and(|l| l.path.closed);
                                    if is_closed {
                                        if ctrl {
                                            if let Some(dup_i) =
                                                md.duplicate_mask(mi, local, [0.0, 0.0])
                                            {
                                                layers = md.evaluate_layers_at(local);
                                                sel_idx = dup_i.min(layers.len().saturating_sub(1));
                                                st.selected_mask = sel_idx;
                                                mpath = layers
                                                    .get(sel_idx)
                                                    .map(|l| l.path.clone())
                                                    .unwrap_or_else(
                                                        neoveg_engine::mask::MaskPath::empty,
                                                    );
                                                md_dirty = true;
                                            }
                                        } else {
                                            sel_idx = mi;
                                            st.selected_mask = mi;
                                            mpath = layers
                                                .get(sel_idx)
                                                .map(|l| l.path.clone())
                                                .unwrap_or_else(
                                                    neoveg_engine::mask::MaskPath::empty,
                                                );
                                        }
                                        st.selected_mask_vertex = None;
                                        st.mask_box_selected = true;
                                        st.mask_rot_deg = 0.0;
                                        st.drag_mask = Some(MaskDrag::Whole {
                                            start_ptr: p,
                                            start_path: mpath.clone(),
                                        });
                                    }
                                }
                            }
                            MaskTool::AddAnchor => {
                                if mpath.close_on_first(hit_v) {
                                    st.mask_box_selected = true;
                                    layers_dirty = true;
                                } else if let Some(vi) = hit_v {
                                    st.selected_mask_vertex = Some(vi);
                                    st.drag_mask = Some(MaskDrag::Vertex(vi));
                                } else {
                                    let idx = mpath.add_anchor(pn);
                                    st.selected_mask_vertex = Some(idx);
                                    st.drag_mask = Some(MaskDrag::NewAnchorTangents(idx));
                                    layers_dirty = true;
                                }
                            }
                            MaskTool::SplitTangent => {
                                if let Some((vi, is_out)) = hit_handle {
                                    st.selected_mask_vertex = Some(vi);
                                    st.drag_mask = Some(if is_out {
                                        MaskDrag::HandleOut(vi)
                                    } else {
                                        MaskDrag::HandleIn(vi)
                                    });
                                }
                            }
                            MaskTool::Rect | MaskTool::Oval => {
                                // o egui só declara o arraste depois de alguns pixels:
                                // a forma começa onde o botão foi apertado
                                let start = ui
                                    .input(|i| i.pointer.press_origin())
                                    .map_or(p, |o| ws.to_frame(rect, frame, o));
                                let add_new = mpath.has_area()
                                    && md.mask_count() < neoveg_engine::mask::MAX_MASKS_PER_EVENT;
                                st.selected_mask_vertex = None;
                                st.mask_box_selected = false;
                                st.drag_mask = Some(MaskDrag::NewShape {
                                    start,
                                    oval: st.mask_tool == MaskTool::Oval,
                                    add_new,
                                });
                            }
                            MaskTool::DelAnchor => {}
                        }
                    }
                }

                if resp.dragged_by(egui::PointerButton::Primary) {
                    if let (Some(drag), Some(p)) = (st.drag_mask.clone(), ptr) {
                        let p = if st.snap && st.ws.grid.is_finite() && st.ws.grid >= 1.0 {
                            let gs = st.ws.grid;
                            vec2((p.x / gs).round() * gs, (p.y / gs).round() * gs)
                        } else {
                            p
                        };
                        let pn = [(p.x / fw).clamp(-1.0, 2.0), (p.y / fh).clamp(-1.0, 2.0)];
                        match drag {
                            MaskDrag::Vertex(vi) => {
                                if let Some(v) = mpath.vertices.get_mut(vi) {
                                    v.point = pn;
                                    layers_dirty = true;
                                }
                            }
                            MaskDrag::HandleIn(vi) => {
                                if let Some(v) = mpath.vertices.get_mut(vi) {
                                    let dx = (pn[0] - v.point[0]).clamp(-1.5, 1.5);
                                    let dy = (pn[1] - v.point[1]).clamp(-1.5, 1.5);
                                    v.handle_in = [dx, dy];
                                    if !alt && st.mask_tool != MaskTool::SplitTangent {
                                        v.handle_out = [-dx, -dy];
                                    }
                                    layers_dirty = true;
                                }
                            }
                            MaskDrag::HandleOut(vi) => {
                                if let Some(v) = mpath.vertices.get_mut(vi) {
                                    let dx = (pn[0] - v.point[0]).clamp(-1.5, 1.5);
                                    let dy = (pn[1] - v.point[1]).clamp(-1.5, 1.5);
                                    v.handle_out = [dx, dy];
                                    if !alt && st.mask_tool != MaskTool::SplitTangent {
                                        v.handle_in = [-dx, -dy];
                                    }
                                    layers_dirty = true;
                                }
                            }
                            MaskDrag::NewAnchorTangents(vi) => {
                                if let Some(v) = mpath.vertices.get_mut(vi) {
                                    let dx = (pn[0] - v.point[0]).clamp(-1.5, 1.5);
                                    let dy = (pn[1] - v.point[1]).clamp(-1.5, 1.5);
                                    v.handle_out = [dx, dy];
                                    v.handle_in = [-dx, -dy];
                                    layers_dirty = true;
                                }
                            }
                            MaskDrag::NewShape {
                                start,
                                oval,
                                add_new,
                            } => {
                                if let Some(path) = mask_shape_from_drag(
                                    oval,
                                    start,
                                    p,
                                    vec2(fw, fh),
                                    shift,
                                    ctrl,
                                    alt,
                                ) {
                                    if add_new
                                        && md.mask_count()
                                            < neoveg_engine::mask::MAX_MASKS_PER_EVENT
                                    {
                                        let ni = md.add_mask(
                                            neoveg_engine::mask::MaskLayer::from_path(path.clone()),
                                        );
                                        layers = md.evaluate_layers_at(local);
                                        sel_idx = ni;
                                        st.selected_mask = sel_idx;
                                        st.drag_mask = Some(MaskDrag::NewShape {
                                            start,
                                            oval,
                                            add_new: false,
                                        });
                                    }
                                    mpath = path;
                                    st.mask_box_selected = true;
                                    st.mask_rot_deg = 0.0;
                                    layers_dirty = true;
                                }
                            }
                            MaskDrag::Whole {
                                start_ptr,
                                start_path,
                            } => {
                                let mut delta = p - start_ptr;
                                match st.move_mode {
                                    MoveMode::Free => {}
                                    MoveMode::XOnly => delta.y = 0.0,
                                    MoveMode::YOnly => delta.x = 0.0,
                                }
                                let mut moved = start_path;
                                moved.translate(delta.x / fw, delta.y / fh);
                                mpath = moved;
                                layers_dirty = true;
                            }
                            MaskDrag::BoxResize {
                                handle,
                                start_box,
                                start_path,
                            } => {
                                let (eff_lock, eff_center) = pan_crop_geom::effective_resize_flags(
                                    st.lock_aspect,
                                    st.about_center,
                                    ctrl,
                                    alt,
                                );
                                let new_box = start_box.resize(handle, p, eff_lock, eff_center);
                                mpath = pan_crop_geom::apply_box_resize_to_mask(
                                    &start_path,
                                    start_box,
                                    new_box,
                                    frame,
                                );
                                layers_dirty = true;
                            }
                            MaskDrag::BoxRotate {
                                center_px,
                                start_ptr,
                                start_path,
                            } => {
                                let a0 = start_ptr - center_px;
                                let a1 = p - center_px;
                                if a0.length() >= 1e-3 && a1.length() >= 1e-3 {
                                    let delta = (a1.y.atan2(a1.x) - a0.y.atan2(a0.x)).to_degrees();
                                    if delta.is_finite() {
                                        let mut rotated = start_path;
                                        rotated.rotate_in_frame(
                                            [center_px.x / fw, center_px.y / fh],
                                            delta,
                                            fw,
                                            fh,
                                        );
                                        st.mask_rot_deg = (delta + 180.0).rem_euclid(360.0) - 180.0;
                                        mpath = rotated;
                                        layers_dirty = true;
                                    }
                                }
                            }
                        }
                    }
                }
                if resp.drag_stopped() {
                    st.drag_mask = None;
                }

                if resp.double_clicked() {
                    if st.mask_tool == MaskTool::SplitTangent {
                        if let Some(vi) = hit_v {
                            mpath.toggle_vertex_tangent(vi);
                            st.selected_mask_vertex = Some(vi);
                            layers_dirty = true;
                        }
                    } else if let Some(mi) = hit_any_mask.or_else(|| hit_v.map(|_| sel_idx)) {
                        // Duplo clique na máscara: seleciona a máscara e abre suas propriedades
                        sel_idx = mi;
                        open_mask_properties(st, mi);
                        st.mask_rot_deg = 0.0;
                    }
                } else if resp.clicked() {
                    match st.mask_tool {
                        MaskTool::DelAnchor => {
                            if let Some(vi) = hit_v.filter(|_| mpath.vertices.len() > 3) {
                                mpath.vertices.remove(vi);
                                st.selected_mask_vertex = None;
                                layers_dirty = true;
                            }
                        }
                        MaskTool::SplitTangent => {
                            if let Some(vi) = hit_v {
                                mpath.toggle_vertex_tangent(vi);
                                st.selected_mask_vertex = Some(vi);
                                layers_dirty = true;
                            }
                        }
                        MaskTool::Rect | MaskTool::Oval => {}
                        MaskTool::AddAnchor => {
                            if mpath.close_on_first(hit_v) {
                                st.mask_box_selected = true;
                                layers_dirty = true;
                            } else if let Some(pn) = ptr_norm {
                                if hit_v.is_none() {
                                    let idx = mpath.add_anchor(pn);
                                    st.selected_mask_vertex = Some(idx);
                                    layers_dirty = true;
                                } else {
                                    st.selected_mask_vertex = hit_v;
                                }
                            }
                        }
                        MaskTool::Normal => {
                            if mpath.close_on_first(hit_v) {
                                st.mask_box_selected = true;
                                layers_dirty = true;
                            } else if let Some(vi) = hit_v {
                                if shift && mpath.vertices.len() > 3 {
                                    mpath.vertices.remove(vi);
                                    st.selected_mask_vertex = None;
                                    layers_dirty = true;
                                } else {
                                    st.selected_mask_vertex = Some(vi);
                                    if mpath.closed {
                                        st.mask_box_selected = true;
                                    }
                                }
                            } else if hit_box.is_some() {
                                // clique simples sobre alça/círculo mantém a caixa selecionada
                            } else if let Some(mi) = hit_any_mask {
                                sel_idx = mi;
                                st.selected_mask = mi;
                                st.selected_mask_vertex = None;
                                st.mask_box_selected =
                                    layers.get(mi).is_some_and(|l| l.path.closed);
                                st.mask_rot_deg = 0.0;
                            } else if !mpath.closed || mpath.vertices.is_empty() {
                                if let Some(pn) = ptr_norm {
                                    let idx = mpath.add_anchor(pn);
                                    st.selected_mask_vertex = Some(idx);
                                    layers_dirty = true;
                                }
                            } else {
                                st.mask_box_selected = false;
                                st.selected_mask_vertex = None;
                            }
                        }
                    }
                }
            }

            if resp.secondary_clicked() {
                if let Some(mi) = hit_any_mask.filter(|&mi| mi != sel_idx) {
                    sel_idx = mi;
                    st.selected_mask = mi;
                    mpath = layers
                        .get(sel_idx)
                        .map(|l| l.path.clone())
                        .unwrap_or_else(neoveg_engine::mask::MaskPath::empty);
                    st.selected_mask_vertex = None;
                    st.mask_box_selected = mpath.closed;
                    st.mask_rot_deg = 0.0;
                }
                st.mask_menu_vertex = hit_v;
                st.mask_menu_pos = ptr_norm;
            }
            resp.context_menu(|ui| {
                if let Some(vi) = st.mask_menu_vertex {
                    if ui
                        .button(tr(lang, "Alternar tangente suave/canto"))
                        .clicked()
                    {
                        mpath.toggle_vertex_tangent(vi);
                        st.selected_mask_vertex = Some(vi);
                        layers_dirty = true;
                        ui.close_menu();
                    }
                    if ui
                        .add_enabled(
                            mpath.vertices.len() > 3,
                            egui::Button::new(tr(lang, "Excluir âncora")),
                        )
                        .clicked()
                    {
                        mpath.vertices.remove(vi);
                        st.selected_mask_vertex = None;
                        layers_dirty = true;
                        ui.close_menu();
                    }
                    ui.separator();
                } else if let Some(pn) = st.mask_menu_pos {
                    if ui.button(tr(lang, "Adicionar âncora aqui")).clicked() {
                        let idx = mpath.add_anchor(pn);
                        st.selected_mask_vertex = Some(idx);
                        layers_dirty = true;
                        ui.close_menu();
                    }
                    ui.separator();
                }
                let has_pts = mpath.vertices.len() >= 2;
                if ui
                    .add_enabled(has_pts, egui::Button::new(tr(lang, "Inverter máscara")))
                    .clicked()
                {
                    if let Some(l) = layers.get_mut(sel_idx) {
                        l.invert = !l.invert;
                        layers_dirty = true;
                    }
                    ui.close_menu();
                }
                if ui
                    .add_enabled(
                        has_pts,
                        egui::Button::new(tr(lang, "Inverter na horizontal")),
                    )
                    .clicked()
                {
                    mpath.flip_horizontal();
                    layers_dirty = true;
                    ui.close_menu();
                }
                if ui
                    .add_enabled(has_pts, egui::Button::new(tr(lang, "Inverter na vertical")))
                    .clicked()
                {
                    mpath.flip_vertical();
                    layers_dirty = true;
                    ui.close_menu();
                }
                let can_add = md.mask_count() < neoveg_engine::mask::MAX_MASKS_PER_EVENT;
                if ui
                    .add_enabled(
                        has_pts && can_add,
                        egui::Button::new(tr(lang, "Duplicar máscara")),
                    )
                    .clicked()
                {
                    if let Some(ni) = md.duplicate_mask(sel_idx, local, [0.03, 0.03]) {
                        st.selected_mask = ni;
                        st.selected_mask_vertex = None;
                        st.mask_box_selected = true;
                        st.mask_rot_deg = 0.0;
                        md_dirty = true;
                    }
                    ui.close_menu();
                }
                if ui
                    .add_enabled(can_add, egui::Button::new(tr(lang, "Nova máscara")))
                    .clicked()
                {
                    let ni = md.add_mask(neoveg_engine::mask::MaskLayer::empty());
                    st.selected_mask = ni;
                    st.selected_mask_vertex = None;
                    st.mask_box_selected = false;
                    st.mask_rot_deg = 0.0;
                    st.mask_tool = MaskTool::AddAnchor;
                    md_dirty = true;
                    ui.close_menu();
                }
                if ui
                    .add_enabled(
                        has_pts || md.mask_count() > 1,
                        egui::Button::new(tr(lang, "Excluir máscara")),
                    )
                    .clicked()
                {
                    let next = md.remove_mask(sel_idx);
                    st.selected_mask = next;
                    st.selected_mask_vertex = None;
                    st.mask_box_selected = false;
                    st.mask_rot_deg = 0.0;
                    md_dirty = true;
                    ui.close_menu();
                }
                ui.separator();
                if ui.button(tr(lang, "Retângulo")).clicked() {
                    mpath = neoveg_engine::mask::MaskPath::rect([0.2, 0.2], [0.8, 0.8]);
                    st.selected_mask_vertex = None;
                    st.mask_box_selected = true;
                    st.mask_rot_deg = 0.0;
                    layers_dirty = true;
                    ui.close_menu();
                }
                if ui.button(tr(lang, "Elipse")).clicked() {
                    mpath = neoveg_engine::mask::MaskPath::ellipse([0.5, 0.5], [0.35, 0.30]);
                    st.selected_mask_vertex = None;
                    st.mask_box_selected = true;
                    st.mask_rot_deg = 0.0;
                    layers_dirty = true;
                    ui.close_menu();
                }
                if ui.button(tr(lang, "Arredondado")).clicked() {
                    mpath =
                        neoveg_engine::mask::MaskPath::rounded_rect([0.2, 0.2], [0.8, 0.8], 0.08);
                    st.selected_mask_vertex = None;
                    st.mask_box_selected = true;
                    st.mask_rot_deg = 0.0;
                    layers_dirty = true;
                    ui.close_menu();
                }
                ui.separator();
                if ui
                    .button(tr(lang, "Ajustar a área de trabalho ao quadro"))
                    .clicked()
                {
                    st.ws.fit(rect, frame);
                    ui.close_menu();
                }
            });

            // barrinha flutuante sob a máscara fechada selecionada, como no VEGAS Pro:
            // positiva/negativa, tipo de suavização e quantidade
            if mpath.has_area() && st.drag_mask.is_none() {
                if let Some(active_layer) = layers.get_mut(sel_idx) {
                    let pts: Vec<Pos2> = mpath
                        .flatten(8)
                        .iter()
                        .map(|q| ws.to_screen(rect, frame, vec2(q[0] * fw, q[1] * fh)))
                        .collect();
                    let bar = mask_bar_rect(Rect::from_points(&pts), rect);
                    ui.scope_builder(egui::UiBuilder::new().max_rect(bar), |ui| {
                        egui::Frame::popup(ui.style())
                            .inner_margin(3.0)
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing = vec2(2.0, 3.0);
                                ui.horizontal(|ui| {
                                    for (neg, icon, tip) in [
                                        (false, Icon::MaskPositive, "Máscara positiva"),
                                        (true, Icon::MaskNegative, "Máscara negativa"),
                                    ] {
                                        if icons::icon_button(
                                            ui,
                                            icon,
                                            None,
                                            active_layer.invert == neg,
                                            true,
                                            &self.theme,
                                        )
                                        .on_hover_text(tr(lang, tip))
                                        .clicked()
                                            && active_layer.invert != neg
                                        {
                                            active_layer.invert = neg;
                                            layers_dirty = true;
                                        }
                                    }
                                    ui.add_space(8.0);
                                    for (ft, icon, tip) in [
                                        (
                                            MaskFeatherType::Inside,
                                            Icon::FeatherInside,
                                            "Suavizar dentro",
                                        ),
                                        (
                                            MaskFeatherType::Both,
                                            Icon::FeatherBoth,
                                            "Suavizar nos dois lados",
                                        ),
                                        (
                                            MaskFeatherType::Outside,
                                            Icon::FeatherOutside,
                                            "Suavizar fora",
                                        ),
                                    ] {
                                        if icons::icon_button(
                                            ui,
                                            icon,
                                            None,
                                            md.feather_type == ft,
                                            true,
                                            &self.theme,
                                        )
                                        .on_hover_text(tr(lang, tip))
                                        .clicked()
                                            && md.feather_type != ft
                                        {
                                            md.feather_type = ft;
                                            md_dirty = true;
                                        }
                                    }
                                });
                                ui.spacing_mut().slider_width = MASK_BAR_SIZE.x - 12.0;
                                let mut fv = active_layer.feather;
                                if ui
                                    .add(egui::Slider::new(&mut fv, 0.0..=100.0).show_value(false))
                                    .on_hover_text(tr(lang, "Suavização da máscara"))
                                    .changed()
                                {
                                    active_layer.feather = fv;
                                    layers_dirty = true;
                                }
                            });
                    });
                }
            }

            if layers_dirty {
                if let Some(layer) = layers.get_mut(sel_idx) {
                    layer.path = mpath;
                }
                md.set_layers_at(local, tol, layers);
                actions.push(PcAction::UpdateMask(md));
            } else if md_dirty {
                actions.push(PcAction::UpdateMask(md));
            }
            return None;
        }

        if let (Some(p), PcTool::Normal) = (ptr, st.tool) {
            let cur = match st.drag.map(|d| d.hit).unwrap_or_else(|| g.hit(p, tol_px)) {
                Hit::Inside => match st.move_mode {
                    MoveMode::Free => crate::cursors::NeovegCursor::Move,
                    MoveMode::XOnly => crate::cursors::NeovegCursor::MoveX,
                    MoveMode::YOnly => crate::cursors::NeovegCursor::MoveY,
                },
                Hit::Handle(1 | 5) => {
                    crate::cursors::NeovegCursor::System(CursorIcon::ResizeVertical)
                }
                Hit::Handle(3 | 7) => {
                    crate::cursors::NeovegCursor::System(CursorIcon::ResizeHorizontal)
                }
                Hit::Handle(0 | 4) => crate::cursors::NeovegCursor::System(CursorIcon::ResizeNwSe),
                Hit::Handle(_) => crate::cursors::NeovegCursor::System(CursorIcon::ResizeNeSw),
                Hit::Rotate => crate::cursors::NeovegCursor::Rotate,
            };
            if (resp.hovered() && !over_zoom_bar) || st.drag.is_some() {
                crate::cursors::render_cursor(
                    ui.ctx(),
                    cur,
                    &self.theme,
                    self.prefs.custom_cursors,
                );
            }
        }
        let mut out = None;
        if !over_zoom_bar {
            if resp.drag_started_by(egui::PointerButton::Primary) {
                if let Some(p) = resp
                    .interact_pointer_pos()
                    .map(|p| ws.to_frame(rect, frame, p))
                {
                    st.drag = Some(PcDrag {
                        hit: g.hit(p, tol_px),
                        start: g,
                        start_ptr: p,
                    });
                }
            }
            if let (Some(d), true) = (st.drag, resp.dragged_by(egui::PointerButton::Primary)) {
                if let Some(p) = resp
                    .interact_pointer_pos()
                    .map(|p| ws.to_frame(rect, frame, p))
                {
                    let snap = st.snap.then_some(st.ws.grid);
                    let ng = match d.hit {
                        Hit::Inside => d.start.moved(p - d.start_ptr, st.move_mode, snap),
                        Hit::Handle(i) => {
                            let (ctrl, alt) = ui.input(|inp| {
                                (
                                    inp.modifiers.ctrl || inp.modifiers.command,
                                    inp.modifiers.alt,
                                )
                            });
                            let (eff_lock, eff_center) = pan_crop_geom::effective_resize_flags(
                                st.lock_aspect,
                                st.about_center,
                                ctrl,
                                alt,
                            );
                            let p = match snap {
                                Some(gs) if gs >= 1.0 => {
                                    vec2((p.x / gs).round() * gs, (p.y / gs).round() * gs)
                                }
                                _ => p,
                            };
                            d.start.resize(i, p, eff_lock, eff_center)
                        }
                        Hit::Rotate => d.start.rotate(d.start_ptr, p),
                    };
                    out = Some(ng.to_key(cur, frame));
                }
            }
            if resp.drag_stopped() {
                st.drag = None;
            }
            resp.context_menu(|ui| {
                let items = [
                    (PcAction::Restore, "Restaurar"),
                    (PcAction::Center, "Centralizar"),
                    (PcAction::FlipH, "Inverter na horizontal"),
                    (PcAction::FlipV, "Inverter na vertical"),
                    (PcAction::MatchOutput, "Combinar proporção de saída"),
                    (PcAction::MatchSource, "Combinar proporção da origem"),
                ];
                for (i, (a, label)) in items.into_iter().enumerate() {
                    if i == 2 || i == 4 {
                        ui.separator();
                    }
                    if ui.button(tr(lang, label)).clicked() {
                        actions.push(a);
                        ui.close_menu();
                    }
                }
            });
        }
        out
    }

    /// Aplica o quadro-chave editado e os comandos ao evento. Devolve `true`
    /// se o projeto mudou.
    #[allow(clippy::too_many_arguments)]
    fn apply_pan_crop(
        &mut self,
        id: neoveg_common::curve::Id,
        ev: &neoveg_engine::model::Event,
        local: Ticks,
        tol: Ticks,
        frame: Vec2,
        src_size: Vec2,
        new_key: Option<PanCropKey>,
        actions: &[PcAction],
    ) -> bool {
        if new_key.is_none()
            && actions.iter().all(|a| {
                matches!(
                    a,
                    PcAction::Nav(KfNav::First | KfNav::Prev | KfNav::Next | KfNav::Last)
                )
            })
        {
            return false;
        }
        // tamanho que preenche o quadro sem barras
        let fill_size = {
            let fit = (frame.x / src_size.x).min(frame.y / src_size.y);
            let fill = (frame.x / src_size.x).max(frame.y / src_size.y);
            if fill > 0.0 && ev.maintain_aspect {
                fit / fill
            } else {
                1.0
            }
        };
        let len = ev.length;
        let Some(e) = self.project.event_mut(id) else {
            return false;
        };
        let mut changed = false;
        // como no VEGAS Pro: editar fora de um quadro-chave cria um novo
        if let Some(k) = new_key {
            e.pan_crop.set(local, k, tol);
            changed = true;
        }
        for a in actions {
            // cada comando parte do valor já atualizado pelos anteriores
            let cur = &e.pan_crop.eval(local);
            let set_cur = |e: &mut neoveg_engine::model::Event, k: PanCropKey| {
                e.pan_crop.set(local, k, tol);
            };
            match a {
                PcAction::Restore => set_cur(e, PanCropKey::default()),
                PcAction::Center => set_cur(
                    e,
                    PanCropKey {
                        cx: 0.5,
                        cy: 0.5,
                        ..cur.clone()
                    },
                ),
                PcAction::FlipH => set_cur(
                    e,
                    PanCropKey {
                        flip_h: !cur.flip_h,
                        ..cur.clone()
                    },
                ),
                PcAction::FlipV => set_cur(
                    e,
                    PanCropKey {
                        flip_v: !cur.flip_v,
                        ..cur.clone()
                    },
                ),
                PcAction::MatchOutput => set_cur(e, pan_crop_geom::match_output_aspect(cur)),
                PcAction::MatchSource => {
                    // a origem já aparece com a proporção dela quando
                    // "Manter proporção" está ligado; o retângulo acompanha
                    let src = if e.maintain_aspect { src_size } else { frame };
                    set_cur(e, pan_crop_geom::match_source_aspect(cur, frame, src));
                }
                PcAction::Preset(i) => match i {
                    0 => e.pan_crop = Keyframes::default(),
                    1 => set_cur(
                        e,
                        PanCropKey {
                            size: fill_size,
                            ..cur.clone()
                        },
                    ),
                    2 | 3 => {
                        let a_k = PanCropKey {
                            size: fill_size,
                            ..PanCropKey::default()
                        };
                        let b_k = PanCropKey {
                            cx: 0.55,
                            cy: 0.45,
                            size: fill_size * 0.7,
                            ..PanCropKey::default()
                        };
                        let (k0, k1) = if *i == 2 { (a_k, b_k) } else { (b_k, a_k) };
                        e.pan_crop.keys = vec![
                            Keyframe {
                                t: Ticks::ZERO,
                                value: k0,
                                curve: Curve::Linear,
                                ease: None,
                            },
                            Keyframe {
                                t: len,
                                value: k1,
                                curve: Curve::Linear,
                                ease: None,
                            },
                        ];
                    }
                    _ => continue,
                },
                PcAction::Nav(KfNav::Add) => set_cur(e, cur.clone()),
                PcAction::Nav(KfNav::Delete) => {
                    if e.pan_crop.keys.len() > 1 {
                        e.pan_crop.keys.retain(|k| k.t.abs_diff(local) > tol);
                    } else {
                        continue;
                    }
                }
                PcAction::Nav(_) => continue,
                PcAction::MoveKey(ki, t) => {
                    let t = (*t).clamp_safe(Ticks::ZERO, len);
                    let clash = e
                        .pan_crop
                        .keys
                        .iter()
                        .enumerate()
                        .any(|(j, k)| j != *ki && k.t.abs_diff(t) <= tol);
                    let Some(k) = e.pan_crop.keys.get_mut(*ki) else {
                        continue;
                    };
                    if clash || k.t == t {
                        continue;
                    }
                    k.t = t;
                    e.pan_crop.keys.sort_by_key(|k| k.t);
                }
                PcAction::DeleteKey(ki) => {
                    if e.pan_crop.keys.len() > 1 && *ki < e.pan_crop.keys.len() {
                        e.pan_crop.keys.remove(*ki);
                    } else {
                        continue;
                    }
                }
                PcAction::SetCurve(ki, c) => {
                    let Some(k) = e.pan_crop.keys.get_mut(*ki) else {
                        continue;
                    };
                    k.curve = *c;
                    // escolher uma curva do VEGAS desliga o Bézier
                    k.ease = None;
                }
                PcAction::SetEase(ki, ease, edited_out) => {
                    if e.pan_crop
                        .keys
                        .get(*ki)
                        .is_some_and(|k| k.ease == Some(*ease))
                    {
                        continue;
                    }
                    if !e.pan_crop.set_ease(*ki, Some(*ease), *edited_out) {
                        continue;
                    }
                }
                PcAction::MaintainAspect(v) => e.maintain_aspect = *v,
                PcAction::StretchToFill(v) => e.pan_crop_stretch_to_fill = *v,
                PcAction::ToggleMaskEnabled(v) => {
                    e.pan_crop_mask_enabled = *v;
                    if *v && e.pan_crop_mask.is_none() {
                        e.pan_crop_mask =
                            Some(Box::new(neoveg_engine::mask::BezierMaskData::empty()));
                    }
                }
                PcAction::UpdateMask(md) => {
                    e.pan_crop_mask = Some(Box::new(md.clone()));
                    e.pan_crop_mask_enabled = true;
                }
                PcAction::AddMaskKey => {
                    let md = e.pan_crop_mask.get_or_insert_with(|| {
                        Box::new(neoveg_engine::mask::BezierMaskData::empty())
                    });
                    let mut layers = md.evaluate_layers_at(local);
                    let first = if layers.is_empty() {
                        neoveg_engine::mask::MaskLayer::empty()
                    } else {
                        layers.remove(0)
                    };
                    let (curve, smoothness) = md
                        .active_key_index(local, tol)
                        .and_then(|i| md.keyframes.get(i))
                        .map(|k| (k.curve, k.smoothness_safe()))
                        .unwrap_or((Curve::Smooth, 0.0));
                    md.keyframes.retain(|k| k.time.abs_diff(local) > tol);
                    md.keyframes.push(neoveg_engine::mask::MaskKeyframe {
                        time: local,
                        path: first.path,
                        feather: first.feather,
                        opacity: first.opacity,
                        expansion: first.expansion,
                        curve,
                        smoothness,
                        extra_masks: layers,
                    });
                    md.keyframes.sort_by_key(|k| k.time);
                    e.pan_crop_mask_enabled = true;
                }
                PcAction::DeleteMaskKey(ki) => {
                    if let Some(md) = e.pan_crop_mask.as_deref_mut() {
                        if *ki < md.keyframes.len() {
                            md.keyframes.remove(*ki);
                        } else {
                            continue;
                        }
                    } else {
                        continue;
                    }
                }
                PcAction::DeleteMaskKeyAtCursor => {
                    if let Some(md) = e.pan_crop_mask.as_deref_mut() {
                        let before = md.keyframes.len();
                        md.keyframes.retain(|k| k.time.abs_diff(local) > tol);
                        if md.keyframes.len() == before {
                            continue;
                        }
                    } else {
                        continue;
                    }
                }
                PcAction::MoveMaskKey(ki, t) => {
                    if let Some(md) = e.pan_crop_mask.as_deref_mut() {
                        if let Some(k) = md.keyframes.get_mut(*ki) {
                            k.time = (*t).clamp_safe(Ticks::ZERO, len);
                            md.keyframes.sort_by_key(|k| k.time);
                        } else {
                            continue;
                        }
                    } else {
                        continue;
                    }
                }
                PcAction::SetMaskCurve(ki, c) => {
                    let md = e.pan_crop_mask.get_or_insert_with(|| {
                        Box::new(neoveg_engine::mask::BezierMaskData::empty())
                    });
                    let idx = match *ki {
                        Some(i) if i < md.keyframes.len() => i,
                        Some(_) => continue,
                        None => md.ensure_key_at(local, tol),
                    };
                    if let Some(k) = md.keyframes.get_mut(idx) {
                        k.curve = *c;
                    } else {
                        continue;
                    }
                    e.pan_crop_mask_enabled = true;
                }
                PcAction::SetMaskSmoothness(sm) => {
                    let md = e.pan_crop_mask.get_or_insert_with(|| {
                        Box::new(neoveg_engine::mask::BezierMaskData::empty())
                    });
                    let idx = md.ensure_key_at(local, tol);
                    if let Some(k) = md.keyframes.get_mut(idx) {
                        k.smoothness = if sm.is_finite() {
                            sm.clamp(0.0, 100.0)
                        } else {
                            0.0
                        };
                    }
                    e.pan_crop_mask_enabled = true;
                }
                PcAction::ApplyUserPreset(_)
                | PcAction::SaveUserPreset(_)
                | PcAction::DeleteUserPreset(_)
                | PcAction::OpenEventFx => continue,
            }
            changed = true;
        }
        // Ações de preferências/navegação aplicadas fora do empréstimo mutável de `project`.
        for a in actions {
            match a {
                PcAction::ApplyUserPreset(ui_i) => {
                    if let Some(up) = self.prefs.pan_crop_presets.get(*ui_i).cloned() {
                        if let Some(e) = self.project.event_mut(id) {
                            e.pan_crop_stretch_to_fill = up.stretch_to_fill;
                            e.pan_crop.set(
                                local,
                                PanCropKey {
                                    cx: up.cx,
                                    cy: up.cy,
                                    size: up.size,
                                    rot: up.rot,
                                    ratio: up.ratio,
                                    flip_h: up.flip_h,
                                    flip_v: up.flip_v,
                                    smoothness: up.smoothness,
                                },
                                tol,
                            );
                            changed = true;
                        }
                    }
                }
                PcAction::SaveUserPreset(name) => {
                    if let Some(e) = self.project.event(id) {
                        let k = neoveg_engine::model::eval_pan_crop_smooth(&e.pan_crop, local);
                        let mut preset = neoveg_common::prefs::SavedPanCropPreset {
                            name: name.clone(),
                            cx: k.cx,
                            cy: k.cy,
                            size: k.size,
                            rot: k.rot,
                            ratio: k.ratio_safe(),
                            flip_h: k.flip_h,
                            flip_v: k.flip_v,
                            smoothness: k.smoothness_safe(),
                            stretch_to_fill: e.pan_crop_stretch_to_fill,
                        };
                        if preset.sanitize() {
                            self.prefs
                                .pan_crop_presets
                                .retain(|p| p.name != preset.name);
                            self.prefs.pan_crop_presets.push(preset);
                            self.prefs.sanitize();
                            let _ = self.prefs.save();
                        }
                    }
                }
                PcAction::DeleteUserPreset(ui_i) => {
                    if *ui_i < self.prefs.pan_crop_presets.len() {
                        self.prefs.pan_crop_presets.remove(*ui_i);
                        let _ = self.prefs.save();
                    }
                }
                PcAction::OpenEventFx => {
                    self.open_fx_target(crate::FxTarget::Event(id));
                }
                _ => {}
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn retangulo_e_oval_por_arraste_seguem_os_modificadores_do_vegas() {
        use super::mask_shape_from_drag;
        let frame = egui::vec2(1000.0, 500.0);
        let a = egui::vec2(100.0, 100.0);
        let b = egui::vec2(300.0, 200.0);
        let bbox = |p: &neoveg_engine::mask::MaskPath| {
            let pts = p.flatten(8);
            let xs = pts.iter().map(|q| q[0]);
            let ys = pts.iter().map(|q| q[1]);
            (
                xs.clone().fold(f32::INFINITY, f32::min),
                xs.fold(f32::NEG_INFINITY, f32::max),
                ys.clone().fold(f32::INFINITY, f32::min),
                ys.fold(f32::NEG_INFINITY, f32::max),
            )
        };
        let near = |x: f32, y: f32| (x - y).abs() < 1e-3;

        // arraste simples: canto a canto
        let r = mask_shape_from_drag(false, a, b, frame, false, false, false).expect("rect");
        let (x0, x1, y0, y1) = bbox(&r);
        assert!(near(x0, 0.1) && near(x1, 0.3) && near(y0, 0.2) && near(y1, 0.4));
        assert_eq!(r.vertices.len(), 4);

        // Shift: quadrado em pixels (200x200), mesmo com quadro 2:1
        let q = mask_shape_from_drag(false, a, b, frame, true, false, false).expect("quadrado");
        let (x0, x1, y0, y1) = bbox(&q);
        assert!(near((x1 - x0) * 1000.0, (y1 - y0) * 500.0));

        // Ctrl: o ponto inicial é o centro
        let c = mask_shape_from_drag(true, a, b, frame, false, true, false).expect("oval");
        let (x0, x1, y0, y1) = bbox(&c);
        assert!(near((x0 + x1) * 0.5, 0.1) && near((y0 + y1) * 0.5, 0.2));
        assert!(near(x1 - x0, 0.4));

        // Alt: cantos arredondados
        let ra = mask_shape_from_drag(false, a, b, frame, false, false, true).expect("arred.");
        assert!(ra.vertices.len() > 4);

        // arraste curto ou não finito não cria máscara
        assert!(mask_shape_from_drag(false, a, a, frame, false, false, false).is_none());
        let nan = egui::vec2(f32::NAN, 1.0);
        assert!(mask_shape_from_drag(true, a, nan, frame, true, true, true).is_none());
    }

    #[test]
    fn barrinha_da_mascara_fica_sob_a_forma_e_dentro_da_area() {
        use super::{mask_bar_rect, MASK_BAR_SIZE};
        use egui::{pos2, Rect};
        let area = Rect::from_min_max(pos2(0.0, 0.0), pos2(800.0, 600.0));
        // espaço embaixo: centrada logo abaixo
        let bb = Rect::from_min_max(pos2(300.0, 100.0), pos2(500.0, 300.0));
        let r = mask_bar_rect(bb, area);
        assert_eq!(r.top(), 308.0);
        assert_eq!(r.center().x, 400.0);
        // forma encostada embaixo: a barrinha sobe para cima da forma
        let bb = Rect::from_min_max(pos2(300.0, 400.0), pos2(500.0, 590.0));
        assert_eq!(mask_bar_rect(bb, area).bottom(), 392.0);
        // forma no canto: nunca sai da área
        let bb = Rect::from_min_max(pos2(-50.0, 10.0), pos2(20.0, 40.0));
        assert!(area.contains_rect(mask_bar_rect(bb, area)));
        // área menor que a barrinha: não trava
        let mini = Rect::from_min_max(pos2(0.0, 0.0), pos2(10.0, 10.0));
        let r = mask_bar_rect(bb, mini);
        assert_eq!(r.size(), MASK_BAR_SIZE);
    }

    #[test]
    fn escurecimento_cobre_so_o_que_a_mascara_esconde() {
        use super::scanline_spans;
        use egui::pos2;
        // quadrado de 10 a 20 numa linha de 0 a 30
        let sq = [
            pos2(10.0, 10.0),
            pos2(20.0, 10.0),
            pos2(20.0, 20.0),
            pos2(10.0, 20.0),
        ];
        assert_eq!(
            scanline_spans(&sq, 15.0, 0.0, 30.0, false),
            vec![(0.0, 10.0), (20.0, 30.0)]
        );
        assert_eq!(
            scanline_spans(&sq, 15.0, 0.0, 30.0, true),
            vec![(10.0, 20.0)]
        );
        // linha que não cruza: tudo fora, nada dentro
        assert_eq!(
            scanline_spans(&sq, 5.0, 0.0, 30.0, false),
            vec![(0.0, 30.0)]
        );
        assert!(scanline_spans(&sq, 5.0, 0.0, 30.0, true).is_empty());
        // polígono degenerado não trava
        assert_eq!(
            scanline_spans(&[], 5.0, 0.0, 30.0, false),
            vec![(0.0, 30.0)]
        );
        let flat = [pos2(0.0, 5.0), pos2(30.0, 5.0)];
        let _ = scanline_spans(&flat, 5.0, 0.0, 30.0, false);
    }

    use super::*;

    fn app_with_event() -> (App, neoveg_common::curve::Id) {
        let ctx = egui::Context::default();
        let mut app = {
            let _prefs = crate::tests::PREFS_LOCK
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            App::with_context(&ctx, None)
        };
        app.insert_generated(neoveg_engine::model::GenSpec::SolidColor {
            color: [1.0, 0.0, 0.0, 1.0],
        });
        let eid = app
            .project
            .tracks
            .iter()
            .flat_map(|t| t.events.iter())
            .map(|e| e.id)
            .next()
            .expect("evento gerado");
        (app, eid)
    }

    fn apply(app: &mut App, eid: neoveg_common::curve::Id, local: Ticks, a: &[PcAction]) -> bool {
        let ev = app.project.event(eid).cloned().expect("evento");
        let tol = app.project.settings.frame_dur().div_i64(2);
        let s = &app.project.settings;
        let frame = vec2(s.width as f32, s.height as f32);
        app.apply_pan_crop(eid, &ev, local, tol, frame, frame, None, a)
    }

    #[test]
    fn comandos_do_menu_de_contexto() {
        let (mut app, eid) = app_with_event();
        assert!(apply(&mut app, eid, Ticks::ZERO, &[PcAction::FlipH]));
        let k = app.project.event(eid).unwrap().pan_crop.eval(Ticks::ZERO);
        assert!(k.flip_h && !k.flip_v);
        apply(
            &mut app,
            eid,
            Ticks::ZERO,
            &[PcAction::FlipV, PcAction::MatchOutput],
        );
        let k = app.project.event(eid).unwrap().pan_crop.eval(Ticks::ZERO);
        assert!(k.flip_v && k.ratio == 1.0);
        apply(&mut app, eid, Ticks::ZERO, &[PcAction::Restore]);
        let k = app.project.event(eid).unwrap().pan_crop.eval(Ticks::ZERO);
        assert_eq!(k, PanCropKey::default());
        // navegar não muda o projeto
        assert!(!apply(
            &mut app,
            eid,
            Ticks::ZERO,
            &[PcAction::Nav(KfNav::Next)]
        ));
    }

    #[test]
    fn quadros_chave_adicionar_mover_curva_e_excluir() {
        let (mut app, eid) = app_with_event();
        let len = app.project.event(eid).unwrap().length;
        let mid = len.div_i64(2);
        apply(&mut app, eid, mid, &[PcAction::Nav(KfNav::Add)]);
        assert_eq!(app.project.event(eid).unwrap().pan_crop.keys.len(), 2);
        // mover o segundo para além do fim fica preso no fim
        apply(&mut app, eid, mid, &[PcAction::MoveKey(1, len + len)]);
        assert_eq!(app.project.event(eid).unwrap().pan_crop.keys[1].t, len);
        // mover para cima do primeiro é recusado
        apply(&mut app, eid, mid, &[PcAction::MoveKey(1, Ticks::ZERO)]);
        assert_eq!(app.project.event(eid).unwrap().pan_crop.keys[1].t, len);
        apply(&mut app, eid, mid, &[PcAction::SetCurve(0, Curve::Hold)]);
        assert_eq!(
            app.project.event(eid).unwrap().pan_crop.keys[0].curve,
            Curve::Hold
        );
        // índices hostis não travam
        assert!(!apply(
            &mut app,
            eid,
            mid,
            &[PcAction::SetCurve(99, Curve::Fast)]
        ));
        assert!(!apply(&mut app, eid, mid, &[PcAction::MoveKey(99, mid)]));
        apply(&mut app, eid, mid, &[PcAction::DeleteKey(1)]);
        assert_eq!(app.project.event(eid).unwrap().pan_crop.keys.len(), 1);
        // o último quadro-chave não se exclui
        assert!(!apply(&mut app, eid, mid, &[PcAction::DeleteKey(0)]));
        assert_eq!(app.project.event(eid).unwrap().pan_crop.keys.len(), 1);
    }

    #[test]
    fn editar_fora_de_um_quadro_chave_cria_um_novo() {
        let (mut app, eid) = app_with_event();
        let ev = app.project.event(eid).cloned().unwrap();
        let mid = ev.length.div_i64(2);
        let cur = ev.pan_crop.eval(mid);
        let tol = app.project.settings.frame_dur().div_i64(2);
        let frame = vec2(1920.0, 1080.0);
        let k = PanCropKey {
            size: 0.5,
            ..cur.clone()
        };
        app.apply_pan_crop(eid, &ev, mid, tol, frame, frame, Some(k), &[]);
        let e = app.project.event(eid).unwrap();
        assert_eq!(e.pan_crop.keys.len(), 2);
        assert_eq!(e.pan_crop.eval(mid).size, 0.5);
        assert_eq!(e.pan_crop.eval(Ticks::ZERO).size, 1.0);
    }

    #[test]
    fn mascara_curva_suavidade_e_excluir_quadro_chave() {
        let (mut app, eid) = app_with_event();
        let len = app.project.event(eid).unwrap().length;
        let mid = len.div_i64(2);
        assert!(apply(&mut app, eid, Ticks::ZERO, &[PcAction::AddMaskKey]));
        assert!(apply(&mut app, eid, mid, &[PcAction::AddMaskKey]));
        assert!(apply(
            &mut app,
            eid,
            Ticks::ZERO,
            &[
                PcAction::SetMaskCurve(Some(0), Curve::Slow),
                PcAction::SetMaskSmoothness(75.0),
            ]
        ));
        let md = app
            .project
            .event(eid)
            .unwrap()
            .pan_crop_mask
            .as_deref()
            .unwrap();
        assert_eq!(md.keyframes.len(), 2);
        assert_eq!(md.keyframes[0].curve, Curve::Slow);
        assert!((md.keyframes[0].smoothness - 75.0).abs() < 1e-4);
        // índice hostil é ignorado sem pânico
        assert!(!apply(
            &mut app,
            eid,
            mid,
            &[PcAction::SetMaskCurve(Some(99), Curve::Hold)]
        ));
        assert!(apply(
            &mut app,
            eid,
            mid,
            &[PcAction::DeleteMaskKeyAtCursor]
        ));
        assert_eq!(
            app.project
                .event(eid)
                .unwrap()
                .pan_crop_mask
                .as_deref()
                .unwrap()
                .keyframes
                .len(),
            1
        );
    }

    #[test]
    fn duplo_clique_na_mascara_abre_propriedades_e_seleciona_caixa() {
        let mut st = PanCropUi {
            show_props: false,
            mask_box_selected: false,
            mask_mode: false,
            selected_mask: 0,
            scroll_to_mask_props: false,
            ..PanCropUi::default()
        };
        open_mask_properties(&mut st, 2);
        assert!(st.show_props);
        assert!(st.mask_box_selected);
        assert!(st.mask_mode);
        assert!(st.scroll_to_mask_props);
        assert_eq!(st.selected_mask, 2);
    }

    #[test]
    fn varias_mascaras_e_aplicar_a_fx_persistem_nos_quadros_chave() {
        let (mut app, eid) = app_with_event();
        let len = app.project.event(eid).unwrap().length;
        let mid = len.div_i64(2);
        let mut md = neoveg_engine::mask::BezierMaskData {
            default_path: neoveg_engine::mask::MaskPath::rect([0.1, 0.1], [0.4, 0.4]),
            apply_to_fx: true,
            ..neoveg_engine::mask::BezierMaskData::default()
        };
        md.duplicate_mask(0, Ticks::ZERO, [0.4, 0.4]);
        assert!(apply(
            &mut app,
            eid,
            Ticks::ZERO,
            &[PcAction::UpdateMask(md)]
        ));
        assert!(apply(&mut app, eid, Ticks::ZERO, &[PcAction::AddMaskKey]));
        assert!(apply(&mut app, eid, mid, &[PcAction::AddMaskKey]));
        let saved = app
            .project
            .event(eid)
            .unwrap()
            .pan_crop_mask
            .as_deref()
            .unwrap();
        assert!(saved.apply_to_fx);
        assert_eq!(saved.mask_count(), 2);
        assert_eq!(saved.keyframes.len(), 2);
        assert_eq!(saved.keyframes[0].extra_masks.len(), 1);
        assert_eq!(saved.keyframes[1].extra_masks.len(), 1);
    }
}
