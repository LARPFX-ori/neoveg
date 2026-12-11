//! Ponte gerenciada `ScriptPortal.Vegas` (Sala Limpa) e aplicador de mutações
//! no `EditorSession` sem uso de `unsafe`.

use crate::dotnet_host::{self, DotnetEnv};
use neoveg_common::error::NeovegError;
use neoveg_engine::commands::{run_command, CommandHost, HeadlessHost};
use neoveg_engine::media;
use neoveg_engine::model::{
    AudioChannelMode, Curve, EnvKind, EnvPoint, Envelope, FxInstance, FxKind, Keyframe, Keyframes,
    Marker, MarkerKind, MediaItem, MediaSource, PanCropKey, Take, Track, TrackKind,
};
use neoveg_engine::session::{EditorSession, MAX_UNDO};
use neoveg_engine::takes;
use neoveg_engine::time::Ticks;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

const MAX_SCRIPT_OUTPUT_BYTES: u64 = 4 * 1024 * 1024;
const MAX_DIAGNOSTIC_CHARS: usize = 1200;
const MAX_SCRIPT_ITEMS: usize = 4096;
static RUN_SEQ: AtomicU64 = AtomicU64::new(1);
static BRIDGE_DLL: OnceLock<Result<PathBuf, String>> = OnceLock::new();

/// Quadro-chave de Pan/Crop como o script o vê (`VideoMotionKeyframe`).
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
struct ScriptPanCropKeySnap {
    t: i64,
    cx: f32,
    cy: f32,
    size: f32,
    rot: f32,
    ratio: f32,
    flip_h: bool,
    flip_v: bool,
    smoothness: f32,
    curve: String,
}

#[derive(Serialize)]
struct ScriptEventSnap {
    id: u64,
    name: String,
    start: i64,
    length: i64,
    mute: bool,
    locked: bool,
    fade_in: i64,
    fade_out: i64,
    takes: Vec<ScriptTakeSnap>,
    active_take: usize,
    effects: Vec<ScriptFxSnap>,
    envelopes: Vec<ScriptEnvSnap>,
    /// Velocidade de reprodução (`TrackEvent.PlaybackRate`), como razão exata.
    rate_num: u64,
    rate_den: u64,
    /// Grupo do evento (`TrackEvent.Group`); 0 = fora de grupo.
    group: u64,
    /// Remapeamento de canais de áudio (`AudioEvent.Channels`).
    channels: &'static str,
    /// Manter proporção do evento de vídeo (`VideoEvent.MaintainAspectRatio`).
    maintain_aspect: bool,
    /// Esticar para preencher (`VideoEvent.VideoMotion.ScaleToFill`).
    scale_to_fill: bool,
    /// Quadros-chave de Pan/Crop (`VideoEvent.VideoMotion.Keyframes`).
    pan_crop: Vec<ScriptPanCropKeySnap>,
}

/// Parâmetro de efeito como o script o vê (`EffectParameter`).
#[derive(Serialize)]
struct ScriptFxParamSnap {
    name: String,
    value: f64,
    min: f64,
    max: f64,
    default_value: f64,
}

/// Quadro-chave de efeito (`EffectKeyframe`).
#[derive(Serialize)]
struct ScriptFxKeySnap {
    time: i64,
    preset: String,
    curve: &'static str,
}

/// Efeito de trilha ou de evento como o script o vê (`Effect`).
#[derive(Serialize)]
struct ScriptFxSnap {
    id: u64,
    unique_id: String,
    name: String,
    bypass: bool,
    preset: String,
    parameters: Vec<ScriptFxParamSnap>,
    keyframes: Vec<ScriptFxKeySnap>,
    /// Parâmetros tipados (`Effect.OFXEffect.Parameters`); vazio para VST3.
    ofx_params: Vec<ScriptOfxParamSnap>,
}

/// Parâmetro tipado de efeito (`OFXParameter`): `kind` é o tipo OFX sem o
/// prefixo (`Double`, `Integer`, `Boolean`, `Choice`, `Double2D`, `Double3D`,
/// `Integer2D`, `Integer3D`, `RGB`, `RGBA`).
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
struct ScriptOfxParamSnap {
    name: String,
    label: String,
    kind: String,
    values: Vec<f64>,
    display_min: f64,
    display_max: f64,
    choices: Vec<String>,
    keys: Vec<ScriptOfxKey>,
}

/// Quadro-chave de um parâmetro tipado: tempo local em ticks e valores.
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
struct ScriptOfxKey {
    time: i64,
    values: Vec<f64>,
}

/// Valores de um parâmetro tipado devolvidos pelo script.
#[derive(Deserialize, Default)]
#[serde(default)]
struct ScriptOfxParamOut {
    name: String,
    kind: String,
    values: Vec<f64>,
    keys: Vec<ScriptOfxKey>,
}

/// Componentes por tipo de parâmetro tipado; 0 = tipo não suportado.
fn ofx_kind_dims(kind: &str) -> usize {
    match kind {
        "Double" | "Integer" | "Boolean" | "Choice" => 1,
        "Double2D" | "Integer2D" => 2,
        "Double3D" | "Integer3D" | "RGB" => 3,
        "RGBA" => 4,
        _ => 0,
    }
}

/// Máximo de quadros-chave por parâmetro tipado vindo do script (§0.4).
const MAX_SCRIPT_PARAM_KEYS: usize = 4096;

/// Parâmetros tipados de um efeito. Nativo: um `Double` (ou `Boolean`) por
/// parâmetro, com os quadros-chave dele. OFX de terceiros: o tipo, a faixa e as
/// opções vêm do descritor do plug-in (host isolado); sem ele, só os parâmetros
/// já guardados, com o tipo deduzido dos valores.
fn ofx_param_snaps(f: &FxInstance, lang: neoveg_common::Language) -> Vec<ScriptOfxParamSnap> {
    match f.kind {
        FxKind::Vst3 => Vec::new(),
        FxKind::Ofx => {
            let Some(r) = f.ofx.as_ref() else {
                return Vec::new();
            };
            let infos = neoveg_engine::plugin_host::default_host_exe()
                .and_then(|exe| neoveg_engine::plugin_host::ofx_params(&exe, r).ok())
                .unwrap_or_default();
            let keys_of = |v: &neoveg_engine::model::OfxParamValue| -> Vec<ScriptOfxKey> {
                v.keys
                    .iter()
                    .map(|(t, vals)| ScriptOfxKey {
                        time: t.0,
                        values: vals.clone(),
                    })
                    .collect()
            };
            if infos.is_empty() {
                return r
                    .params
                    .iter()
                    .filter_map(|v| {
                        let kind = match (v.values.len(), v.integer || v.hold) {
                            (1, false) => "Double",
                            (1, true) => "Integer",
                            (2, false) => "Double2D",
                            (2, true) => "Integer2D",
                            (3, false) => "Double3D",
                            (3, true) => "Integer3D",
                            (4, _) => "RGBA",
                            _ => return None,
                        };
                        Some(ScriptOfxParamSnap {
                            name: v.name.clone(),
                            label: v.name.clone(),
                            kind: kind.into(),
                            values: v.values.clone(),
                            display_min: 0.0,
                            display_max: 1.0,
                            choices: Vec::new(),
                            keys: keys_of(v),
                        })
                    })
                    .collect();
            }
            infos
                .iter()
                .filter(|i| ofx_kind_dims(&i.kind) > 0)
                .map(|i| {
                    let stored = r.params.iter().find(|v| v.name == i.name);
                    ScriptOfxParamSnap {
                        name: i.name.clone(),
                        label: if i.label.is_empty() {
                            i.name.clone()
                        } else {
                            i.label.clone()
                        },
                        kind: i.kind.clone(),
                        values: stored.map_or_else(|| i.default.clone(), |v| v.values.clone()),
                        display_min: i.min.unwrap_or(0.0),
                        display_max: i.max.unwrap_or(1.0),
                        choices: i.choices.clone(),
                        keys: stored.map(keys_of).unwrap_or_default(),
                    }
                })
                .collect()
        }
        _ => f
            .params
            .iter()
            .zip(f.kind.params().iter())
            .map(|(p, spec)| ScriptOfxParamSnap {
                name: spec.name.to_string(),
                label: spec.name_in(lang).to_string(),
                kind: if spec.toggle { "Boolean" } else { "Double" }.into(),
                values: vec![f64::from(p.value)],
                display_min: f64::from(spec.min),
                display_max: f64::from(spec.max),
                choices: Vec::new(),
                keys: p
                    .keys
                    .iter()
                    .map(|(t, v)| ScriptOfxKey {
                        time: t.0,
                        values: vec![f64::from(*v)],
                    })
                    .collect(),
            })
            .collect(),
    }
}

/// Aplica os parâmetros tipados devolvidos pelo script (§0.4: números finitos,
/// tempos não negativos, quantidades limitadas; nada é cortado em silêncio).
fn apply_ofx_params(fx: &mut FxInstance, list: &[ScriptOfxParamOut]) -> Result<(), NeovegError> {
    let finite = |v: &[f64]| v.iter().all(|x| x.is_finite());
    for po in list {
        let dims = ofx_kind_dims(&po.kind);
        if dims == 0 || po.values.len() != dims || !finite(&po.values) {
            return Err(bad(format!("valor inválido no parâmetro '{}'", po.name)));
        }
        if po.keys.len() > MAX_SCRIPT_PARAM_KEYS {
            return Err(bad(format!(
                "mais de {MAX_SCRIPT_PARAM_KEYS} quadros-chave no parâmetro '{}'",
                po.name
            )));
        }
        let mut keys: Vec<(Ticks, Vec<f64>)> = Vec::with_capacity(po.keys.len());
        for k in &po.keys {
            if k.time < 0 || k.values.len() != dims || !finite(&k.values) {
                return Err(bad(format!(
                    "quadro-chave inválido no parâmetro '{}'",
                    po.name
                )));
            }
            keys.push((Ticks::from_raw(k.time), k.values.clone()));
        }
        keys.sort_by_key(|k| k.0);
        keys.dedup_by_key(|k| k.0);
        match fx.kind {
            FxKind::Vst3 => return Err(bad("efeito VST3 não tem parâmetros OFX")),
            FxKind::Ofx => {
                let Some(r) = fx.ofx.as_mut() else {
                    return Err(bad("efeito OFX sem plug-in"));
                };
                let hold = matches!(po.kind.as_str(), "Boolean" | "Choice");
                let integer = po.kind.starts_with("Integer") || hold;
                let v = match r.params.iter_mut().position(|v| v.name == po.name) {
                    Some(i) => &mut r.params[i],
                    None => {
                        r.params.push(neoveg_engine::model::OfxParamValue {
                            name: truncate_str(&po.name, 256),
                            ..Default::default()
                        });
                        let last = r.params.len() - 1;
                        &mut r.params[last]
                    }
                };
                v.values = po.values.clone();
                v.keys = keys;
                v.hold = hold;
                v.integer = integer;
            }
            _ => {
                let specs = fx.kind.params();
                let Some(i) = specs.iter().position(|sp| sp.name == po.name) else {
                    return Err(bad(format!("o efeito não tem o parâmetro '{}'", po.name)));
                };
                let (Some(p), Some(sp)) = (fx.params.get_mut(i), specs.get(i)) else {
                    return Err(bad(format!("o efeito não tem o parâmetro '{}'", po.name)));
                };
                let clamp = |x: f64| (x as f32).clamp(sp.min, sp.max);
                p.value = clamp(po.values[0]);
                p.keys = keys.iter().map(|(t, v)| (*t, clamp(v[0]))).collect();
                p.curves.clear();
                p.eases.clear();
            }
        }
    }
    Ok(())
}

/// Ponto de envelope (`EnvelopePoint`): tempo em ticks, valor e curva
/// (nome de `CurveType`).
#[derive(Serialize)]
struct ScriptEnvPointSnap {
    x: i64,
    y: f64,
    curve: &'static str,
}

/// Envelope de trilha ou evento (`Envelope`): tipo pelo nome de `EnvelopeType`.
#[derive(Serialize)]
struct ScriptEnvSnap {
    kind: &'static str,
    points: Vec<ScriptEnvPointSnap>,
}

/// Efeito nativo ou de terceiros (OFX/VST3) disponível em `Vegas.VideoFX` / `Vegas.AudioFX`.
#[derive(Serialize)]
struct ScriptPluginSnap {
    unique_id: String,
    name: String,
    is_audio: bool,
    is_ofx: bool,
}

#[derive(Serialize)]
struct ScriptTakeSnap {
    media_id: u64,
    offset: i64,
    name: String,
}

/// Mídia do projeto como o script a vê (`Media`, `MediaPool`).
#[derive(Serialize)]
struct ScriptMediaSnap {
    id: u64,
    path: String,
    name: String,
    has_video: bool,
    has_audio: bool,
    generated: bool,
    /// ticks; 0 = sem duração (imagem estática, mídia gerada)
    length: i64,
    width: u32,
    height: u32,
    fps: f64,
    effects: Vec<ScriptFxSnap>,
}

#[derive(Serialize)]
struct ScriptTrackSnap {
    index: usize,
    name: String,
    is_video: bool,
    mute: bool,
    solo: bool,
    events: Vec<ScriptEventSnap>,
    effects: Vec<ScriptFxSnap>,
    envelopes: Vec<ScriptEnvSnap>,
}

#[derive(Serialize)]
struct ScriptMarkerSnap {
    orig: usize,
    position_ticks: i64,
    label: String,
}

/// Marcador de comando como o script o vê (`Project.CommandMarkers`).
#[derive(Serialize)]
struct ScriptCommandMarkerSnap {
    orig: usize,
    position_ticks: i64,
    command_type: String,
    parameter: String,
    comment: String,
}

/// Região como o script a vê (`Project.Regions`).
#[derive(Serialize)]
struct ScriptRegionSnap {
    start_ticks: i64,
    length_ticks: i64,
    label: String,
}

#[derive(Serialize)]
struct ScriptInputPayload {
    result_path: String,
    target_assembly_path: Option<String>,
    fps_num: i64,
    fps_den: i64,
    cursor_ticks: i64,
    sel_start_ticks: i64,
    sel_length_ticks: i64,
    selected_track: i64,
    selected_events: Vec<u64>,
    tracks: Vec<ScriptTrackSnap>,
    markers: Vec<ScriptMarkerSnap>,
    command_markers: Vec<ScriptCommandMarkerSnap>,
    regions: Vec<ScriptRegionSnap>,
    audio_buses: Vec<String>,
    media: Vec<ScriptMediaSnap>,
    /// Efeitos nativos para `Vegas.VideoFX` e `Vegas.AudioFX`.
    plugins: Vec<ScriptPluginSnap>,
    /// Endereço da função que importa mídia durante o script
    /// (`dotnet_host::media_probe_fn_addr`) e a execução a que pertence.
    probe_fn: u64,
    probe_token: u64,
    /// Endereço da função que mostra janelas da camada de Forms própria
    /// (`dotnet_host::ui_request_fn_addr`).
    ui_fn: u64,
    /// Arquivo do projeto (`Project.FilePath`); vazio se ainda não foi salvo.
    project_path: String,
    /// Extensões a carregar (`ExtensionHost.Load`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    extension_paths: Vec<String>,
    /// Comando de extensão a rodar (`ExtensionHost.Invoke`).
    #[serde(skip_serializing_if = "Option::is_none")]
    extension_command: Option<String>,
    /// Janela principal do Neoveg (HWND no Windows), dona das janelas de extensão.
    host_window: u64,
    /// Tamanho do quadro do projeto (`Project.Video`).
    width: u32,
    height: u32,
    /// Taxa de amostragem do projeto (`Project.Audio`).
    sample_rate: u32,
    /// Função que renderiza durante o script (`dotnet_host::render_fn_addr`).
    render_fn: u64,
    /// Formatos de render do Neoveg (`Vegas.Renderers`), na ordem de `RenderFormat::ALL`.
    render_formats: Vec<ScriptRenderFormatSnap>,
}

/// Formato de render como o script o vê (um template de `Vegas.Renderers`).
#[derive(Serialize)]
struct ScriptRenderFormatSnap {
    index: usize,
    name: String,
    ext: String,
    video_streams: i32,
    audio_streams: i32,
}

/// Versão do formato de saída da ponte. Uma saída de outra versão veio de
/// uma ponte antiga embutida numa `.dll`: é recusada, nunca reinterpretada.
const SCRIPT_OUTPUT_PROTOCOL: u32 = 6;

/// Take na lista final de um evento.
#[derive(Deserialize, Default)]
#[serde(default)]
struct ScriptTakeOut {
    media_id: u64,
    offset: i64,
    name: String,
    /// Take de um `Subclip`: trecho da mídia (`media_id` é a mídia-mãe) que
    /// começa em `sub_start`, dura `sub_length` e pode tocar invertido.
    sub_start: Option<i64>,
    sub_length: Option<i64>,
    reverse: bool,
}

/// Evento na lista final de uma trilha: `id` do evento original e só o que
/// mudou (`None` = igual), ou `is_new` para um evento criado pelo script
/// (vem inteiro). Tempos em ticks do Neoveg.
#[derive(Deserialize, Default)]
#[serde(default)]
struct ScriptEventOut {
    id: u64,
    is_new: bool,
    selected: bool,
    takes: Option<Vec<ScriptTakeOut>>,
    active_take: Option<i64>,
    name: Option<String>,
    start: Option<i64>,
    length: Option<i64>,
    mute: Option<bool>,
    locked: Option<bool>,
    fade_in: Option<i64>,
    fade_out: Option<i64>,
    effects: Option<Vec<ScriptFxOut>>,
    envelopes: Option<Vec<ScriptEnvOut>>,
    /// Evento novo que é cópia de um evento do projeto (`TrackEvent.Split`/`Copy`):
    /// o id de origem e quanto o conteúdo andou (a parte da direita de um Split).
    copy_of: Option<u64>,
    shift: i64,
    rate_num: Option<u64>,
    rate_den: Option<u64>,
    /// Grupo novo do evento: 0 = sai do grupo; > 0 = grupo existente;
    /// < 0 = grupo criado pelo script (mesmo número = mesmo grupo).
    group: Option<i64>,
    /// Remapeamento de canais (`ChannelRemapping`) para eventos de áudio.
    channels: Option<String>,
    /// `VideoEvent.MaintainAspectRatio`.
    maintain_aspect: Option<bool>,
    /// `VideoEvent.VideoMotion.ScaleToFill`.
    scale_to_fill: Option<bool>,
    /// Quadros-chave de Pan/Crop (presentes apenas se `VideoMotion` mudou).
    pan_crop: Option<Vec<ScriptPanCropKeySnap>>,
}

/// Parâmetro de efeito devolvido pelo script.
#[derive(Deserialize, Default)]
#[serde(default)]
struct ScriptFxParamOut {
    name: String,
    value: f64,
}

/// Quadro-chave de efeito devolvido pelo script.
#[derive(Deserialize, Default)]
#[serde(default)]
struct ScriptFxKeyOut {
    time: i64,
    preset: Option<String>,
    curve: Option<String>,
}

/// Efeito na lista final (`Effects`): `id` do efeito original, ou 0 para um
/// efeito criado pelo script (`unique_id` diz qual).
#[derive(Deserialize, Default)]
#[serde(default)]
struct ScriptFxOut {
    id: u64,
    unique_id: String,
    bypass: bool,
    preset: Option<String>,
    parameters: Option<Vec<ScriptFxParamOut>>,
    keyframes: Option<Vec<ScriptFxKeyOut>>,
    ofx_params: Option<Vec<ScriptOfxParamOut>>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ScriptEnvPointOut {
    x: i64,
    y: f64,
    curve: String,
}

/// Envelope na lista final de uma trilha ou evento (vem inteiro quando muda).
#[derive(Deserialize, Default)]
#[serde(default)]
struct ScriptEnvOut {
    kind: String,
    points: Vec<ScriptEnvPointOut>,
}

impl ScriptEventOut {
    fn unchanged(&self) -> bool {
        !self.is_new
            && self.takes.is_none()
            && self.active_take.is_none()
            && self.name.is_none()
            && self.start.is_none()
            && self.length.is_none()
            && self.mute.is_none()
            && self.locked.is_none()
            && self.fade_in.is_none()
            && self.fade_out.is_none()
            && self.effects.is_none()
            && self.envelopes.is_none()
            && self.rate_num.is_none()
            && self.group.is_none()
            && self.channels.is_none()
            && self.maintain_aspect.is_none()
            && self.scale_to_fill.is_none()
            && self.pan_crop.is_none()
    }
}

/// Trilha na lista final devolvida pelo script: `orig` é o índice original
/// (ou negativo se é nova); `None` = não mudou; `events` é a lista final de
/// eventos da trilha.
#[derive(Deserialize, Default)]
#[serde(default)]
struct ScriptTrackOut {
    orig: i64,
    is_video: bool,
    name: Option<String>,
    mute: Option<bool>,
    solo: Option<bool>,
    selected: bool,
    events: Vec<ScriptEventOut>,
    effects: Option<Vec<ScriptFxOut>>,
    envelopes: Option<Vec<ScriptEnvOut>>,
}

/// Marcador na lista final devolvida pelo script (mesma convenção).
#[derive(Deserialize, Default)]
#[serde(default)]
struct ScriptMarkerOut {
    orig: i64,
    ticks: Option<i64>,
    label: Option<String>,
}

/// Marcador de comando na lista final devolvida pelo script (`Project.CommandMarkers`).
#[derive(Deserialize, Default)]
#[serde(default)]
struct ScriptCommandMarkerOut {
    orig: i64,
    ticks: Option<i64>,
    command_type: Option<String>,
    parameter: Option<String>,
    comment: Option<String>,
}

/// Efeitos de mídia devolvidos pelo script quando mudam (`Media.Effects`).
#[derive(Deserialize, Default)]
#[serde(default)]
struct ScriptMediaFxOut {
    media_id: u64,
    effects: Vec<ScriptFxOut>,
}

/// Região na lista final devolvida pelo script (mesma convenção).
#[derive(Deserialize, Default)]
#[serde(default)]
struct ScriptRegionOut {
    orig: i64,
    ticks: Option<i64>,
    length: Option<i64>,
    label: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ScriptOutputPayload {
    ok: bool,
    /// Há janela de extensão aberta (`ExtensionHost.Sync`/`Invoke`).
    docks_open: bool,
    error: Option<String>,
    protocol: u32,
    messages: Vec<String>,
    commands: Vec<String>,
    tracks: Vec<ScriptTrackOut>,
    added_buses: Vec<Option<String>>,
    markers: Vec<ScriptMarkerOut>,
    command_markers: Option<Vec<ScriptCommandMarkerOut>>,
    media_effects: Vec<ScriptMediaFxOut>,
    regions: Vec<ScriptRegionOut>,
    selected_events: Vec<u64>,
    cursor_ticks: Option<i64>,
    sel_start_ticks: Option<i64>,
    sel_length_ticks: Option<i64>,
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Scripts do VEGAS Pro 13 e anteriores usam o namespace `Sony.Vegas`; a API
/// do Neoveg (como a do VEGAS 14+) fica em `ScriptPortal.Vegas`. Troca o nome
/// `Sony.Vegas` no código do script, sem tocar em comentários, strings ou
/// caracteres, e só quando é o nome completo (não `MySony.Vegas`, nem
/// `Sony.VegasTools`). Sem `Sony.Vegas` no texto, devolve o original.
pub(crate) fn rewrite_sony_vegas_namespace(src: &str) -> std::borrow::Cow<'_, str> {
    const FROM: &str = "Sony.Vegas";
    const TO: &str = "ScriptPortal.Vegas";
    if !src.contains(FROM) {
        return std::borrow::Cow::Borrowed(src);
    }
    let b = src.as_bytes();
    let ident = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80;
    let mut out = String::with_capacity(src.len() + 64);
    let mut i = 0;
    let mut copied = 0;
    while i < b.len() {
        match b[i] {
            // comentários
            b'/' if b.get(i + 1) == Some(&b'/') => {
                i = b[i..]
                    .iter()
                    .position(|&c| c == b'\n')
                    .map_or(b.len(), |p| i + p);
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i = src[i + 2..].find("*/").map_or(b.len(), |p| i + 2 + p + 2);
            }
            // strings: verbatim (@"..." com "" escapado), normais e interpoladas
            b'@' | b'$' if matches!(b.get(i + 1), Some(b'"') | Some(b'@') | Some(b'$')) => {
                let mut j = i;
                let mut verbatim = false;
                while j < b.len() && (b[j] == b'@' || b[j] == b'$') {
                    verbatim |= b[j] == b'@';
                    j += 1;
                }
                if b.get(j) != Some(&b'"') {
                    i += 1;
                    continue;
                }
                i = skip_string(b, j, verbatim);
            }
            b'"' => i = skip_string(b, i, false),
            b'\'' => {
                let mut j = i + 1;
                while j < b.len() && b[j] != b'\'' && b[j] != b'\n' {
                    j += if b[j] == b'\\' { 2 } else { 1 };
                }
                i = (j + 1).min(b.len());
            }
            c if ident(c) => {
                let start = i;
                while i < b.len() && ident(b[i]) {
                    i += 1;
                }
                let before_ok = start == 0 || b[start - 1] != b'.';
                let rest = &src[start..];
                if before_ok
                    && rest.starts_with(FROM)
                    && !rest.as_bytes().get(FROM.len()).is_some_and(|&c| ident(c))
                {
                    out.push_str(&src[copied..start]);
                    out.push_str(TO);
                    i = start + FROM.len();
                    copied = i;
                }
            }
            _ => i += 1,
        }
    }
    if copied == 0 {
        return std::borrow::Cow::Borrowed(src);
    }
    out.push_str(&src[copied..]);
    std::borrow::Cow::Owned(out)
}

/// Fim de uma string C# que começa em `b[start] == '"'` (índice depois da aspa final).
fn skip_string(b: &[u8], start: usize, verbatim: bool) -> usize {
    let mut j = start + 1;
    while j < b.len() {
        match b[j] {
            b'"' if verbatim && b.get(j + 1) == Some(&b'"') => j += 2,
            b'"' => return j + 1,
            b'\\' if !verbatim => j += 2,
            b'\n' if !verbatim => return j,
            _ => j += 1,
        }
    }
    b.len()
}

fn truncate_str(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &s[..end])
}

const SCRIPT_PORTAL_VEGAS_CS: &str = r#"using System;
using System.Collections;
using System.Collections.Generic;
using System.Collections.ObjectModel;
using System.IO;
using System.Numerics;
using System.Reflection;
using System.Runtime.ExceptionServices;
using System.Runtime.InteropServices;
using System.Runtime.Loader;
using System.Text;
using System.Text.Json;

namespace ScriptPortal.Vegas
{
    public enum RulerFormat
    {
        Time,
        Seconds,
        TimeAndFrames,
        AbsoluteFrames,
        Samples
    }

    public enum MediaType
    {
        Unknown,
        Video,
        Audio
    }

    // Nomes e assinaturas desta ponte seguem a documentação pública da
    // MAGIX: "VEGAS Pro Scripting API Summary" (revisão de 28/08/2024,
    // help.magix-hub.com/video/vegas/sdk) e o FAQ de scripting do manual do
    // VEGAS Pro 21 (p. 1038). A implementação é própria (sala limpa).

    // Timecode (Scripting API Summary: Timecode). Guarda ticks inteiros do
    // Neoveg (1_411_200_000 por segundo) para a aritmética de edição ser
    // exata (AGENTS.md, Regras Rust 5); Nanos (unidades de 100 ns) é uma
    // conversão arredondada.
    public sealed class Timecode : IComparable
    {
        internal const long TicksPerSecond = 1_411_200_000L;
        internal static long FpsNum = 30;
        internal static long FpsDen = 1;
        internal long _ticks;

        public Timecode() { }

        [Obsolete("Use Timecode.FromMilliseconds")]
        public Timecode(double milliseconds) { _ticks = MsToTicks(milliseconds); }

        internal static Timecode FromTicks(long ticks) => new Timecode { _ticks = ticks };

        internal static long MsToTicks(double ms)
        {
            if (!double.IsFinite(ms))
            {
                throw new ArgumentException("tempo não finito");
            }
            double t = Math.Round(ms * (TicksPerSecond / 1000.0));
            if (t > long.MaxValue / 2 || t < long.MinValue / 2)
            {
                throw new OverflowException("tempo fora do limite");
            }
            return (long)t;
        }

        public static Timecode FromMilliseconds(double milliseconds) => FromTicks(MsToTicks(milliseconds));
        public static Timecode FromSeconds(double seconds) => FromTicks(MsToTicks(seconds * 1000.0));
        public static Timecode FromNanos(long nanos) => FromTicks((long)((BigInteger)nanos * 14112 / 100));

        public static Timecode FromFrames(long frames)
        {
            BigInteger t = (BigInteger)frames * TicksPerSecond * FpsDen / FpsNum;
            return FromTicks((long)t);
        }

        public double Milliseconds
        {
            get => _ticks / (TicksPerSecond / 1000.0);
            set => _ticks = MsToTicks(value);
        }

        public long Nanos
        {
            get => (long)(((BigInteger)_ticks * 100 + 7056) / 14112);
            set => _ticks = FromNanos(value)._ticks;
        }

        public long FrameCount
        {
            get => (long)((BigInteger)_ticks * FpsNum / ((BigInteger)TicksPerSecond * FpsDen));
            set => _ticks = FromFrames(value)._ticks;
        }

        public double FrameRate => (double)FpsNum / FpsDen;
        public double ToMilliseconds() => Milliseconds;

        public int CompareTo(object obj) => obj is Timecode o ? _ticks.CompareTo(o._ticks) : 1;
        public override bool Equals(object obj) => obj is Timecode o && o._ticks == _ticks;
        public override int GetHashCode() => _ticks.GetHashCode();

        public override string ToString()
        {
            long ms = (long)Math.Round(Milliseconds);
            var sign = ms < 0 ? "-" : "";
            ms = Math.Abs(ms);
            return string.Format("{0}{1:00}:{2:00}:{3:00}.{4:000}", sign, ms / 3600000, ms / 60000 % 60, ms / 1000 % 60, ms % 1000);
        }

        private static long T(Timecode t) => t is null ? throw new ArgumentNullException(nameof(t)) : t._ticks;
        public static bool operator ==(Timecode a, Timecode b) => a is null ? b is null : b is not null && a._ticks == b._ticks;
        public static bool operator !=(Timecode a, Timecode b) => !(a == b);
        public static bool operator <(Timecode a, Timecode b) => T(a) < T(b);
        public static bool operator >(Timecode a, Timecode b) => T(a) > T(b);
        public static bool operator <=(Timecode a, Timecode b) => T(a) <= T(b);
        public static bool operator >=(Timecode a, Timecode b) => T(a) >= T(b);
        public static Timecode operator +(Timecode a, Timecode b) => FromTicks(checked(T(a) + T(b)));
        public static Timecode operator -(Timecode a, Timecode b) => FromTicks(checked(T(a) - T(b)));
    }

    public class Marker
    {
        public static bool operator ==(Marker a, Marker b) => ReferenceEquals(a, b);
        public static bool operator !=(Marker a, Marker b) => !ReferenceEquals(a, b);
        public override bool Equals(object obj) => ReferenceEquals(this, obj);
        public override int GetHashCode() => System.Runtime.CompilerServices.RuntimeHelpers.GetHashCode(this);
        internal int _origIndex = -1;
        public Timecode Position { get; set; } = new Timecode();
        public string Label { get; set; } = "";
        public Marker() { }
        public Marker(Timecode pos, string label)
        {
            Position = pos ?? new Timecode();
            Label = label ?? "";
        }
    }

    // Region (Scripting API Summary): marcador com duração.
    public class Region : Marker
    {
        public Region(Timecode position, Timecode length) : this(position, length, "") { }
        public Region(Timecode position, Timecode length, string label) : base(position, label)
        {
            Length = length ?? new Timecode();
        }
        public Timecode Length { get; set; }
        public Timecode End
        {
            get => Timecode.FromTicks(Position._ticks + Length._ticks);
            set => Length = Timecode.FromTicks(Math.Max(0, (value?._ticks ?? 0) - Position._ticks));
        }
    }

    // MarkerCommandType e CommandMarker (VEGAS Pro Scripting API Summary):
    // marcadores de comando e legendas fechadas (CEA-608/CEA-708/WMClosedCaption).
    public sealed class MarkerCommandType
    {
        public string Name { get; }

        public MarkerCommandType(string name)
        {
            Name = (name ?? "").Trim();
        }

        public static readonly MarkerCommandType Unknown = new MarkerCommandType("Unknown");
        public static readonly MarkerCommandType URL = new MarkerCommandType("URL");
        public static readonly MarkerCommandType Text = new MarkerCommandType("Text");
        public static readonly MarkerCommandType WMText = new MarkerCommandType("WMText");
        public static readonly MarkerCommandType WMURL = new MarkerCommandType("WMURL");
        public static readonly MarkerCommandType WMScript = new MarkerCommandType("WMScript");
        public static readonly MarkerCommandType WMHeader = new MarkerCommandType("WMHeader");
        public static readonly MarkerCommandType WMFileName = new MarkerCommandType("WMFileName");
        public static readonly MarkerCommandType WMIndex = new MarkerCommandType("WMIndex");
        public static readonly MarkerCommandType WMClosedCaption = new MarkerCommandType("WMClosedCaption");
        public static readonly MarkerCommandType WMTextHeadline = new MarkerCommandType("WMTextHeadline");
        public static readonly MarkerCommandType WMTextLyric = new MarkerCommandType("WMTextLyric");
        public static readonly MarkerCommandType Caption = new MarkerCommandType("Caption");
        public static readonly MarkerCommandType CEA608CC1 = new MarkerCommandType("CEA608CC1");
        public static readonly MarkerCommandType CEA608CC2 = new MarkerCommandType("CEA608CC2");
        public static readonly MarkerCommandType CEA608CC3 = new MarkerCommandType("CEA608CC3");
        public static readonly MarkerCommandType CEA608CC4 = new MarkerCommandType("CEA608CC4");
        public static readonly MarkerCommandType CEA708 = new MarkerCommandType("CEA708");

        internal static MarkerCommandType FromName(string raw)
        {
            string s = (raw ?? "").Trim();
            if (string.IsNullOrEmpty(s))
            {
                return Unknown;
            }
            if (string.Equals(s, "URL", StringComparison.OrdinalIgnoreCase)) return URL;
            if (string.Equals(s, "Text", StringComparison.OrdinalIgnoreCase)) return Text;
            if (string.Equals(s, "WMText", StringComparison.OrdinalIgnoreCase)) return WMText;
            if (string.Equals(s, "WMURL", StringComparison.OrdinalIgnoreCase)) return WMURL;
            if (string.Equals(s, "WMScript", StringComparison.OrdinalIgnoreCase)) return WMScript;
            if (string.Equals(s, "WMHeader", StringComparison.OrdinalIgnoreCase)) return WMHeader;
            if (string.Equals(s, "WMFileName", StringComparison.OrdinalIgnoreCase)) return WMFileName;
            if (string.Equals(s, "WMIndex", StringComparison.OrdinalIgnoreCase)) return WMIndex;
            if (string.Equals(s, "WMClosedCaption", StringComparison.OrdinalIgnoreCase)) return WMClosedCaption;
            if (string.Equals(s, "WMTextHeadline", StringComparison.OrdinalIgnoreCase)) return WMTextHeadline;
            if (string.Equals(s, "WMTextLyric", StringComparison.OrdinalIgnoreCase)) return WMTextLyric;
            if (string.Equals(s, "Caption", StringComparison.OrdinalIgnoreCase)) return Caption;
            if (string.Equals(s, "CEA608CC1", StringComparison.OrdinalIgnoreCase)) return CEA608CC1;
            if (string.Equals(s, "CEA608CC2", StringComparison.OrdinalIgnoreCase)) return CEA608CC2;
            if (string.Equals(s, "CEA608CC3", StringComparison.OrdinalIgnoreCase)) return CEA608CC3;
            if (string.Equals(s, "CEA608CC4", StringComparison.OrdinalIgnoreCase)) return CEA608CC4;
            if (string.Equals(s, "CEA708", StringComparison.OrdinalIgnoreCase)) return CEA708;
            return new MarkerCommandType(s);
        }

        public override string ToString() => Name;
        public override bool Equals(object obj) =>
            obj is MarkerCommandType other && string.Equals(Name, other.Name, StringComparison.OrdinalIgnoreCase);
        public override int GetHashCode() => StringComparer.OrdinalIgnoreCase.GetHashCode(Name ?? "");
        public static bool operator ==(MarkerCommandType a, MarkerCommandType b) =>
            ReferenceEquals(a, b) || (a is not null && a.Equals(b));
        public static bool operator !=(MarkerCommandType a, MarkerCommandType b) => !(a == b);
    }

    public sealed class CommandMarker : Marker
    {
        public CommandMarker(Timecode position) : this(position, MarkerCommandType.Unknown, "", "") { }
        public CommandMarker(Timecode position, MarkerCommandType cmd, string param)
            : this(position, cmd, param, "") { }
        public CommandMarker(Timecode position, MarkerCommandType cmd, string param, string comment)
            : base(position, comment ?? "")
        {
            CommandType = cmd ?? MarkerCommandType.Unknown;
            CommandParameter = param ?? "";
        }

        public MarkerCommandType CommandType { get; set; } = MarkerCommandType.Unknown;
        public string CommandParameter { get; set; } = "";
        public string Comment
        {
            get => Label;
            set => Label = value ?? "";
        }

        public void SetCommand(MarkerCommandType cmdType, string param)
        {
            CommandType = cmdType ?? MarkerCommandType.Unknown;
            CommandParameter = param ?? "";
        }

        public static bool operator ==(CommandMarker a, CommandMarker b) => ReferenceEquals(a, b);
        public static bool operator !=(CommandMarker a, CommandMarker b) => !ReferenceEquals(a, b);
        public override bool Equals(object obj) => ReferenceEquals(this, obj);
        public override int GetHashCode() => System.Runtime.CompilerServices.RuntimeHelpers.GetHashCode(this);
    }

    // Fade (Scripting API Summary: Fade; FAQ p. 1038: FadeIn.Length).
    public sealed class Fade
    {
        public Timecode Length { get; set; } = new Timecode();
    }

    // Media, MediaStream, VideoStream, AudioStream, MediaStreams, MediaPool,
    // Take e Takes (Scripting API Summary). MediaPool.AddMedia e
    // new Media(path) importam um arquivo que ainda não está no projeto:
    // o Neoveg o abre na hora (Project.ImportMedia) e ele só entra no
    // projeto se o script terminar sem erro. O Neoveg tem no máximo um
    // stream de vídeo e um de áudio por mídia.
    public abstract class MediaStream
    {
        internal MediaStream(Media parent, int index)
        {
            Parent = parent;
            Index = index;
        }
        public Media Parent { get; }
        public abstract MediaType MediaType { get; }
        public int Index { get; }
        public Timecode Offset => new Timecode();
        public Timecode Length => Parent == null ? new Timecode() : Parent.Length;
        public override bool Equals(object obj) =>
            obj is MediaStream s && s.MediaType == MediaType && Equals(s.Parent, Parent);
        public override int GetHashCode() => (Parent?.GetHashCode() ?? 0) ^ (int)MediaType;
        public static bool operator ==(MediaStream a, MediaStream b) =>
            ReferenceEquals(a, b) || (a is not null && a.Equals(b));
        public static bool operator !=(MediaStream a, MediaStream b) => !(a == b);
    }

    public sealed class VideoStream : MediaStream
    {
        internal VideoStream(Media parent, int index) : base(parent, index) { }
        public override MediaType MediaType => MediaType.Video;
        public int Width => Parent?._width ?? 0;
        public int Height => Parent?._height ?? 0;
        public double FrameRate => Parent?._fps ?? 0.0;
    }

    public sealed class AudioStream : MediaStream
    {
        internal AudioStream(Media parent, int index) : base(parent, index) { }
        public override MediaType MediaType => MediaType.Audio;
    }

    public sealed class MediaStreams : BaseList<MediaStream>
    {
        internal MediaStreams() { }
    }

    public class Media
    {
        internal ulong _id;
        internal int _width;
        internal int _height;
        internal double _fps;
        private bool _generated;
        private string _name = "";

        internal Media(MediaSnap s)
        {
            Init(s?.id ?? 0, s?.path, s?.name, s != null && s.has_video, s != null && s.has_audio,
                s != null && s.generated, Timecode.FromTicks(s?.length ?? 0));
            _width = s?.width ?? 0;
            _height = s?.height ?? 0;
            _fps = s?.fps ?? 0.0;
        }

        // Media(path) e Media.CreateInstance(project, path): acham a mídia
        // do projeto pelo caminho ou a importam, como MediaPool.AddMedia.
        public Media(string path) : this(Project.s_current, path) { }

        private Media(Project project, string path)
        {
            var found = project?.MediaPool.Find(path) ?? project?.ImportMedia(path);
            if (found == null)
            {
                throw new NotSupportedException("a mídia '" + (path ?? "") + "' não está no projeto");
            }
            Init(found._id, found.FilePath, found._name, found.HasVideo(), found.HasAudio(),
                found._generated, found.Length);
            _width = found._width;
            _height = found._height;
            _fps = found._fps;
            Effects = found.Effects;
        }

        public static Media CreateInstance(Project project, string path) => new Media(project, path);

        private void Init(ulong id, string path, string name, bool video, bool audio, bool generated, Timecode length)
        {
            _id = id;
            FilePath = path ?? "";
            _name = name ?? "";
            _generated = generated;
            Length = length ?? new Timecode();
            Streams = new MediaStreams();
            if (video)
            {
                Streams.Add(new VideoStream(this, Streams.Count));
            }
            if (audio)
            {
                Streams.Add(new AudioStream(this, Streams.Count));
            }
        }

        public string FilePath { get; private set; } = "";
        public string KeyString => _generated ? _name : FilePath;

        // Media.Title (Scripting API Summary): o nome da mídia, ou o do arquivo.
        public string Title
        {
            get
            {
                if (!string.IsNullOrEmpty(_name))
                {
                    return _name;
                }
                try
                {
                    return Path.GetFileName(FilePath ?? "");
                }
                catch
                {
                    return FilePath ?? "";
                }
            }
        }
        public Timecode Length { get; private set; } = new Timecode();
        public MediaStreams Streams { get; private set; } = new MediaStreams();
        // Media.Effects (VEGAS Pro Scripting API Summary): cadeia de efeitos da mídia.
        public Effects Effects { get; private set; } = new Effects();
        public bool HasVideo() => GetVideoStreamByIndex(0) != null;
        public bool HasAudio() => GetAudioStreamByIndex(0) != null;
        public bool IsGenerated() => _generated;
        public bool IsValid() => true;

        // Media.IsOffline (Scripting API Summary): o arquivo da mídia não está
        // no disco. Mídia gerada (texto, cor sólida) nunca fica offline.
        public bool IsOffline()
        {
            if (_generated || string.IsNullOrEmpty(FilePath))
            {
                return false;
            }
            try
            {
                return !File.Exists(FilePath);
            }
            catch
            {
                return true;
            }
        }

        // Media.ReplaceWith (Scripting API Summary): todo take que usa esta mídia
        // passa a usar a outra, no mesmo tipo de stream, com o mesmo offset, nome
        // e posição na lista (o take ativo continua ativo).
        public void ReplaceWith(Media replacement)
        {
            if (replacement is null)
            {
                throw new ArgumentNullException(nameof(replacement));
            }
            var project = Project.s_current;
            if (project == null || replacement == this)
            {
                return;
            }
            foreach (var track in project.Tracks)
            {
                foreach (var ev in track.Events)
                {
                    for (int i = 0; i < ev.Takes.Count; i++)
                    {
                        var old = ev.Takes[i];
                        if (old.Media != this)
                        {
                            continue;
                        }
                        var type = old.MediaStream?.MediaType ?? (ev.IsVideo() ? MediaType.Video : MediaType.Audio);
                        var nt = new Take(replacement.StreamFor(type), old.Name) { _event = ev, Offset = old.Offset };
                        bool wasActive = ReferenceEquals(ev.ActiveTake, old);
                        ev.Takes[i] = nt;
                        if (wasActive)
                        {
                            ev._active = nt;
                        }
                    }
                }
            }
        }

        public int StreamCount(MediaType type)
        {
            int n = 0;
            foreach (var s in Streams)
            {
                if (s.MediaType == type)
                {
                    n++;
                }
            }
            return n;
        }

        public VideoStream GetVideoStreamByIndex(int index) => ByIndex(MediaType.Video, index) as VideoStream;

        public AudioStream GetAudioStreamByIndex(int index) => ByIndex(MediaType.Audio, index) as AudioStream;

        private MediaStream ByIndex(MediaType type, int index)
        {
            int k = 0;
            foreach (var s in Streams)
            {
                if (s.MediaType == type)
                {
                    if (k == index)
                    {
                        return s;
                    }
                    k++;
                }
            }
            return null;
        }

        // stream do tipo pedido mesmo que a mídia não o declare (snapshot
        // inconsistente): o take continua apontando para a mesma mídia
        internal MediaStream StreamFor(MediaType type)
        {
            var s = ByIndex(type, 0);
            if (s != null)
            {
                return s;
            }
            return type == MediaType.Video ? new VideoStream(this, 0) : (MediaStream)new AudioStream(this, 0);
        }

        public override bool Equals(object that) => that is Media m && m._id == _id;
        public override int GetHashCode() => _id.GetHashCode();
        public static bool operator ==(Media a, Media b) => ReferenceEquals(a, b) || (a is not null && a.Equals(b));
        public static bool operator !=(Media a, Media b) => !(a == b);

        internal bool Matches(string key)
        {
            if (string.IsNullOrEmpty(key))
            {
                return false;
            }
            if (_generated)
            {
                return string.Equals(_name, key, StringComparison.Ordinal);
            }
            var cmp = OperatingSystem.IsWindows() ? StringComparison.OrdinalIgnoreCase : StringComparison.Ordinal;
            return string.Equals(Normalize(FilePath), Normalize(key), cmp);
        }

        private static string Normalize(string p)
        {
            try
            {
                return Path.GetFullPath(p);
            }
            catch
            {
                return p;
            }
        }
    }

    // Subclip (Scripting API Summary): trecho de uma mídia, que também é uma
    // Media. O Neoveg ainda não cria subclipes; o tipo existe para scripts
    // que os testam (media is Subclip) compilarem e rodarem.
    public sealed class Subclip : Media
    {
        // ids que não colidem com os do Neoveg (o subclipe só existe no script)
        private static ulong s_next = 0x8000_0000_0000_0000UL;

        internal long _start;

        // Subclip(path, start, length, reverse, name) e a versão com Project
        // (Scripting API Summary): trecho de uma mídia do projeto, que pode
        // tocar invertido. Usado como take, o Neoveg toca a mídia-mãe nesse
        // trecho (e inverte o evento se o take ativo for invertido). O subclipe
        // não fica no projeto depois do script.
        public Subclip(string mediaPath, Timecode start, Timecode length, bool reverse, string name)
            : this(Project.s_current, mediaPath, start, length, reverse, name) { }

        public Subclip(Project project, string mediaPath, Timecode start, Timecode length, bool reverse, string name)
            : base(SnapFor(project, mediaPath, length, name))
        {
            var parent = project?.MediaPool.Find(mediaPath) ?? project?.MediaPool.AddMedia(mediaPath);
            if (parent == null || parent is Subclip)
            {
                throw new ArgumentException("Subclip: a mídia '" + (mediaPath ?? "") + "' não está no projeto");
            }
            long st = start?._ticks ?? 0;
            long ln = length?._ticks ?? 0;
            if (st < 0 || ln <= 0 || st + ln > parent.Length._ticks)
            {
                throw new ArgumentOutOfRangeException(nameof(length), "Subclip: o trecho precisa ficar dentro da mídia");
            }
            ParentMedia = parent;
            IsReversed = reverse;
            _start = st;
            _width = parent._width;
            _height = parent._height;
            _fps = parent._fps;
            project.MediaPool.AddInternal(this);
        }

        private static MediaSnap SnapFor(Project project, string mediaPath, Timecode length, string name)
        {
            var parent = project?.MediaPool.Find(mediaPath);
            return new MediaSnap
            {
                id = s_next++,
                path = mediaPath,
                name = name ?? "",
                has_video = parent?.HasVideo() ?? true,
                has_audio = parent?.HasAudio() ?? true,
                length = length?._ticks ?? 0,
            };
        }

        public Media ParentMedia { get; }
        public bool IsReversed { get; }
        public Timecode Start => Timecode.FromTicks(_start);
    }

    public sealed class MediaPool : IEnumerable<Media>
    {
        private readonly List<Media> _items = new List<Media>();
        internal Project _owner;
        internal MediaPool() { }
        internal void AddInternal(Media m) => _items.Add(m);
        internal void ClearInternal() => _items.Clear();
        internal Media ById(ulong id) => _items.Find(m => m._id == id);
        public int Count => _items.Count;
        public bool IsReadOnly => true;
        public Media this[object key] => key is string s ? Find(s) : null;
        public Media Find(string path) => _items.Find(m => m.Matches(path));
        public bool Contains(object key) => key is string s && Find(s) != null;

        public Media AddMedia(string path) => AddMedia(path, false);

        public Media AddMedia(string path, bool addToSelectedBin)
        {
            var found = Find(path);
            if (found != null)
            {
                return found;
            }
            if (_owner == null)
            {
                throw new NotSupportedException("MediaPool.AddMedia: mídia sem projeto ('" + (path ?? "") + "')");
            }
            return _owner.ImportMedia(path);
        }

        public IEnumerator<Media> GetEnumerator() => _items.GetEnumerator();
        IEnumerator IEnumerable.GetEnumerator() => GetEnumerator();
    }

    // Take (Scripting API Summary: Take). Length é a duração do evento (o
    // trecho usado); AvailableLength é o que resta na mídia depois de Offset.
    public sealed class Take
    {
        public static bool operator ==(Take a, Take b) => ReferenceEquals(a, b);
        public static bool operator !=(Take a, Take b) => !ReferenceEquals(a, b);
        public override bool Equals(object obj) => ReferenceEquals(this, obj);
        public override int GetHashCode() => System.Runtime.CompilerServices.RuntimeHelpers.GetHashCode(this);
        internal TrackEvent _event;

        internal Take(MediaStream stream, string name)
        {
            MediaStream = stream;
            Name = name ?? "";
        }

        // new Take(MediaStream) (Scripting API Summary): entra num evento com
        // TrackEvent.Takes.Add ou AddTake.
        public Take(MediaStream stream) : this(stream, null)
        {
            if (stream is null || stream.Parent is null)
            {
                throw new ArgumentNullException(nameof(stream));
            }
        }

        public Media Media => MediaStream?.Parent;
        public MediaStream MediaStream { get; }
        public string MediaPath => Media?.FilePath ?? "";
        public string Name { get; set; } = "";
        public int StreamIndex => MediaStream?.Index ?? -1;
        public Timecode Offset { get; set; } = new Timecode();
        public Timecode Length => _event?.Length ?? new Timecode();

        public Timecode AvailableLength
        {
            get
            {
                var len = Media?.Length ?? new Timecode();
                var off = Offset ?? new Timecode();
                return len > off ? len - off : new Timecode();
            }
        }

        public bool IsActive => _event != null && ReferenceEquals(_event.ActiveTake, this);
        public int Index => _event == null ? -1 : _event.Takes.IndexOf(this);
        public bool IsValid() => _event != null && _event.Takes.Contains(this);
    }

    // Takes (Scripting API Summary): remover um take muda o Index dos
    // seguintes, como no VEGAS.
    public sealed class Takes : BaseList<Take>
    {
        private readonly TrackEvent _owner;
        internal Takes(TrackEvent owner) { _owner = owner; }

        // o take passa a pertencer ao evento (Length, IsActive, Index)
        public new void Add(Take take)
        {
            if (take is null)
            {
                throw new ArgumentNullException(nameof(take));
            }
            take._event = _owner;
            base.Add(take);
        }
    }

    // TrackEvent / VideoEvent / AudioEvent (Scripting API Summary). Eventos novos
    // nascem por VideoTrack.AddVideoEvent / AudioTrack.AddAudioEvent e
    // precisam de um take (AddTake) com mídia do projeto: um evento sem take
    // recusa o script. Os construtores são internos.
    public abstract class TrackEvent
    {
        // TrackEvent.Group / IsGrouped (Scripting API Summary): o grupo do
        // projeto que contém este evento.
        public TrackEventGroup Group
        {
            get
            {
                var p = Project.s_current;
                if (p == null)
                {
                    return null;
                }
                foreach (var g in p.TrackEventGroups)
                {
                    if (g != null && g.Contains(this))
                    {
                        return g;
                    }
                }
                return null;
            }
        }
        public bool IsGrouped => Group != null;
        public static bool operator ==(TrackEvent a, TrackEvent b) => ReferenceEquals(a, b);
        public static bool operator !=(TrackEvent a, TrackEvent b) => !ReferenceEquals(a, b);
        public override bool Equals(object obj) => ReferenceEquals(this, obj);
        public override int GetHashCode() => System.Runtime.CompilerServices.RuntimeHelpers.GetHashCode(this);
        internal ulong _id;
        internal Track _track;
        public string Name { get; set; } = "";
        public Timecode Start { get; set; } = new Timecode();
        public Timecode Length { get; set; } = new Timecode();
        public Timecode End
        {
            get => Start + Length;
            set => Length = value - Start;
        }
        public bool Mute { get; set; }
        public bool Locked { get; set; }
        public bool Selected { get; set; }
        public Fade FadeIn { get; } = new Fade();
        public Fade FadeOut { get; } = new Fade();
        public int Index => _track == null ? -1 : _track.Events.IndexOf(this);
        public Track Track
        {
            get => _track;
            set
            {
                if (ReferenceEquals(value, _track))
                {
                    return;
                }
                _track?.Events.Remove(this);
                value?.Events.Add(this);
                _track = value;
            }
        }
        internal TrackEvent() { Takes = new Takes(this); }
        internal bool _isNew;
        internal Take _active;
        public Takes Takes { get; }

        // cópia de um evento do projeto (Split/Copy): id de origem, deslocamento do
        // conteúdo e o snapshot original da origem
        internal ulong _copyOf;
        internal long _shift;
        internal EventSnap _snap;
        internal ulong _rateNum = 1;
        internal ulong _rateDen = 1;

        // TrackEvent.PlaybackRate (Scripting API Summary): velocidade de reprodução,
        // de 0 (exclusive) a 4. Guardada como razão exata (1/10000).
        public double PlaybackRate
        {
            get => _rateDen == 0 ? 1.0 : (double)_rateNum / _rateDen;
            set
            {
                if (double.IsNaN(value) || value <= 0.0 || value > 4.0)
                {
                    throw new ArgumentOutOfRangeException(nameof(value), "PlaybackRate: entre 0 (exclusive) e 4");
                }
                ulong num = (ulong)Math.Round(value * 10000.0);
                ulong den = 10000;
                ulong g = Gcd(num, den);
                _rateNum = num / g;
                _rateDen = den / g;
            }
        }

        // TrackEvent.AdjustPlaybackRate (Scripting API Summary): com adjustLength a
        // duração muda para tocar o mesmo trecho da mídia.
        public void AdjustPlaybackRate(double rate, bool adjustLength)
        {
            ulong oldNum = _rateNum, oldDen = _rateDen;
            PlaybackRate = rate;
            if (adjustLength)
            {
                // len * old / new, em inteiros
                var len = new BigInteger(Length._ticks) * oldNum * _rateDen;
                var div = new BigInteger(oldDen) * _rateNum;
                Length = Timecode.FromTicks((long)(div.IsZero ? new BigInteger(Length._ticks) : len / div));
            }
        }

        private static ulong Gcd(ulong a, ulong b)
        {
            while (b != 0)
            {
                (a, b) = (b, a % b);
            }
            return a == 0 ? 1 : a;
        }

        // TrackEvent.Split (Scripting API Summary): divide o evento em `offset` (a
        // partir do início dele) e devolve a parte da direita, que fica logo depois
        // na trilha. Como no programa: o fade de saída fica na direita e o de
        // entrada na esquerda, e o take da direita começa mais adiante na mídia.
        public TrackEvent Split(Timecode offset)
        {
            long d = offset?._ticks ?? 0;
            long len = Length._ticks;
            if (d <= 0 || d >= len)
            {
                throw new ArgumentOutOfRangeException(nameof(offset), "Split: o ponto precisa ficar dentro do evento");
            }
            if (_track == null)
            {
                throw new InvalidOperationException("Split: o evento não está numa trilha");
            }
            if (Locked)
            {
                throw new InvalidOperationException("Split: o evento está travado");
            }
            var right = CloneEvent(d);
            right.Start = Timecode.FromTicks(Start._ticks + d);
            right.Length = Timecode.FromTicks(len - d);
            right.FadeOut.Length = FadeOut.Length;
            right.FadeIn.Length = new Timecode();
            long media = (long)(new BigInteger(d) * _rateNum / _rateDen);
            foreach (var t in right.Takes)
            {
                t.Offset = Timecode.FromTicks(t.Offset._ticks + media);
            }
            Length = Timecode.FromTicks(d);
            FadeOut.Length = new Timecode();
            if (FadeIn.Length._ticks > d)
            {
                FadeIn.Length = Timecode.FromTicks(d);
            }
            if (right.FadeOut.Length._ticks > len - d)
            {
                right.FadeOut.Length = Timecode.FromTicks(len - d);
            }
            right._track = _track;
            _track.Events.Insert(_track.Events.IndexOf(this) + 1, right);
            return right;
        }

        // TrackEvent.Copy (Scripting API Summary): cópia do evento em outra trilha
        // do mesmo tipo (ou na mesma), começando em `start`.
        public TrackEvent Copy(Track destination, Timecode start)
        {
            if (destination is null)
            {
                throw new ArgumentNullException(nameof(destination));
            }
            if (destination.IsVideo() != IsVideo())
            {
                throw new ArgumentException("Copy: a trilha precisa ser do mesmo tipo do evento");
            }
            var c = CloneEvent(0);
            c.Start = start ?? new Timecode();
            c.Length = Length;
            c.FadeIn.Length = FadeIn.Length;
            c.FadeOut.Length = FadeOut.Length;
            c._track = destination;
            destination.Events.Add(c);
            return c;
        }

        // Cópia com o conteúdo deslocado `shift` ticks (0 = cópia inteira).
        private TrackEvent CloneEvent(long shift)
        {
            TrackEvent c = IsVideo() ? new VideoEvent() : new AudioEvent();
            c._isNew = true;
            if (_copyOf != 0)
            {
                c._copyOf = _copyOf;
                c._shift = _shift + shift;
                c._snap = _snap;
            }
            else if (!_isNew && _id != 0)
            {
                c._copyOf = _id;
                c._shift = shift;
                c._snap = _snap;
            }
            c.Name = Name;
            c.Mute = Mute;
            c.Locked = Locked;
            c._rateNum = _rateNum;
            c._rateDen = _rateDen;
            foreach (var t in Takes)
            {
                var nt = new Take(t.MediaStream, t.Name) { Offset = t.Offset };
                c.Takes.Add(nt);
                if (ReferenceEquals(t, ActiveTake))
                {
                    c._active = nt;
                }
            }
            foreach (var fx in Effects)
            {
                var nf = new Effect(fx.PlugIn) { _id = fx._id, Bypass = fx.Bypass, Preset = fx.Preset };
                var typed = JsonSerializer.Deserialize<List<OfxParamSnap>>(JsonSerializer.Serialize(fx.CurrentOfx()));
                foreach (var tp in typed)
                {
                    foreach (var k in tp.keys ?? new List<OfxKeySnap>())
                    {
                        k.time -= shift;
                    }
                }
                nf._ofxSnap = typed;
                if (fx.OfxChanged)
                {
                    // mudanças do script na origem vão junto na cópia
                    _ = nf.OFXEffect;
                    nf.MarkOfxChanged();
                }
                foreach (var prm in fx.Parameters)
                {
                    nf.Parameters.Add(new EffectParameter
                    {
                        Name = prm.Name, Value = prm.Value, Min = prm.Min, Max = prm.Max, DefaultValue = prm.DefaultValue,
                    });
                }
                foreach (var k in fx.Keyframes)
                {
                    nf.Keyframes.Add(new EffectKeyframe(Timecode.FromTicks(k.Time._ticks - shift), k.Preset, k.Curve));
                }
                c.Effects.Add(nf);
            }
            foreach (var env in Envelopes)
            {
                var ne = new Envelope(env.Type, false);
                foreach (var pt in env.Points)
                {
                    ne.Points.Add(new EnvelopePoint(Timecode.FromTicks(pt.X._ticks - shift), pt.Y, pt.Curve));
                }
                c.Envelopes.Add(ne);
            }
            if (this is AudioEvent srcAudio && c is AudioEvent dstAudio)
            {
                dstAudio.Channels = srcAudio.Channels;
            }
            if (this is VideoEvent srcVideo && c is VideoEvent dstVideo)
            {
                dstVideo.MaintainAspectRatio = srcVideo.MaintainAspectRatio;
                dstVideo.VideoMotion.ScaleToFill = srcVideo.VideoMotion.ScaleToFill;
                dstVideo.VideoMotion.Keyframes.ClearLoaded();
                foreach (var k in srcVideo.VideoMotion.Keyframes)
                {
                    dstVideo.VideoMotion.Keyframes.AddLoaded(k.CloneShifted(shift));
                }
                dstVideo.VideoMotion._dirty = srcVideo.VideoMotion._dirty;
            }
            return c;
        }

        // TrackEvent.MediaType (Scripting API Summary): vídeo ou áudio.
        public MediaType MediaType => IsVideo() ? MediaType.Video : MediaType.Audio;

        // ActiveTake: se o take ativo saiu da lista, o primeiro que sobrou
        // passa a ser o ativo.
        public Take ActiveTake
        {
            get
            {
                if (_active != null && Takes.Contains(_active))
                {
                    return _active;
                }
                return Takes.Count > 0 ? Takes[0] : null;
            }
            set
            {
                if (value == null || !Takes.Contains(value))
                {
                    throw new ArgumentException("ActiveTake: o take não pertence a este evento");
                }
                _active = value;
            }
        }

        // VideoEvent.Effects / AudioEvent.Effects (Scripting API Summary).
        public Effects Effects { get; } = new Effects();
        // TrackEvent.Envelopes / VideoEvent.Envelopes / AudioEvent.Envelopes (Scripting API Summary).
        public Envelopes Envelopes { get; } = new Envelopes();

        public Take AddTake(MediaStream mediaStream) => AddTake(mediaStream, true, null);

        public Take AddTake(MediaStream mediaStream, bool makeActive) => AddTake(mediaStream, makeActive, null);

        public Take AddTake(MediaStream mediaStream, bool makeActive, string name)
        {
            if (mediaStream is null || mediaStream.Parent is null)
            {
                throw new ArgumentNullException(nameof(mediaStream));
            }
            var want = IsVideo() ? MediaType.Video : MediaType.Audio;
            if (mediaStream.MediaType != want)
            {
                throw new ArgumentException("AddTake: o stream precisa ser do mesmo tipo do evento (vídeo ou áudio)");
            }
            var t = new Take(mediaStream, name) { _event = this };
            Takes.Add(t);
            if (makeActive || Takes.Count == 1)
            {
                _active = t;
            }
            return t;
        }
        public abstract bool IsAudio();
        public abstract bool IsVideo();
        public bool IsValid() => _track != null;
    }

    // ChannelRemapping (Scripting API Summary): remapeamento estéreo de eventos de áudio.
    public enum ChannelRemapping
    {
        None,
        DisableLeft,
        DisableRight,
        MuteLeft,
        MuteRight,
        Mono,
        Swap
    }

    // VideoKeyframeType, VideoMotionVertex, VideoMotionBounds, VideoMotionKeyframe,
    // VideoMotionKeyframes e VideoMotion (Scripting API Summary: Event Pan/Crop).
    public enum VideoKeyframeType
    {
        Linear,
        Fast,
        Slow,
        Smooth,
        Sharp,
        Hold
    }

    public struct VideoMotionVertex
    {
        public float X;
        public float Y;

        public VideoMotionVertex(float x, float y)
        {
            X = x;
            Y = y;
        }

        public static bool operator ==(VideoMotionVertex a, VideoMotionVertex b) => a.X == b.X && a.Y == b.Y;
        public static bool operator !=(VideoMotionVertex a, VideoMotionVertex b) => !(a == b);
        public override bool Equals(object obj) => obj is VideoMotionVertex v && this == v;
        public override int GetHashCode() => HashCode.Combine(X, Y);
        public override string ToString() => string.Format("({0}, {1})", X, Y);
    }

    public sealed class VideoMotionBounds
    {
        public VideoMotionVertex TopLeft { get; set; }
        public VideoMotionVertex TopRight { get; set; }
        public VideoMotionVertex BottomRight { get; set; }
        public VideoMotionVertex BottomLeft { get; set; }

        public VideoMotionBounds(VideoMotionVertex topLeft, VideoMotionVertex topRight, VideoMotionVertex bottomRight, VideoMotionVertex bottomLeft)
        {
            TopLeft = topLeft;
            TopRight = topRight;
            BottomRight = bottomRight;
            BottomLeft = bottomLeft;
        }

        public VideoMotionBounds(float topLeftX, float topLeftY, float topRightX, float topRightY, float bottomRightX, float bottomRightY, float bottomLeftX, float bottomLeftY)
            : this(
                new VideoMotionVertex(topLeftX, topLeftY),
                new VideoMotionVertex(topRightX, topRightY),
                new VideoMotionVertex(bottomRightX, bottomRightY),
                new VideoMotionVertex(bottomLeftX, bottomLeftY))
        {
        }

        public float Width
        {
            get
            {
                float dx = TopRight.X - TopLeft.X;
                float dy = TopRight.Y - TopLeft.Y;
                return (float)Math.Sqrt(dx * dx + dy * dy);
            }
        }

        public float Height
        {
            get
            {
                float dx = BottomLeft.X - TopLeft.X;
                float dy = BottomLeft.Y - TopLeft.Y;
                return (float)Math.Sqrt(dx * dx + dy * dy);
            }
        }
    }

    public sealed class VideoMotionKeyframe
    {
        internal VideoMotion _owner;
        private Timecode _position = new Timecode();
        private VideoKeyframeType _type = VideoKeyframeType.Smooth;
        internal float _cx = 0.5f;
        internal float _cy = 0.5f;
        internal float _size = 1.0f;
        internal float _rotDeg = 0.0f;
        internal float _ratio = 1.0f;
        internal bool _flipH;
        internal bool _flipV;
        internal float _smoothness;
        private readonly float _frameW;
        private readonly float _frameH;

        public VideoMotionKeyframe(Timecode position) : this(Project.s_current, position) { }

        public VideoMotionKeyframe(Project project, Timecode position)
        {
            _position = position ?? new Timecode();
            _frameW = project != null && project.Video.Width > 0 ? project.Video.Width : 1920f;
            _frameH = project != null && project.Video.Height > 0 ? project.Video.Height : 1080f;
        }

        internal static VideoMotionKeyframe FromSnap(Project project, PanCropKeySnap s)
        {
            var kf = new VideoMotionKeyframe(project, Timecode.FromTicks(s.t))
            {
                _cx = float.IsFinite(s.cx) ? s.cx : 0.5f,
                _cy = float.IsFinite(s.cy) ? s.cy : 0.5f,
                _size = float.IsFinite(s.size) && s.size > 0f ? s.size : 1.0f,
                _rotDeg = float.IsFinite(s.rot) ? s.rot : 0.0f,
                _ratio = float.IsFinite(s.ratio) && s.ratio > 0f ? s.ratio : 1.0f,
                _flipH = s.flip_h,
                _flipV = s.flip_v,
                _smoothness = float.IsFinite(s.smoothness) ? Math.Clamp(s.smoothness, 0f, 100f) : 0f,
                _type = Enum.TryParse<VideoKeyframeType>(s.curve ?? "", out var t) ? t : VideoKeyframeType.Smooth,
            };
            return kf;
        }

        internal VideoMotionKeyframe CloneShifted(long shift)
        {
            return new VideoMotionKeyframe(Project.s_current, Timecode.FromTicks(Math.Max(0, (_position?._ticks ?? 0) - shift)))
            {
                _cx = _cx,
                _cy = _cy,
                _size = _size,
                _rotDeg = _rotDeg,
                _ratio = _ratio,
                _flipH = _flipH,
                _flipV = _flipV,
                _smoothness = _smoothness,
                _type = _type,
            };
        }

        internal PanCropKeySnap ToSnap() => new PanCropKeySnap
        {
            t = _position?._ticks ?? 0,
            cx = _cx,
            cy = _cy,
            size = _size,
            rot = _rotDeg,
            ratio = _ratio,
            flip_h = _flipH,
            flip_v = _flipV,
            smoothness = _smoothness,
            curve = _type.ToString(),
        };

        private float FrameW => _frameW > 0f ? _frameW : 1920f;
        private float FrameH => _frameH > 0f ? _frameH : 1080f;

        private void MarkDirty()
        {
            if (_owner != null)
            {
                _owner._dirty = true;
            }
        }

        private static void CheckFinite(VideoMotionVertex v, string name)
        {
            if (!float.IsFinite(v.X) || !float.IsFinite(v.Y))
            {
                throw new ArgumentOutOfRangeException(name, "coordenada não finita");
            }
        }

        public Timecode Position
        {
            get => _position;
            set
            {
                _position = value ?? new Timecode();
                MarkDirty();
            }
        }

        public VideoKeyframeType Type
        {
            get => _type;
            set
            {
                _type = value;
                MarkDirty();
            }
        }

        public float Smoothness
        {
            get => _smoothness;
            set
            {
                if (!float.IsFinite(value))
                {
                    throw new ArgumentOutOfRangeException(nameof(value), "Smoothness não finito");
                }
                _smoothness = Math.Clamp(value, 0f, 100f);
                MarkDirty();
            }
        }

        // Em radianos, como na VEGAS Pro Scripting API Summary.
        public double Rotation
        {
            get => _rotDeg * Math.PI / 180.0;
            set
            {
                if (!double.IsFinite(value))
                {
                    throw new ArgumentOutOfRangeException(nameof(value), "Rotation não finito");
                }
                _rotDeg = (float)(value * 180.0 / Math.PI);
                MarkDirty();
            }
        }

        public VideoMotionVertex Center
        {
            get => new VideoMotionVertex(_cx * FrameW, _cy * FrameH);
            set
            {
                CheckFinite(value, nameof(value));
                _cx = value.X / FrameW;
                _cy = value.Y / FrameH;
                MarkDirty();
            }
        }

        private VideoMotionVertex Corner(float sx, float sy)
        {
            float hw = FrameW * _size * 0.5f;
            float hh = FrameH * _size * _ratio * 0.5f;
            float lx = sx * hw;
            float ly = sy * hh;
            double rad = _rotDeg * Math.PI / 180.0;
            float sn = (float)Math.Sin(rad);
            float cs = (float)Math.Cos(rad);
            return new VideoMotionVertex(
                _cx * FrameW + lx * cs - ly * sn,
                _cy * FrameH + lx * sn + ly * cs);
        }

        public VideoMotionVertex TopLeft => Corner(-1f, -1f);
        public VideoMotionVertex TopRight => Corner(1f, -1f);
        public VideoMotionVertex BottomRight => Corner(1f, 1f);
        public VideoMotionVertex BottomLeft => Corner(-1f, 1f);

        public VideoMotionBounds Bounds
        {
            get => new VideoMotionBounds(TopLeft, TopRight, BottomRight, BottomLeft);
            set
            {
                if (value == null)
                {
                    throw new ArgumentNullException(nameof(value));
                }
                CheckFinite(value.TopLeft, nameof(value));
                CheckFinite(value.TopRight, nameof(value));
                CheckFinite(value.BottomRight, nameof(value));
                CheckFinite(value.BottomLeft, nameof(value));
                float exX = value.TopRight.X - value.TopLeft.X;
                float exY = value.TopRight.Y - value.TopLeft.Y;
                float eyX = value.BottomLeft.X - value.TopLeft.X;
                float eyY = value.BottomLeft.Y - value.TopLeft.Y;
                float w = (float)Math.Sqrt(exX * exX + exY * exY);
                float h = (float)Math.Sqrt(eyX * eyX + eyY * eyY);
                if (!float.IsFinite(w) || !float.IsFinite(h) || w <= 0f || h <= 0f)
                {
                    throw new ArgumentOutOfRangeException(nameof(value), "Bounds com largura ou altura inválida");
                }
                float cxPx = (value.TopLeft.X + value.TopRight.X + value.BottomRight.X + value.BottomLeft.X) * 0.25f;
                float cyPx = (value.TopLeft.Y + value.TopRight.Y + value.BottomRight.Y + value.BottomLeft.Y) * 0.25f;
                _cx = cxPx / FrameW;
                _cy = cyPx / FrameH;
                _size = Math.Clamp(w / FrameW, 0.001f, 10.0f);
                _ratio = Math.Clamp(h / (FrameH * _size), 0.01f, 100.0f);
                _rotDeg = (float)(Math.Atan2(exY, exX) * 180.0 / Math.PI);
                MarkDirty();
            }
        }

        public void MoveBy(VideoMotionVertex delta)
        {
            CheckFinite(delta, nameof(delta));
            _cx += delta.X / FrameW;
            _cy += delta.Y / FrameH;
            MarkDirty();
        }

        public void ScaleBy(VideoMotionVertex factor)
        {
            CheckFinite(factor, nameof(factor));
            if (factor.X <= 0f || factor.Y <= 0f)
            {
                throw new ArgumentOutOfRangeException(nameof(factor), "ScaleBy exige fatores positivos");
            }
            float newSize = Math.Clamp(_size * factor.X, 0.001f, 10.0f);
            float newHNorm = _size * _ratio * factor.Y;
            _size = newSize;
            _ratio = Math.Clamp(newHNorm / newSize, 0.01f, 100.0f);
            MarkDirty();
        }

        public void RotateBy(double deltaRadians)
        {
            if (!double.IsFinite(deltaRadians))
            {
                throw new ArgumentOutOfRangeException(nameof(deltaRadians), "RotateBy exige ângulo finito");
            }
            _rotDeg += (float)(deltaRadians * 180.0 / Math.PI);
            MarkDirty();
        }

        public bool IsValid() => _owner != null && _owner.Keyframes.Contains(this);
    }

    public sealed class VideoMotionKeyframes : Collection<VideoMotionKeyframe>
    {
        private readonly VideoMotion _owner;

        internal VideoMotionKeyframes(VideoMotion owner)
        {
            _owner = owner;
        }

        internal void AddLoaded(VideoMotionKeyframe item)
        {
            item._owner = _owner;
            base.InsertItem(Count, item);
        }

        internal void ClearLoaded()
        {
            foreach (var k in this)
            {
                k._owner = null;
            }
            base.ClearItems();
        }

        protected override void InsertItem(int index, VideoMotionKeyframe item)
        {
            if (item is null)
            {
                throw new ArgumentNullException(nameof(item));
            }
            item._owner = _owner;
            _owner._dirty = true;
            base.InsertItem(index, item);
        }

        protected override void SetItem(int index, VideoMotionKeyframe item)
        {
            if (item is null)
            {
                throw new ArgumentNullException(nameof(item));
            }
            this[index]._owner = null;
            item._owner = _owner;
            _owner._dirty = true;
            base.SetItem(index, item);
        }

        protected override void RemoveItem(int index)
        {
            this[index]._owner = null;
            _owner._dirty = true;
            base.RemoveItem(index);
        }

        protected override void ClearItems()
        {
            foreach (var k in this)
            {
                k._owner = null;
            }
            _owner._dirty = true;
            base.ClearItems();
        }
    }

    public sealed class VideoMotion
    {
        internal bool _dirty;
        public bool ScaleToFill { get; set; } = true;
        public VideoMotionKeyframes Keyframes { get; }

        internal VideoMotion()
        {
            Keyframes = new VideoMotionKeyframes(this);
        }
    }

    public sealed class VideoEvent : TrackEvent
    {
        public static bool operator ==(VideoEvent a, VideoEvent b) => ReferenceEquals(a, b);
        public static bool operator !=(VideoEvent a, VideoEvent b) => !ReferenceEquals(a, b);
        public override bool Equals(object obj) => ReferenceEquals(this, obj);
        public override int GetHashCode() => System.Runtime.CompilerServices.RuntimeHelpers.GetHashCode(this);
        internal VideoEvent()
        {
            VideoMotion = new VideoMotion();
            VideoMotion.Keyframes.AddLoaded(new VideoMotionKeyframe(Project.s_current, new Timecode()));
        }
        public bool MaintainAspectRatio { get; set; } = true;
        public VideoMotion VideoMotion { get; }
        public override bool IsAudio() => false;
        public override bool IsVideo() => true;
    }

    public sealed class AudioEvent : TrackEvent
    {
        public static bool operator ==(AudioEvent a, AudioEvent b) => ReferenceEquals(a, b);
        public static bool operator !=(AudioEvent a, AudioEvent b) => !ReferenceEquals(a, b);
        public override bool Equals(object obj) => ReferenceEquals(this, obj);
        public override int GetHashCode() => System.Runtime.CompilerServices.RuntimeHelpers.GetHashCode(this);
        internal AudioEvent() { }
        public ChannelRemapping Channels { get; set; } = ChannelRemapping.None;
        public override bool IsAudio() => true;
        public override bool IsVideo() => false;
    }

    // TrackEvents (Scripting API Summary: coleção de eventos da trilha).
    public sealed class TrackEvents : BaseList<TrackEvent>
    {
        internal TrackEvents() { }
    }

    public class Track
    {
        public static bool operator ==(Track a, Track b) => ReferenceEquals(a, b);
        public static bool operator !=(Track a, Track b) => !ReferenceEquals(a, b);
        public override bool Equals(object obj) => ReferenceEquals(this, obj);
        public override int GetHashCode() => System.Runtime.CompilerServices.RuntimeHelpers.GetHashCode(this);
        internal int _origIndex = -1;
        public int Index { get; internal set; }
        public string Name { get; set; } = "";
        public bool Mute { get; set; }
        public bool Solo { get; set; }
        public bool Selected { get; set; }
        public TrackEvents Events { get; } = new TrackEvents();
        // Track.Effects / Track.Envelopes (Scripting API Summary).
        public Effects Effects { get; } = new Effects();
        public Envelopes Envelopes { get; } = new Envelopes();
        public virtual bool IsVideo() => false;
        public virtual bool IsAudio() => false;
        // Track.IsValid (Scripting API Summary: Track): está no projeto.
        internal Project _project;
        public bool IsValid() => _project != null && _project.Tracks.Contains(this);
    }

    public sealed class VideoTrack : Track
    {
        public static bool operator ==(VideoTrack a, VideoTrack b) => ReferenceEquals(a, b);
        public static bool operator !=(VideoTrack a, VideoTrack b) => !ReferenceEquals(a, b);
        public override bool Equals(object obj) => ReferenceEquals(this, obj);
        public override int GetHashCode() => System.Runtime.CompilerServices.RuntimeHelpers.GetHashCode(this);
        public override bool IsVideo() => true;

        // VideoTrack.AddVideoEvent (Scripting API Summary).
        public VideoEvent AddVideoEvent() => AddVideoEvent(new Timecode(), new Timecode());

        public VideoEvent AddVideoEvent(Timecode start, Timecode length)
        {
            var ev = new VideoEvent { _isNew = true, _track = this };
            ev.Start = start ?? new Timecode();
            ev.Length = length ?? new Timecode();
            Events.Add(ev);
            return ev;
        }
    }

    public sealed class AudioTrack : Track
    {
        public static bool operator ==(AudioTrack a, AudioTrack b) => ReferenceEquals(a, b);
        public static bool operator !=(AudioTrack a, AudioTrack b) => !ReferenceEquals(a, b);
        public override bool Equals(object obj) => ReferenceEquals(this, obj);
        public override int GetHashCode() => System.Runtime.CompilerServices.RuntimeHelpers.GetHashCode(this);
        public override bool IsAudio() => true;

        // AudioTrack.AddAudioEvent (Scripting API Summary).
        public AudioEvent AddAudioEvent() => AddAudioEvent(new Timecode(), new Timecode());

        public AudioEvent AddAudioEvent(Timecode start, Timecode length)
        {
            var ev = new AudioEvent { _isNew = true, _track = this };
            ev.Start = start ?? new Timecode();
            ev.Length = length ?? new Timecode();
            Events.Add(ev);
            return ev;
        }
    }

    // CurveType, EnvelopeType, PlugInNode, Effect(s), EnvelopePoint(s) e
    // Envelope(s): nomes e comportamento da VEGAS Pro Scripting API Summary
    // (documentação pública da MAGIX). O Neoveg tem os envelopes Volume e Pan
    // (áudio), Composite e FadeToColor (vídeo); os outros tipos compilam, mas
    // recusam o script ao aplicar, com o nome do tipo.
    public enum CurveType
    {
        Invalid,
        Sharp,
        Slow,
        None,
        Linear,
        Fast,
        Smooth
    }

    public enum EnvelopeType
    {
        Volume,
        Pan,
        BusA,
        BusB,
        BusC,
        BusD,
        BusE,
        BusF,
        BusG,
        BusH,
        BusI,
        BusJ,
        BusK,
        BusL,
        BusM,
        BusN,
        BusO,
        BusP,
        BusQ,
        BusR,
        BusS,
        BusT,
        BusU,
        BusV,
        BusW,
        BusX,
        BusY,
        BusZ,
        Composite,
        FadeToColor,
        Mute,
        MotionBlurLength,
        VideoSupersampling,
        FX1,
        FX2,
        FX3,
        FX4,
        FX5,
        FX6,
        FX7,
        FX8,
        FX9,
        FX10,
        FX11,
        FX12,
        FX13,
        FX14,
        FX15,
        FX16,
        FX17,
        FX18,
        FX19,
        FX20,
        FX21,
        FX22,
        FX23,
        FX24,
        FX25,
        FX26,
        FX27,
        FX28,
        FX29,
        FX30,
        FX31,
        FX32,
        PanY,
        PanSmoothness,
        PanCenter,
        TransitionProgress,
        Fade,
        Velocity,
        AutomationMin,
        AutomationMax
    }

    // Nó da árvore de plug-ins (Vegas.VideoFX / Vegas.AudioFX). Os efeitos
    // nativos do Neoveg têm UniqueID igual ao identificador interno (ex.:
    // "GaussianBlur"); FindChildByName aceita o nome mostrado ou o UniqueID.
    // OFXBase e OFXPlugIn (Scripting API Summary). EffectType ficou de fora: a
    // documentação não descreve o enum OFXEffectType.
    public abstract class OFXBase
    {
        public string Label { get; internal set; } = "";
        public string Grouping { get; internal set; } = "";
        public string PlugInPath { get; internal set; } = "";
        public Version Version { get; internal set; } = new Version(1, 0);
        public bool Equals(OFXBase that) => ReferenceEquals(this, that);
        public override bool Equals(object that) => ReferenceEquals(this, that);
        public override int GetHashCode() => System.Runtime.CompilerServices.RuntimeHelpers.GetHashCode(this);
    }

    public sealed class OFXPlugIn : OFXBase
    {
        internal OFXPlugIn() { }
        public bool Equals(OFXPlugIn that) => ReferenceEquals(this, that);
        public override bool Equals(object that) => ReferenceEquals(this, that);
        public override int GetHashCode() => System.Runtime.CompilerServices.RuntimeHelpers.GetHashCode(this);
        public static bool operator ==(OFXPlugIn a, OFXPlugIn b) => ReferenceEquals(a, b);
        public static bool operator !=(OFXPlugIn a, OFXPlugIn b) => !ReferenceEquals(a, b);
    }

    public sealed class PlugInNode : IEnumerable<PlugInNode>
    {
        public static bool operator ==(PlugInNode a, PlugInNode b) => ReferenceEquals(a, b);
        public static bool operator !=(PlugInNode a, PlugInNode b) => !ReferenceEquals(a, b);
        public override bool Equals(object obj) => ReferenceEquals(this, obj);
        public override int GetHashCode() => System.Runtime.CompilerServices.RuntimeHelpers.GetHashCode(this);
        internal readonly List<PlugInNode> _children = new List<PlugInNode>();
        public string Name { get; internal set; } = "";
        public string UniqueID { get; internal set; } = "";
        public string Group { get; internal set; } = "";
        public string Info => Name;
        public bool IsVideo { get; internal set; }
        public bool IsAudio { get; internal set; }
        public bool IsOFX { get; internal set; }
        public bool IsContainer => _children.Count > 0;
        public bool IsFixedSize => true;
        public bool IsReadOnly => true;
        public bool CanCreateSubnodes => false;
        public bool IsDisabled => false;
        public bool IsPackage => false;
        public bool IsAutomatable => false;
        // PlugInNode.OFXPlugIn (Scripting API Summary): o plug-in OFX deste nó
        private OFXPlugIn _ofx;
        public OFXPlugIn OFXPlugIn => !IsOFX ? null : _ofx ??= new OFXPlugIn { Label = Name, Grouping = Group };
        // PlugInNode.Presets (Scripting API Summary). Vazio: o Neoveg ainda não
        // lista os presets dos plug-ins para os scripts.
        public EffectPresets Presets { get; } = new EffectPresets();
        public PlugInNode GetChild(int index) => index >= 0 && index < _children.Count ? _children[index] : null;

        public PlugInNode FindChildByName(string name)
        {
            if (string.IsNullOrWhiteSpace(name))
            {
                return null;
            }
            foreach (var c in _children)
            {
                if (string.Equals(c.Name, name.Trim(), StringComparison.OrdinalIgnoreCase)
                    || string.Equals(c.UniqueID, name.Trim(), StringComparison.OrdinalIgnoreCase))
                {
                    return c;
                }
                var deep = c.FindChildByName(name);
                if (deep != null)
                {
                    return deep;
                }
            }
            return null;
        }

        public PlugInNode FindChildByUniqueID(string uniqueID)
        {
            if (string.IsNullOrWhiteSpace(uniqueID))
            {
                return null;
            }
            foreach (var c in _children)
            {
                if (string.Equals(c.UniqueID, uniqueID.Trim(), StringComparison.Ordinal))
                {
                    return c;
                }
                var deep = c.FindChildByUniqueID(uniqueID);
                if (deep != null)
                {
                    return deep;
                }
            }
            return null;
        }

        public PlugInNode GetChildByName(string val) => FindChildByName(val);
        public PlugInNode GetChildByUniqueID(string val) => FindChildByUniqueID(val);
        public IEnumerator<PlugInNode> GetEnumerator() => _children.GetEnumerator();
        IEnumerator IEnumerable.GetEnumerator() => _children.GetEnumerator();
    }

    public sealed class EffectKeyframe
    {
        internal EffectKeyframes _owner;

        public EffectKeyframe(Timecode time) : this(time, "", CurveType.Linear) { }
        public EffectKeyframe(Timecode time, string preset) : this(time, preset, CurveType.Linear) { }
        public EffectKeyframe(Timecode time, string preset, CurveType curve)
        {
            Time = time ?? new Timecode();
            Preset = preset ?? "";
            Curve = curve;
        }

        public Timecode Time { get; set; }
        public string Preset { get; set; } = "";
        public CurveType Curve { get; set; } = CurveType.Linear;
        public int Index => _owner == null ? -1 : _owner.IndexOf(this);
        public bool IsValid() => _owner != null;
    }

    public sealed class EffectKeyframes : Collection<EffectKeyframe>
    {
        internal EffectKeyframes() { }

        protected override void InsertItem(int index, EffectKeyframe item)
        {
            if (item is null) throw new ArgumentNullException(nameof(item));
            item._owner = this;
            base.InsertItem(index, item);
        }

        protected override void RemoveItem(int index)
        {
            this[index]._owner = null;
            base.RemoveItem(index);
        }

        protected override void ClearItems()
        {
            foreach (var k in this) k._owner = null;
            base.ClearItems();
        }
    }

    public sealed class EffectParameter
    {
        public string Name { get; internal set; } = "";
        public double Value { get; set; }
        public double Min { get; internal set; }
        public double Max { get; internal set; }
        public double DefaultValue { get; internal set; }
    }

    public sealed class EffectParameters : Collection<EffectParameter>
    {
        internal EffectParameters() { }

        public EffectParameter this[string name]
        {
            get
            {
                if (string.IsNullOrEmpty(name)) return null;
                foreach (var p in this)
                {
                    if (string.Equals(p.Name, name.Trim(), StringComparison.OrdinalIgnoreCase)) return p;
                }
                return null;
            }
        }
    }

    // EffectPreset e EffectPresets (Scripting API Summary).
    public sealed class EffectPreset
    {
        internal EffectPreset(string name, int index) { Name = name ?? ""; Index = index; }
        public string Name { get; }
        public int Index { get; }
        public override string ToString() => Name;
    }

    public sealed class EffectPresets : BaseList<EffectPreset>
    {
        internal EffectPresets() { }
        public bool IsFixedSize => true;
        public bool IsReadOnly => true;
    }

    public sealed class Effect
    {
        public static bool operator ==(Effect a, Effect b) => ReferenceEquals(a, b);
        public static bool operator !=(Effect a, Effect b) => !ReferenceEquals(a, b);
        public override bool Equals(object obj) => ReferenceEquals(this, obj);
        public override int GetHashCode() => System.Runtime.CompilerServices.RuntimeHelpers.GetHashCode(this);
        internal ulong _id;
        internal Effects _owner;
        private string _preset = "";

        public Effect(PlugInNode plugIn)
        {
            if (plugIn is null || plugIn.IsContainer || string.IsNullOrEmpty(plugIn.UniqueID))
            {
                throw new ArgumentException("Effect: escolha um plug-in de Vegas.VideoFX ou Vegas.AudioFX");
            }
            PlugIn = plugIn;
        }

        public PlugInNode PlugIn { get; }
        public string Description => PlugIn.Name;
        public bool Bypass { get; set; }
        // no VEGAS todo efeito de vídeo é OFX: aqui também os nativos de vídeo
        public bool IsOFX => PlugIn.IsOFX || (PlugIn.IsVideo && !(PlugIn.UniqueID ?? "").StartsWith("vst3:"));

        internal List<OfxParamSnap> _ofxSnap;
        private OFXEffect _ofx;

        // Effect.OFXEffect (Scripting API Summary): parâmetros tipados.
        public OFXEffect OFXEffect
        {
            get
            {
                if (!IsOFX)
                {
                    throw new InvalidOperationException("OFXEffect: o efeito não é OFX");
                }
                return _ofx ??= new OFXEffect(this, _ofxSnap);
            }
        }

        internal bool OfxChanged => _ofx != null && _ofx._dirty;
        internal void MarkOfxChanged() { if (_ofx != null) { _ofx._dirty = true; } }

        // parâmetros tipados atuais (os do snapshot se o script não os tocou)
        internal List<OfxParamSnap> CurrentOfx() => _ofx != null ? _ofx.ToSnap() : (_ofxSnap ?? new List<OfxParamSnap>());
        public int Index => _owner == null ? -1 : _owner.IndexOf(this);
        public bool IsValid() => _owner != null;

        public string Preset
        {
            get => Keyframes.Count > 0 && !string.IsNullOrEmpty(Keyframes[0].Preset) ? Keyframes[0].Preset : _preset;
            set
            {
                _preset = value ?? "";
                if (Keyframes.Count > 0)
                {
                    Keyframes[0].Preset = _preset;
                }
            }
        }

        // Effect.Presets e CurrentPreset (Scripting API Summary): os presets do
        // plug-in; o atual é o de nome igual a Preset, se houver
        public EffectPresets Presets => PlugIn?.Presets ?? new EffectPresets();
        public EffectPreset CurrentPreset
        {
            get
            {
                foreach (var p in Presets)
                {
                    if (p.Name == Preset)
                    {
                        return p;
                    }
                }
                return null;
            }
            set => Preset = value?.Name ?? "";
        }

        public EffectKeyframes Keyframes { get; } = new EffectKeyframes();
        public EffectParameters Parameters { get; } = new EffectParameters();
    }

    // OFXEffect e parâmetros tipados (Scripting API Summary: OFXEffect,
    // OFXParameter e derivados). Valores e quadros-chave por parâmetro; tempos
    // locais ao evento.
    public sealed class OFXEffect
    {
        internal bool _dirty;
        internal OFXEffect(Effect owner, List<OfxParamSnap> snaps)
        {
            Label = owner.PlugIn.Name;
            foreach (var sp in snaps ?? new List<OfxParamSnap>())
            {
                var prm = OFXParameter.Create(sp);
                if (prm != null)
                {
                    prm._owner = this;
                    Parameters.Add(prm);
                }
            }
        }
        public string Label { get; }
        public OFXParameters Parameters { get; } = new OFXParameters();
        public OFXParameter FindParameterByName(string name) => Parameters.FindByName(name);

        internal List<OfxParamSnap> ToSnap()
        {
            var list = new List<OfxParamSnap>();
            foreach (var prm in Parameters)
            {
                list.Add(prm.ToSnap());
            }
            return list;
        }
    }

    public sealed class OFXParameters : BaseList<OFXParameter>
    {
        internal OFXParameters() { }
        public OFXParameter FindByName(string name) =>
            Find(p => string.Equals(p.Name, name, StringComparison.Ordinal))
            ?? Find(p => string.Equals(p.Label, name, StringComparison.OrdinalIgnoreCase));
    }

    public abstract class OFXParameter
    {
        internal OFXEffect _owner;
        internal string _kind = "";
        internal double[] _values = new double[0];
        internal double _min;
        internal double _max = 1.0;
        internal readonly SortedDictionary<long, double[]> _keys = new SortedDictionary<long, double[]>();

        public string Name { get; internal set; } = "";
        public string Label { get; internal set; } = "";
        public bool IsAnimated => _keys.Count > 0;

        internal static OFXParameter Create(OfxParamSnap sp)
        {
            OFXParameter prm = sp.kind switch
            {
                "Double" => new OFXDoubleParameter(),
                "Integer" => new OFXIntegerParameter(),
                "Boolean" => new OFXBooleanParameter(),
                "Choice" => new OFXChoiceParameter(sp.choices),
                "Double2D" => new OFXDouble2DParameter(),
                "Double3D" => new OFXDouble3DParameter(),
                "Integer2D" => new OFXInteger2DParameter(),
                "Integer3D" => new OFXInteger3DParameter(),
                "RGB" => new OFXRGBParameter(),
                "RGBA" => new OFXRGBAParameter(),
                _ => null
            };
            if (prm == null)
            {
                return null;
            }
            int dims = prm.Dims;
            prm._kind = sp.kind;
            prm.Name = sp.name ?? "";
            prm.Label = string.IsNullOrEmpty(sp.label) ? prm.Name : sp.label;
            prm._values = Fit(sp.values, dims);
            prm._min = sp.display_min;
            prm._max = sp.display_max;
            foreach (var k in sp.keys ?? new List<OfxKeySnap>())
            {
                prm._keys[k.time] = Fit(k.values, dims);
            }
            return prm;
        }

        internal abstract int Dims { get; }

        private static double[] Fit(double[] v, int dims)
        {
            var r = new double[dims];
            for (int i = 0; i < dims && v != null && i < v.Length; i++)
            {
                r[i] = v[i];
            }
            return r;
        }

        internal OfxParamSnap ToSnap()
        {
            var keys = new List<OfxKeySnap>();
            foreach (var kv in _keys)
            {
                keys.Add(new OfxKeySnap { time = kv.Key, values = kv.Value });
            }
            return new OfxParamSnap
            {
                name = Name,
                label = Label,
                kind = _kind,
                values = _values,
                display_min = _min,
                display_max = _max,
                keys = keys,
            };
        }

        internal void SetStatic(double[] v)
        {
            if (Array.Exists(v, x => double.IsNaN(x) || double.IsInfinity(x)))
            {
                throw new ArgumentException("OFXParameter: valor não finito");
            }
            _values = v;
            if (_owner != null)
            {
                _owner._dirty = true;
            }
        }

        internal void SetAt(Timecode time, double[] v)
        {
            long t = time?._ticks ?? 0;
            if (t < 0)
            {
                throw new ArgumentOutOfRangeException(nameof(time), "OFXParameter: tempo negativo");
            }
            if (Array.Exists(v, x => double.IsNaN(x) || double.IsInfinity(x)))
            {
                throw new ArgumentException("OFXParameter: valor não finito");
            }
            _keys[t] = v;
            if (_owner != null)
            {
                _owner._dirty = true;
            }
        }

        // valor no tempo: sem quadros-chave o valor fixo; entre dois, interpolação
        // linear; antes do primeiro e depois do último, o valor da ponta
        internal double[] At(Timecode time)
        {
            if (_keys.Count == 0)
            {
                return _values;
            }
            long t = time?._ticks ?? 0;
            long prevT = 0;
            double[] prev = null;
            foreach (var kv in _keys)
            {
                if (kv.Key == t)
                {
                    return kv.Value;
                }
                if (kv.Key > t)
                {
                    if (prev == null)
                    {
                        return kv.Value;
                    }
                    double f = (double)(t - prevT) / (kv.Key - prevT);
                    var r = new double[prev.Length];
                    for (int i = 0; i < r.Length; i++)
                    {
                        r[i] = prev[i] + (kv.Value[i] - prev[i]) * f;
                    }
                    return r;
                }
                prevT = kv.Key;
                prev = kv.Value;
            }
            return prev;
        }

        public void RemoveKeyframes()
        {
            _keys.Clear();
            if (_owner != null)
            {
                _owner._dirty = true;
            }
        }
    }

    public struct OFXDouble2D { public double X; public double Y; }
    public struct OFXDouble3D { public double X; public double Y; public double Z; }
    public struct OFXInteger2D { public int X; public int Y; }
    public struct OFXInteger3D { public int X; public int Y; public int Z; }

    public sealed class OFXColor
    {
        public OFXColor(double r, double g, double b) : this(r, g, b, 1.0) { }
        public OFXColor(double r, double g, double b, double a) { R = r; G = g; B = b; A = a; }
        public double R { get; set; }
        public double G { get; set; }
        public double B { get; set; }
        public double A { get; set; }
    }

    public sealed class OFXChoice
    {
        internal OFXChoice(int index, string name) { Index = index; Name = name ?? ""; }
        public int Index { get; }
        public string Name { get; }
        public override string ToString() => Name;
    }

    public sealed class OFXDoubleParameter : OFXParameter
    {
        internal override int Dims => 1;
        public double Value { get => _values[0]; set => SetStatic(new[] { value }); }
        public double Default => _values[0];
        public double DisplayMin => _min;
        public double DisplayMax => _max;
        public double Min => _min;
        public double Max => _max;
        public void SetValueAtTime(Timecode time, double value) => SetAt(time, new[] { value });
        public double GetValueAtTime(Timecode time) => At(time)[0];
    }

    public sealed class OFXIntegerParameter : OFXParameter
    {
        internal override int Dims => 1;
        public int Value { get => (int)Math.Round(_values[0]); set => SetStatic(new double[] { value }); }
        public int DisplayMin => (int)Math.Round(_min);
        public int DisplayMax => (int)Math.Round(_max);
        public int Min => DisplayMin;
        public int Max => DisplayMax;
        public void SetValueAtTime(Timecode time, int value) => SetAt(time, new double[] { value });
        public int GetValueAtTime(Timecode time) => (int)Math.Round(At(time)[0]);
    }

    public sealed class OFXBooleanParameter : OFXParameter
    {
        internal override int Dims => 1;
        public bool Value { get => _values[0] >= 0.5; set => SetStatic(new[] { value ? 1.0 : 0.0 }); }
        public void SetValueAtTime(Timecode time, bool value) => SetAt(time, new[] { value ? 1.0 : 0.0 });
        public bool GetValueAtTime(Timecode time) => At(time)[0] >= 0.5;
    }

    public sealed class OFXChoiceParameter : OFXParameter
    {
        internal OFXChoiceParameter(List<string> names)
        {
            var list = new List<OFXChoice>();
            int i = 0;
            foreach (var n in names ?? new List<string>())
            {
                list.Add(new OFXChoice(i++, n));
            }
            Choices = list.ToArray();
        }
        internal override int Dims => 1;
        public OFXChoice[] Choices { get; }
        public OFXChoice Value
        {
            get => ChoiceAt(_values[0]);
            set => SetStatic(new double[] { Check(value) });
        }
        public void SetValueAtTime(Timecode time, OFXChoice value) => SetAt(time, new double[] { Check(value) });
        public OFXChoice GetValueAtTime(Timecode time) => ChoiceAt(At(time)[0]);
        private OFXChoice ChoiceAt(double v)
        {
            int i = (int)Math.Round(v);
            return i >= 0 && i < Choices.Length ? Choices[i] : null;
        }
        private int Check(OFXChoice c)
        {
            if (c == null || c.Index < 0 || c.Index >= Choices.Length)
            {
                throw new ArgumentException("OFXChoiceParameter: opção fora da lista");
            }
            return c.Index;
        }
    }

    public sealed class OFXDouble2DParameter : OFXParameter
    {
        internal override int Dims => 2;
        public OFXDouble2D Value { get => new OFXDouble2D { X = _values[0], Y = _values[1] }; set => SetStatic(new[] { value.X, value.Y }); }
        public OFXDouble2D DisplayMin => new OFXDouble2D { X = _min, Y = _min };
        public OFXDouble2D DisplayMax => new OFXDouble2D { X = _max, Y = _max };
        public void SetValueAtTime(Timecode time, OFXDouble2D v) => SetAt(time, new[] { v.X, v.Y });
        public OFXDouble2D GetValueAtTime(Timecode time) { var a = At(time); return new OFXDouble2D { X = a[0], Y = a[1] }; }
    }

    public sealed class OFXDouble3DParameter : OFXParameter
    {
        internal override int Dims => 3;
        public OFXDouble3D Value { get => new OFXDouble3D { X = _values[0], Y = _values[1], Z = _values[2] }; set => SetStatic(new[] { value.X, value.Y, value.Z }); }
        public OFXDouble3D DisplayMin => new OFXDouble3D { X = _min, Y = _min, Z = _min };
        public OFXDouble3D DisplayMax => new OFXDouble3D { X = _max, Y = _max, Z = _max };
        public void SetValueAtTime(Timecode time, OFXDouble3D v) => SetAt(time, new[] { v.X, v.Y, v.Z });
        public OFXDouble3D GetValueAtTime(Timecode time) { var a = At(time); return new OFXDouble3D { X = a[0], Y = a[1], Z = a[2] }; }
    }

    public sealed class OFXInteger2DParameter : OFXParameter
    {
        internal override int Dims => 2;
        private int I(double v) => (int)Math.Round(v);
        public OFXInteger2D Value { get => new OFXInteger2D { X = I(_values[0]), Y = I(_values[1]) }; set => SetStatic(new double[] { value.X, value.Y }); }
        public OFXInteger2D DisplayMin => new OFXInteger2D { X = I(_min), Y = I(_min) };
        public OFXInteger2D DisplayMax => new OFXInteger2D { X = I(_max), Y = I(_max) };
        public void SetValueAtTime(Timecode time, OFXInteger2D v) => SetAt(time, new double[] { v.X, v.Y });
        public OFXInteger2D GetValueAtTime(Timecode time) { var a = At(time); return new OFXInteger2D { X = I(a[0]), Y = I(a[1]) }; }
    }

    public sealed class OFXInteger3DParameter : OFXParameter
    {
        internal override int Dims => 3;
        private int I(double v) => (int)Math.Round(v);
        public OFXInteger3D Value { get => new OFXInteger3D { X = I(_values[0]), Y = I(_values[1]), Z = I(_values[2]) }; set => SetStatic(new double[] { value.X, value.Y, value.Z }); }
        public OFXInteger3D DisplayMin => new OFXInteger3D { X = I(_min), Y = I(_min), Z = I(_min) };
        public OFXInteger3D DisplayMax => new OFXInteger3D { X = I(_max), Y = I(_max), Z = I(_max) };
        public void SetValueAtTime(Timecode time, OFXInteger3D v) => SetAt(time, new double[] { v.X, v.Y, v.Z });
        public OFXInteger3D GetValueAtTime(Timecode time) { var a = At(time); return new OFXInteger3D { X = I(a[0]), Y = I(a[1]), Z = I(a[2]) }; }
    }

    public sealed class OFXRGBParameter : OFXParameter
    {
        internal override int Dims => 3;
        public OFXColor Value { get => new OFXColor(_values[0], _values[1], _values[2]); set => SetStatic(new[] { value.R, value.G, value.B }); }
        public void SetValueAtTime(Timecode time, OFXColor c) => SetAt(time, new[] { c.R, c.G, c.B });
        public OFXColor GetValueAtTime(Timecode time) { var a = At(time); return new OFXColor(a[0], a[1], a[2]); }
    }

    // OFXStringParameter (Scripting API Summary). O Neoveg ainda não expõe
    // parâmetros de texto: o tipo existe para scripts que o testam carregarem.
    public sealed class OFXStringParameter : OFXParameter
    {
        internal override int Dims => 1;
        private string _text = "";
        public string Value { get => _text; set => _text = value ?? ""; }
        public void SetValueAtTime(Timecode time, string value) => _text = value ?? "";
        public string GetValueAtTime(Timecode time) => _text;
    }

    public sealed class OFXRGBAParameter : OFXParameter
    {
        internal override int Dims => 4;
        public OFXColor Value { get => new OFXColor(_values[0], _values[1], _values[2], _values[3]); set => SetStatic(new[] { value.R, value.G, value.B, value.A }); }
        public void SetValueAtTime(Timecode time, OFXColor c) => SetAt(time, new[] { c.R, c.G, c.B, c.A });
        public OFXColor GetValueAtTime(Timecode time) { var a = At(time); return new OFXColor(a[0], a[1], a[2], a[3]); }
    }

    public sealed class Effects : Collection<Effect>
    {
        internal Effects() { }

        public Effect AddEffect(PlugInNode plugIn)
        {
            var fx = new Effect(plugIn);
            Add(fx);
            return fx;
        }

        protected override void InsertItem(int index, Effect item)
        {
            if (item is null)
            {
                throw new ArgumentNullException(nameof(item));
            }
            if (item._owner != null && !ReferenceEquals(item._owner, this))
            {
                throw new InvalidOperationException("o efeito já está em outra lista");
            }
            item._owner = this;
            base.InsertItem(index, item);
        }

        protected override void SetItem(int index, Effect item)
        {
            if (item is null)
            {
                throw new ArgumentNullException(nameof(item));
            }
            this[index]._owner = null;
            item._owner = this;
            base.SetItem(index, item);
        }

        protected override void RemoveItem(int index)
        {
            this[index]._owner = null;
            base.RemoveItem(index);
        }

        protected override void ClearItems()
        {
            foreach (var e in this)
            {
                e._owner = null;
            }
            base.ClearItems();
        }
    }

    public sealed class EnvelopePoint
    {
        internal EnvelopePoints _owner;

        public EnvelopePoint(Timecode x, double y) : this(x, y, CurveType.Linear) { }

        public EnvelopePoint(Timecode x, double y, CurveType curveType)
        {
            X = x ?? new Timecode();
            Y = y;
            Curve = curveType;
        }

        public Timecode X { get; set; }
        public double Y { get; set; }
        public CurveType Curve { get; set; }
        public int Index => _owner == null ? -1 : _owner.IndexOf(this);
        public bool IsValid() => _owner != null;
    }

    public sealed class EnvelopePoints : Collection<EnvelopePoint>
    {
        internal EnvelopePoints() { }

        // EnvelopePoints.Clear: "remove todos os itens, menos o primeiro".
        protected override void ClearItems()
        {
            while (Count > 1)
            {
                RemoveAt(Count - 1);
            }
        }

        protected override void InsertItem(int index, EnvelopePoint item)
        {
            if (item is null)
            {
                throw new ArgumentNullException(nameof(item));
            }
            item._owner = this;
            base.InsertItem(index, item);
        }

        protected override void RemoveItem(int index)
        {
            this[index]._owner = null;
            base.RemoveItem(index);
        }

        public EnvelopePoint GetPointAtX(Timecode x)
        {
            if (x is null)
            {
                return null;
            }
            foreach (var p in this)
            {
                if (p.X != null && p.X._ticks == x._ticks)
                {
                    return p;
                }
            }
            return null;
        }
    }

    public sealed class Envelope
    {
        internal Envelopes _owner;

        // Envelope novo nasce com um ponto no início, no valor neutro.
        public Envelope(EnvelopeType type) : this(type, true) { }

        internal Envelope(EnvelopeType type, bool withDefaultPoint)
        {
            Type = type;
            if (withDefaultPoint)
            {
                Points.Add(new EnvelopePoint(new Timecode(), Neutral));
            }
        }

        public EnvelopeType Type { get; }
        public string Name => Type.ToString();
        public int Index => _owner == null ? -1 : _owner.IndexOf(this);
        public EnvelopePoints Points { get; } = new EnvelopePoints();

        public double Min => Type switch
        {
            EnvelopeType.Volume => 0.0,
            EnvelopeType.Pan => -1.0,
            EnvelopeType.FadeToColor => -1.0,
            _ => 0.0
        };

        public double Max => Type switch
        {
            EnvelopeType.Volume => 4.0,
            _ => 1.0
        };

        public double Neutral => Type switch
        {
            EnvelopeType.Volume => 1.0,
            EnvelopeType.Composite => 1.0,
            _ => 0.0
        };

        public bool IsValid() => _owner != null;

        // Valor no tempo: linear entre pontos (None segura o valor); antes do
        // primeiro ponto, o valor dele.
        public double ValueAt(Timecode position)
        {
            if (Points.Count == 0)
            {
                return Neutral;
            }
            long t = position == null ? 0 : position._ticks;
            var pts = new List<EnvelopePoint>(Points);
            pts.Sort((a, c) => (a.X?._ticks ?? 0).CompareTo(c.X?._ticks ?? 0));
            if (t <= (pts[0].X?._ticks ?? 0))
            {
                return pts[0].Y;
            }
            for (int i = 0; i + 1 < pts.Count; i++)
            {
                long a = pts[i].X?._ticks ?? 0, c = pts[i + 1].X?._ticks ?? 0;
                if (t < c)
                {
                    if (pts[i].Curve == CurveType.None || c <= a)
                    {
                        return pts[i].Y;
                    }
                    double k = (double)(t - a) / (c - a);
                    return pts[i].Y + (pts[i + 1].Y - pts[i].Y) * k;
                }
            }
            return pts[pts.Count - 1].Y;
        }
    }

    public sealed class Envelopes : Collection<Envelope>
    {
        internal Envelopes() { }

        public bool HasEnvelope(EnvelopeType type) => FindByType(type) != null;

        public Envelope FindByType(EnvelopeType type)
        {
            foreach (var e in this)
            {
                if (e.Type == type)
                {
                    return e;
                }
            }
            return null;
        }

        protected override void InsertItem(int index, Envelope item)
        {
            if (item is null)
            {
                throw new ArgumentNullException(nameof(item));
            }
            if (HasEnvelope(item.Type))
            {
                throw new InvalidOperationException("a trilha já tem um envelope " + item.Type);
            }
            item._owner = this;
            base.InsertItem(index, item);
        }

        protected override void RemoveItem(int index)
        {
            this[index]._owner = null;
            base.RemoveItem(index);
        }
    }

    internal sealed class EnvPointSnap
    {
        public long x { get; set; }
        public double y { get; set; }
        public string curve { get; set; }
    }

    internal sealed class EnvSnap
    {
        public string kind { get; set; }
        public List<EnvPointSnap> points { get; set; }
    }

    internal sealed class EnvPointOut
    {
        public long x { get; set; }
        public double y { get; set; }
        public string curve { get; set; }
    }

    internal sealed class EnvOut
    {
        public string kind { get; set; }
        public List<EnvPointOut> points { get; set; } = new List<EnvPointOut>();
    }

    // TransportControl (Scripting API Summary): cursor e seleção de tempo.
    public sealed class TransportControl
    {
        public Timecode CursorPosition { get; set; } = new Timecode();
        public Timecode SelectionStart { get; set; } = new Timecode();
        public Timecode SelectionLength { get; set; } = new Timecode();
    }

    // RenderStatus, RenderArgs, RenderTemplate, Renderer, Renderers e Templates
    // (Scripting API Summary). Os renderizadores são os formatos do Neoveg,
    // agrupados pela extensão do arquivo; cada formato é um template.
    public enum RenderStatus
    {
        Complete,
        Canceled,
        Failed,
        Unknown
    }

    public sealed class RenderTemplate
    {
        internal int _format;
        public string Name { get; internal set; } = "";
        public int TemplateID => _format;
        public Renderer Renderer { get; internal set; }
        public int VideoStreamCount { get; internal set; }
        public int AudioStreamCount { get; internal set; }
        public string[] FileExtensions => Renderer == null ? new string[0] : new[] { "*." + Renderer.FileExtension };
        public bool IsValid() => true;
    }

    public sealed class Templates : BaseList<RenderTemplate>
    {
        internal Templates() { }
        public RenderTemplate FindByName(string name) =>
            Find(t => string.Equals(t.Name, name, StringComparison.OrdinalIgnoreCase));
        public RenderTemplate FindByTemplateID(int id) => Find(t => t.TemplateID == id);
    }

    public sealed class Renderer
    {
        internal int _index;
        public string Name { get; internal set; } = "";
        public string FileExtension { get; internal set; } = "";
        public int RendererID => _index;
        public Templates Templates { get; } = new Templates();
    }

    public sealed class Renderers : BaseList<Renderer>
    {
        internal Renderers() { }
        public Renderer FindByName(string name) =>
            Find(r => string.Equals(r.Name, name, StringComparison.OrdinalIgnoreCase));
        public Renderer FindByFileExtension(string ext)
        {
            string e = (ext ?? "").Trim().TrimStart('*').TrimStart('.');
            return Find(r => string.Equals(r.FileExtension, e, StringComparison.OrdinalIgnoreCase));
        }
        public Renderer FindByRendererID(int id) => Find(r => r.RendererID == id);
    }

    public sealed class RenderArgs
    {
        public RenderArgs() { }
        public RenderArgs(Project project) { }
        public string OutputFile { get; set; } = "";
        public Timecode Start { get; set; } = new Timecode();
        public Timecode Length { get; set; } = new Timecode();
        public RenderTemplate RenderTemplate { get; set; }
        // usa a seleção de tempo (Transport) em vez de Start/Length
        public bool UseSelection { get; set; }
    }

    // VideoProperties (Scripting API Summary): só leitura no Neoveg; o
    // formato do projeto muda em Propriedades do projeto.
    public class VideoProperties
    {
        internal VideoProperties() { }
        public int Width { get; internal set; }
        public int Height { get; internal set; }
        public double FrameRate => Timecode.FpsDen <= 0 ? 0.0 : (double)Timecode.FpsNum / Timecode.FpsDen;
        public double PixelAspectRatio => 1.0;
    }

    // ProjectVideoProperties (Scripting API Summary): o tipo de Project.Video.
    public sealed class ProjectVideoProperties : VideoProperties
    {
        internal ProjectVideoProperties() { }
    }

    // AudioProperties e ProjectAudioProperties (Scripting API Summary): só
    // leitura no Neoveg, como o vídeo.
    public class AudioProperties
    {
        internal AudioProperties() { }
        public int SampleRate { get; internal set; }
    }

    public sealed class ProjectAudioProperties : AudioProperties
    {
        internal ProjectAudioProperties() { }
    }

    // UndoBlock (Scripting API Summary): agrupa as mudanças num passo de
    // desfazer. No Neoveg o script inteiro já é um passo só; o bloco guarda o
    // nome e não muda nada ao ser descartado.
    public sealed class UndoBlock : IDisposable
    {
        public UndoBlock(string label) { Label = label ?? ""; }
        public UndoBlock(Project project, string label) : this(label) { }
        public string Label { get; }
        public bool Cancel { get; set; }
        public void Dispose() { }
    }

    // BaseList<T> (Scripting API Summary): base das coleções do VEGAS. Uma .dll
    // compilada para o VEGAS chama Count, o indexador etc. por este tipo; derivar
    // de List<T> mantém os scripts .cs funcionando.
    public class BaseList<T> : List<T>, IEnumerable<T>
    {
        internal BaseList() { }

        // a .dll compilada pede GetEnumerator() devolvendo IEnumerator<T> (o de
        // List<T> devolve List<T>.Enumerator, outra assinatura)
        public new IEnumerator<T> GetEnumerator() => base.GetEnumerator();
        IEnumerator<T> IEnumerable<T>.GetEnumerator() => base.GetEnumerator();
    }

    // Tracks e Markers (Scripting API Summary): coleções com nome próprio. Uma
    // .dll compilada para o VEGAS chama Project.get_Tracks() pelo tipo de retorno
    // exato; derivar de List<T> mantém os scripts .cs funcionando.
    public sealed class Tracks : BaseList<Track>
    {
        internal Tracks() { }
    }

    // BaseMarkerList e RegionList (Scripting API Summary): Project.Regions.
    public class BaseMarkerList<T> : BaseList<T>
    {
        internal BaseMarkerList() { }
    }

    public sealed class RegionList : BaseMarkerList<Region>
    {
        internal RegionList() { }
    }

    // TrackEventGroup e TrackEventGroups (Scripting API Summary): um grupo é a
    // lista dos seus eventos.
    public sealed class TrackEventGroup : BaseList<TrackEvent>
    {
        internal ulong _origId;
        [Obsolete("Use TrackEventGroup(project)")]
        public TrackEventGroup() { }
        public TrackEventGroup(Project project) { }
        public static bool operator ==(TrackEventGroup a, TrackEventGroup b) => ReferenceEquals(a, b);
        public static bool operator !=(TrackEventGroup a, TrackEventGroup b) => !ReferenceEquals(a, b);
        public override bool Equals(object obj) => ReferenceEquals(this, obj);
        public override int GetHashCode() => System.Runtime.CompilerServices.RuntimeHelpers.GetHashCode(this);
    }

    public sealed class TrackEventGroups : BaseList<TrackEventGroup>
    {
        internal TrackEventGroups() { }
    }

    public sealed class Markers : BaseList<Marker>
    {
        internal Markers() { }
    }

    public sealed class CommandMarkerList : BaseMarkerList<CommandMarker>
    {
        internal CommandMarkerList() { }
    }

    public sealed class Project
    {
        public Tracks Tracks { get; } = new Tracks();
        // Project.Video (Scripting API Summary): propriedades de vídeo do projeto.
        public ProjectVideoProperties Video { get; } = new ProjectVideoProperties();
        // Project.Audio (Scripting API Summary): propriedades de áudio do projeto.
        public ProjectAudioProperties Audio { get; } = new ProjectAudioProperties();
        // Project.FilePath (Scripting API Summary): vazio se ainda não foi salvo.
        public string FilePath { get; internal set; } = "";
        // Project.Length (Scripting API Summary): fim do último evento da timeline.
        public Timecode Length
        {
            get
            {
                long max = 0;
                foreach (var tr in Tracks)
                {
                    if (tr == null)
                    {
                        continue;
                    }
                    foreach (var ev in tr.Events)
                    {
                        if (ev == null)
                        {
                            continue;
                        }
                        long st = ev.Start?._ticks ?? 0;
                        long ln = ev.Length?._ticks ?? 0;
                        long end = ln > 0 && st > long.MaxValue - ln ? long.MaxValue : st + ln;
                        if (end > max)
                        {
                            max = end;
                        }
                    }
                }
                return Timecode.FromTicks(max);
            }
        }
        public Markers Markers { get; } = new Markers();
        // Project.CommandMarkers (Scripting API Summary): marcadores de comando / legendas fechadas.
        public CommandMarkerList CommandMarkers { get; } = new CommandMarkerList();
        // Project.Regions e Project.TrackEventGroups (Groups é o nome antigo)
        public RegionList Regions { get; } = new RegionList();
        public TrackEventGroups TrackEventGroups { get; } = new TrackEventGroups();
        public TrackEventGroups Groups => TrackEventGroups;
        public List<string> AudioBuses { get; } = new List<string>();
        // Project.MediaPool (Scripting API Summary).
        public MediaPool MediaPool { get; } = new MediaPool();
        // projeto deste script, para Media(path) achar a mídia
        internal static Project s_current;

        // função do Neoveg que abre um arquivo de mídia enquanto o script
        // roda (0 = este host não importa) e a execução a que pertence
        internal ulong _probeFn;
        internal ulong _probeToken;

        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        private delegate int MediaProbeFn(ulong token, IntPtr path, int pathLen, IntPtr outBuf, int outCap);

        // Abre o arquivo pelo Neoveg e põe a mídia no MediaPool deste script.
        // A documentação não diz o que AddMedia lança numa falha: aqui é
        // IOException, com o motivo dado pelo Neoveg.
        internal Media ImportMedia(string path)
        {
            if (string.IsNullOrWhiteSpace(path))
            {
                throw new ArgumentException("caminho de mídia vazio");
            }
            if (_probeFn == 0)
            {
                throw new NotSupportedException("este host do Neoveg não importa mídia por script ('" + path + "')");
            }
            var fn = Marshal.GetDelegateForFunctionPointer<MediaProbeFn>(new IntPtr(unchecked((long)_probeFn)));
            byte[] raw = Encoding.UTF8.GetBytes(path);
            IntPtr pathPtr = Marshal.AllocHGlobal(Math.Max(1, raw.Length));
            IntPtr outPtr = IntPtr.Zero;
            string json = null;
            try
            {
                Marshal.Copy(raw, 0, pathPtr, raw.Length);
                int cap = 16 * 1024;
                for (int attempt = 0; attempt < 2 && json == null; attempt++)
                {
                    outPtr = Marshal.AllocHGlobal(cap);
                    int n = fn(_probeToken, pathPtr, raw.Length, outPtr, cap);
                    if (n >= 0 && n <= cap)
                    {
                        json = Marshal.PtrToStringUTF8(outPtr, n);
                    }
                    else if (n < 0 && n != int.MinValue && -n > cap && -n <= 1024 * 1024)
                    {
                        // resposta maior que o espaço: tenta de novo com o tamanho pedido
                        cap = -n;
                    }
                    else
                    {
                        break;
                    }
                    Marshal.FreeHGlobal(outPtr);
                    outPtr = IntPtr.Zero;
                }
            }
            finally
            {
                if (outPtr != IntPtr.Zero)
                {
                    Marshal.FreeHGlobal(outPtr);
                }
                Marshal.FreeHGlobal(pathPtr);
            }
            if (json == null)
            {
                throw new InvalidOperationException("o Neoveg não respondeu à importação de '" + path + "'");
            }
            var reply = JsonSerializer.Deserialize<ProbeReplySnap>(json);
            if (reply == null || !reply.ok || reply.media == null)
            {
                throw new IOException("MediaPool.AddMedia: não foi possível importar '" + path + "': " + (reply?.error ?? "resposta inválida"));
            }
            var existing = MediaPool.ById(reply.media.id);
            if (existing != null)
            {
                return existing;
            }
            var m = new Media(reply.media);
            MediaPool.AddInternal(m);
            return m;
        }

        public VideoTrack AddVideoTrack(string name = null)
        {
            var t = new VideoTrack { Index = Tracks.Count, Name = name ?? "", _project = this };
            Tracks.Add(t);
            return t;
        }

        public AudioTrack AddAudioTrack(string name = null)
        {
            var t = new AudioTrack { Index = Tracks.Count, Name = name ?? "", _project = this };
            Tracks.Add(t);
            return t;
        }

        public void AddAudioBus(string name = null)
        {
            AudioBuses.Add(name ?? "");
        }

        public Marker AddMarker(double seconds, string label = "Marcador")
        {
            var mk = new Marker(Timecode.FromSeconds(seconds), label);
            Markers.Add(mk);
            return mk;
        }
    }

    // Chamadas ao Neoveg durante o script: as janelas da camada de Forms
    // própria (Linux, macOS) são desenhadas pela interface do Neoveg.
    internal static class NeovegHostCalls
    {
        internal static ulong UiFn;
        internal static ulong Token;
        internal static Vegas Current;

        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        private delegate int HostFn(ulong token, IntPtr input, int inputLen, IntPtr outBuf, int outCap);

        private const int MaxReply = 4 * 1024 * 1024;

        // null quando este host não mostra janelas; erro do Neoveg vira exceção
        internal static JsonDocument Ui(object request)
        {
            if (UiFn == 0)
            {
                return null;
            }
            byte[] raw = JsonSerializer.SerializeToUtf8Bytes(request);
            var fn = Marshal.GetDelegateForFunctionPointer<HostFn>(new IntPtr(unchecked((long)UiFn)));
            IntPtr inPtr = Marshal.AllocHGlobal(Math.Max(1, raw.Length));
            IntPtr outPtr = IntPtr.Zero;
            string json;
            try
            {
                Marshal.Copy(raw, 0, inPtr, raw.Length);
                outPtr = Marshal.AllocHGlobal(MaxReply);
                int n = fn(Token, inPtr, raw.Length, outPtr, MaxReply);
                // a janela já foi mostrada: nunca pede de novo
                if (n < 0 || n > MaxReply)
                {
                    throw new InvalidOperationException("o Neoveg não respondeu ao pedido de janela");
                }
                json = Marshal.PtrToStringUTF8(outPtr, n);
            }
            finally
            {
                if (outPtr != IntPtr.Zero)
                {
                    Marshal.FreeHGlobal(outPtr);
                }
                Marshal.FreeHGlobal(inPtr);
            }
            var doc = JsonDocument.Parse(json);
            var root = doc.RootElement;
            if (root.ValueKind == JsonValueKind.Object
                && root.TryGetProperty("kind", out var kind)
                && kind.ValueKind == JsonValueKind.String
                && kind.GetString() == "error")
            {
                string err = root.TryGetProperty("error", out var e) && e.ValueKind == JsonValueKind.String ? e.GetString() : "erro";
                doc.Dispose();
                throw new InvalidOperationException("janela do script: " + err);
            }
            return doc;
        }
    }

    public sealed class Vegas
    {
        private readonly List<string> _messages = new List<string>();
        private readonly List<string> _commands = new List<string>();
        private int _origBusCount;

        public Project Project { get; } = new Project();
        public TransportControl Transport { get; } = new TransportControl();

        // Vegas.VideoFX / Vegas.AudioFX / Vegas.PlugIns (Scripting API Summary).
        public PlugInNode VideoFX { get; } = new PlugInNode { Name = "Video FX", IsVideo = true };
        public PlugInNode AudioFX { get; } = new PlugInNode { Name = "Audio FX", IsAudio = true };
        // Vegas.Generators (Scripting API Summary). Ainda vazio: os geradores de mídia
        // do Neoveg não entram no snapshot do script.
        public PlugInNode Generators { get; } = new PlugInNode { Name = "Media Generators", IsVideo = true };
        public PlugInNode PlugIns { get; } = new PlugInNode { Name = "Plug-Ins" };

        // Eventos (Scripting API Summary: Vegas). Só as extensões recebem: o
        // Neoveg dispara os de projeto, aplicativo, render e mudanças na
        // timeline. CreateJumpList, MissingMedia, AppSkinChanged, os de upload e
        // ColorGradingLevelChanged existem para a .dll carregar, mas não ocorrem.
        // RenderMode e UploadStatus ficaram de fora: a documentação não descreve
        // os delegates deles.
        public event ProjectOpeningEventHandler ProjectOpening;
        public event CreateJumpListEventHandler CreateJumpList;
        public event EventHandler ProjectOpened;
        public event EventHandler ProjectClosed;
        public event EventHandler RenderStarted;
        public event RenderStatusEventHandler RenderProgress;
        public event RenderStatusEventHandler RenderFinished;
        public event EventHandler UploadStarted;
        public event RenderStatusEventHandler UploadProgress;
        public event RenderStatusEventHandler UploadFinished;
        public event EventHandler AppInitialized;
        public event EventHandler AppActivated;
        public event EventHandler AppDeactivate;
        public event EventHandler AppSkinChanged;
        public event MissingMediaEventHandler MissingMedia;
        public event EventHandler TrackCountChanged;
        public event EventHandler TrackStateChanged;
        public event EventHandler TrackEventCountChanged;
        public event EventHandler TrackEventStateChanged;
        public event EventHandler TrackEventTimeChanged;
        public event EventHandler MarkersChanged;
        public event EventHandler MediaPoolChanged;
        public event EventHandler TrackEventDataChanged;
        public event EventHandler TrackSelectionChanged;
        public event EventHandler MediaSelectionChanged;
        public event EnumEventHandler ColorGradingLevelChanged;

        // Dispara um evento; cada inscrito roda isolado (um erro não impede os
        // outros) e o erro vai para a lista.
        internal void RaiseEvent(string name, EventArgs args, List<string> errors)
        {
            Delegate d;
            switch (name)
            {
                case "ProjectOpening": d = ProjectOpening; break;
                case "CreateJumpList": d = CreateJumpList; break;
                case "ProjectOpened": d = ProjectOpened; break;
                case "ProjectClosed": d = ProjectClosed; break;
                case "RenderStarted": d = RenderStarted; break;
                case "RenderProgress": d = RenderProgress; break;
                case "RenderFinished": d = RenderFinished; break;
                case "UploadStarted": d = UploadStarted; break;
                case "UploadProgress": d = UploadProgress; break;
                case "UploadFinished": d = UploadFinished; break;
                case "AppInitialized": d = AppInitialized; break;
                case "AppActivated": d = AppActivated; break;
                case "AppDeactivate": d = AppDeactivate; break;
                case "AppSkinChanged": d = AppSkinChanged; break;
                case "MissingMedia": d = MissingMedia; break;
                case "TrackCountChanged": d = TrackCountChanged; break;
                case "TrackStateChanged": d = TrackStateChanged; break;
                case "TrackEventCountChanged": d = TrackEventCountChanged; break;
                case "TrackEventStateChanged": d = TrackEventStateChanged; break;
                case "TrackEventTimeChanged": d = TrackEventTimeChanged; break;
                case "MarkersChanged": d = MarkersChanged; break;
                case "MediaPoolChanged": d = MediaPoolChanged; break;
                case "TrackEventDataChanged": d = TrackEventDataChanged; break;
                case "TrackSelectionChanged": d = TrackSelectionChanged; break;
                case "MediaSelectionChanged": d = MediaSelectionChanged; break;
                case "ColorGradingLevelChanged": d = ColorGradingLevelChanged; break;
                default: d = null; break;
            }
            if (d == null)
            {
                return;
            }
            foreach (var h in d.GetInvocationList())
            {
                try
                {
                    h.DynamicInvoke(this, args);
                }
                catch (Exception ex)
                {
                    var inner = ex is TargetInvocationException tie && tie.InnerException != null ? tie.InnerException : ex;
                    errors.Add(name + ": " + NeovegBridge.Describe(inner));
                }
            }
        }

        // plug-in de um efeito que já está no projeto (inclusive OFX/VST3,
        // que não estão nas árvores)
        private PlugInNode NodeFor(FxSnap f, bool video)
        {
            var root = video ? VideoFX : AudioFX;
            return root.FindChildByUniqueID(f.unique_id)
                ?? new PlugInNode
                {
                    Name = f.name ?? f.unique_id ?? "",
                    UniqueID = f.unique_id ?? "",
                    IsVideo = video,
                    IsAudio = !video,
                    IsOFX = f.unique_id == "Ofx" || (f.unique_id != null && f.unique_id.StartsWith("ofx:"))
                };
        }

        private void LoadEffects(Effects into, List<FxSnap> list, bool video)
        {
            foreach (var f in list ?? new List<FxSnap>())
            {
                var fx = new Effect(NodeFor(f, video))
                {
                    _id = f.id,
                    Bypass = f.bypass,
                    Preset = f.preset ?? "",
                    _ofxSnap = f.ofx_params,
                };
                foreach (var p in f.parameters ?? new List<FxParamSnap>())
                {
                    fx.Parameters.Add(new EffectParameter
                    {
                        Name = p.name ?? "",
                        Value = p.value,
                        Min = p.min,
                        Max = p.max,
                        DefaultValue = p.default_value,
                    });
                }
                foreach (var k in f.keyframes ?? new List<FxKeySnap>())
                {
                    var curve = Enum.TryParse<CurveType>(k.curve, out var c) ? c : CurveType.Linear;
                    fx.Keyframes.Add(new EffectKeyframe(Timecode.FromTicks(k.time), k.preset, curve));
                }
                into.Add(fx);
            }
        }

        // Vegas.Cursor (Scripting API Summary: Vegas).
        public Timecode Cursor
        {
            get => Transport.CursorPosition;
            set => Transport.CursorPosition = value;
        }

        internal Vegas(InputSnap snap)
        {
            Load(snap);
        }

        // recarrega o estado a partir de um snapshot novo, no mesmo objeto: uma
        // extensão guarda o Vegas que recebeu em InitializeModule
        internal void Reload(InputSnap snap)
        {
            _messages.Clear();
            _commands.Clear();
            Project.Tracks.Clear();
            Project.Markers.Clear();
            Project.CommandMarkers.Clear();
            Project.Regions.Clear();
            Project.TrackEventGroups.Clear();
            Project.AudioBuses.Clear();
            Project.MediaPool.ClearInternal();
            VideoFX._children.Clear();
            AudioFX._children.Clear();
            PlugIns._children.Clear();
            Renderers.Clear();
            LastRenderError = "";
            Load(snap);
        }

        private void Load(InputSnap snap)
        {
            if (snap.fps_num > 0 && snap.fps_den > 0)
            {
                Timecode.FpsNum = snap.fps_num;
                Timecode.FpsDen = snap.fps_den;
            }
            Transport.CursorPosition = Timecode.FromTicks(snap.cursor_ticks);
            Transport.SelectionStart = Timecode.FromTicks(snap.sel_start_ticks);
            Transport.SelectionLength = Timecode.FromTicks(snap.sel_length_ticks);
            var selected = new HashSet<ulong>(snap.selected_events ?? new List<ulong>());
            Project.s_current = Project;
            Project.MediaPool._owner = Project;
            Project._probeFn = snap.probe_fn;
            NeovegHostCalls.Current = this;
            NeovegHostCalls.UiFn = snap.ui_fn;
            NeovegHostCalls.Token = snap.probe_token;
            Project._probeToken = snap.probe_token;
            Project.FilePath = snap.project_path ?? "";
            Project.Video.Width = snap.width;
            _renderFn = snap.render_fn;
            _renderToken = snap.probe_token;
            foreach (var rf in snap.render_formats ?? new List<RenderFormatSnap>())
            {
                var r = Renderers.FindByFileExtension(rf.ext);
                if (r == null)
                {
                    r = new Renderer { _index = Renderers.Count, Name = (rf.ext ?? "").ToUpperInvariant(), FileExtension = rf.ext ?? "" };
                    Renderers.Add(r);
                }
                r.Templates.Add(new RenderTemplate
                {
                    _format = rf.index,
                    Name = rf.name ?? "",
                    Renderer = r,
                    VideoStreamCount = rf.video_streams,
                    AudioStreamCount = rf.audio_streams,
                });
            }
            Project.Video.Height = snap.height;
            Project.Audio.SampleRate = snap.sample_rate;
            foreach (var p in snap.plugins ?? new List<PluginSnap>())
            {
                var node = new PlugInNode
                {
                    Name = p.name ?? p.unique_id ?? "",
                    UniqueID = p.unique_id ?? "",
                    IsAudio = p.is_audio,
                    IsVideo = !p.is_audio,
                    IsOFX = p.is_ofx,
                    Group = p.is_ofx ? "OpenFX" : (p.is_audio && (p.unique_id != null && p.unique_id.StartsWith("vst3:")) ? "VST3" : "Neoveg")
                };
                (p.is_audio ? AudioFX : VideoFX)._children.Add(node);
            }
            PlugIns._children.Add(VideoFX);
            PlugIns._children.Add(AudioFX);
            foreach (var ms in snap.media ?? new List<MediaSnap>())
            {
                var m = new Media(ms);
                LoadEffects(m.Effects, ms.effects, ms.has_video || !ms.has_audio);
                Project.MediaPool.AddInternal(m);
            }
            var groupsById = new Dictionary<ulong, TrackEventGroup>();
            if (snap.tracks != null)
            {
                foreach (var t in snap.tracks)
                {
                    Track tr = t.is_video ? new VideoTrack() : new AudioTrack();
                    tr._origIndex = t.index;
                    tr._project = Project;
                    tr.Index = t.index;
                    tr.Name = t.name ?? "";
                    tr.Mute = t.mute;
                    tr.Solo = t.solo;
                    tr.Selected = snap.selected_track == t.index;
                    LoadEffects(tr.Effects, t.effects, t.is_video);
                    foreach (var es in t.envelopes ?? new List<EnvSnap>())
                    {
                        if (!Enum.TryParse<EnvelopeType>(es.kind, out var et))
                        {
                            continue;
                        }
                        var env = new Envelope(et, false);
                        foreach (var ps in es.points ?? new List<EnvPointSnap>())
                        {
                            var curve = Enum.TryParse<CurveType>(ps.curve, out var c) ? c : CurveType.Linear;
                            env.Points.Add(new EnvelopePoint(Timecode.FromTicks(ps.x), ps.y, curve));
                        }
                        tr.Envelopes.Add(env);
                    }
                    foreach (var e in t.events ?? new List<EventSnap>())
                    {
                        TrackEvent ev = t.is_video ? new VideoEvent() : new AudioEvent();
                        ev._id = e.id;
                        ev._snap = e;
                        ev._rateNum = e.rate_num == 0 ? 1 : e.rate_num;
                        ev._rateDen = e.rate_den == 0 ? 1 : e.rate_den;
                        ev._track = tr;
                        ev.Name = e.name ?? "";
                        ev.Start = Timecode.FromTicks(e.start);
                        ev.Length = Timecode.FromTicks(e.length);
                        ev.Mute = e.mute;
                        ev.Locked = e.locked;
                        ev.Selected = selected.Contains(e.id);
                        ev.FadeIn.Length = Timecode.FromTicks(e.fade_in);
                        ev.FadeOut.Length = Timecode.FromTicks(e.fade_out);
                        if (ev is AudioEvent ae && Enum.TryParse<ChannelRemapping>(e.channels ?? "None", out var ch))
                        {
                            ae.Channels = ch;
                        }
                        if (ev is VideoEvent ve)
                        {
                            ve.MaintainAspectRatio = e.maintain_aspect;
                            ve.VideoMotion.ScaleToFill = e.scale_to_fill;
                            if (e.pan_crop != null && e.pan_crop.Count > 0)
                            {
                                ve.VideoMotion.Keyframes.ClearLoaded();
                                foreach (var ks in e.pan_crop)
                                {
                                    ve.VideoMotion.Keyframes.AddLoaded(VideoMotionKeyframe.FromSnap(Project, ks));
                                }
                            }
                            ve.VideoMotion._dirty = false;
                        }
                        var kind = t.is_video ? MediaType.Video : MediaType.Audio;
                        foreach (var ts in e.takes ?? new List<TakeSnap>())
                        {
                            var m = Project.MediaPool.ById(ts.media_id)
                                ?? new Media(new MediaSnap { id = ts.media_id });
                            var tk = new Take(m.StreamFor(kind), ts.name) { _event = ev };
                            tk.Offset = Timecode.FromTicks(ts.offset);
                            ev.Takes.Add(tk);
                        }
                        if (e.active_take >= 0 && e.active_take < ev.Takes.Count)
                        {
                            ev._active = ev.Takes[e.active_take];
                        }
                        LoadEffects(ev.Effects, e.effects, t.is_video);
                        foreach (var es in e.envelopes ?? new List<EnvSnap>())
                        {
                            if (!Enum.TryParse<EnvelopeType>(es.kind, out var et))
                            {
                                continue;
                            }
                            var env = new Envelope(et, false);
                            foreach (var ps in es.points ?? new List<EnvPointSnap>())
                            {
                                var curve = Enum.TryParse<CurveType>(ps.curve, out var c) ? c : CurveType.Linear;
                                env.Points.Add(new EnvelopePoint(Timecode.FromTicks(ps.x), ps.y, curve));
                            }
                            ev.Envelopes.Add(env);
                        }
                        tr.Events.Add(ev);
                        if (e.group != 0)
                        {
                            if (!groupsById.TryGetValue(e.group, out var grp))
                            {
                                grp = new TrackEventGroup(Project) { _origId = e.group };
                                groupsById[e.group] = grp;
                                Project.TrackEventGroups.Add(grp);
                            }
                            grp.Add(ev);
                        }
                    }
                    Project.Tracks.Add(tr);
                }
            }
            if (snap.markers != null)
            {
                foreach (var m in snap.markers)
                {
                    var mk = new Marker(Timecode.FromTicks(m.position_ticks), m.label)
                    {
                        _origIndex = m.orig
                    };
                    Project.Markers.Add(mk);
                }
            }
            if (snap.command_markers != null)
            {
                foreach (var cm in snap.command_markers)
                {
                    var mk = new CommandMarker(
                        Timecode.FromTicks(cm.position_ticks),
                        MarkerCommandType.FromName(cm.command_type),
                        cm.parameter ?? "",
                        cm.comment ?? "")
                    {
                        _origIndex = cm.orig
                    };
                    Project.CommandMarkers.Add(mk);
                }
            }
            if (snap.regions != null)
            {
                for (int i = 0; i < snap.regions.Count; i++)
                {
                    var r = snap.regions[i];
                    Project.Regions.Add(new Region(Timecode.FromTicks(r.start_ticks),
                        Timecode.FromTicks(r.length_ticks), r.label) { _origIndex = i });
                }
            }
            if (snap.audio_buses != null)
            {
                Project.AudioBuses.AddRange(snap.audio_buses);
            }
            _origBusCount = Project.AudioBuses.Count;
        }

        public VideoTrack AddVideoTrack(string name = null) => Project.AddVideoTrack(name);

        public AudioTrack AddAudioTrack(string name = null) => Project.AddAudioTrack(name);

        public void AddAudioBus(string name = null) => Project.AddAudioBus(name);

        public Marker AddMarker(double seconds, string label = "Marcador") => Project.AddMarker(seconds, label);

        // Vegas.Renderers (Scripting API Summary): os formatos de render do Neoveg.
        public Renderers Renderers { get; } = new Renderers();
        internal ulong _renderFn;
        internal ulong _renderToken;

        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        private delegate int RenderFn(ulong token, IntPtr req, int reqLen, IntPtr outBuf, int outCap);

        // Vegas.Render (Scripting API Summary): renderiza o trecho para o arquivo e
        // espera terminar. O estado atual de Mute/Solo das trilhas existentes é
        // aplicado antes de renderizar; demais alterações da timeline ainda
        // refletem o projeto como estava quando o script começou.
        public RenderStatus Render(RenderArgs args)
        {
            if (args is null)
            {
                throw new ArgumentNullException(nameof(args));
            }
            if (args.RenderTemplate == null)
            {
                throw new ArgumentException("Render: RenderArgs.RenderTemplate é obrigatório");
            }
            if (_renderFn == 0)
            {
                return RenderStatus.Failed;
            }
            long start = args.UseSelection ? Ticks(Transport.SelectionStart) : Ticks(args.Start);
            long length = args.UseSelection ? Ticks(Transport.SelectionLength) : Ticks(args.Length);
            var trackStates = new List<Dictionary<string, object>>();
            foreach (var tr in Project.Tracks)
            {
                if (tr != null && tr._origIndex >= 0)
                {
                    trackStates.Add(new Dictionary<string, object>
                    {
                        ["orig"] = tr._origIndex,
                        ["mute"] = tr.Mute,
                        ["solo"] = tr.Solo,
                    });
                }
            }
            string json = JsonSerializer.Serialize(new Dictionary<string, object>
            {
                ["output_file"] = args.OutputFile ?? "",
                ["start"] = start,
                ["length"] = length,
                ["format"] = args.RenderTemplate._format,
                ["track_states"] = trackStates,
            });
            byte[] req = Encoding.UTF8.GetBytes(json);
            IntPtr reqPtr = Marshal.AllocHGlobal(req.Length);
            const int cap = 4096;
            IntPtr outPtr = Marshal.AllocHGlobal(cap);
            try
            {
                Marshal.Copy(req, 0, reqPtr, req.Length);
                var fn = Marshal.GetDelegateForFunctionPointer<RenderFn>(new IntPtr(unchecked((long)_renderFn)));
                int n = fn(_renderToken, reqPtr, req.Length, outPtr, cap);
                if (n <= 0)
                {
                    return RenderStatus.Failed;
                }
                byte[] reply = new byte[n];
                Marshal.Copy(outPtr, reply, 0, n);
                using var doc = JsonDocument.Parse(reply);
                if (doc.RootElement.TryGetProperty("ok", out var ok) && ok.GetBoolean())
                {
                    return RenderStatus.Complete;
                }
                LastRenderError = doc.RootElement.TryGetProperty("error", out var e) ? e.GetString() : "";
                return RenderStatus.Failed;
            }
            finally
            {
                Marshal.FreeHGlobal(reqPtr);
                Marshal.FreeHGlobal(outPtr);
            }
        }

        // motivo do último Render que falhou (extensão do Neoveg)
        public string LastRenderError { get; private set; } = "";

        // Vegas.LoadDockView / ActivateDockView (Scripting API Summary): mostra a
        // janela da extensão. As mudanças feitas por ela entram no projeto na
        // sincronização seguinte (ExtensionHost.Sync).
        public void LoadDockView(DockableControl control) => ExtensionHost.ShowDock(control);
        public bool ActivateDockView(string internalName) => ExtensionHost.ActivateDock(internalName);

        // Vegas.SaveProject (Scripting API Summary): salva no arquivo atual. O
        // Neoveg salva quando o script termina, com as mudanças dele; sem
        // arquivo definido devolve false, como o VEGAS.
        public bool SaveProject()
        {
            if (string.IsNullOrEmpty(Project.FilePath))
            {
                return false;
            }
            RunCommand("file.save");
            return true;
        }

        // Vegas.SaveProjectDialog (Scripting API Summary): o diálogo Salvar como
        // abre quando o script termina (não durante), então o retorno diz só que
        // ele foi pedido; o caminho sugerido não é usado.
        public bool SaveProjectDialog(string defaultFilePath)
        {
            RunCommand("file.save_as");
            return true;
        }

        public void RunCommand(string commandId)
        {
            if (!string.IsNullOrWhiteSpace(commandId))
            {
                _commands.Add(commandId.Trim());
            }
        }

        public void ShowMessage(string message)
        {
            if (message != null)
            {
                _messages.Add(message);
            }
        }

        private static long Ticks(Timecode t) => t == null ? 0 : t._ticks;

        private static TakeOut TakeOutFor(Take t)
        {
            var o = new TakeOut { media_id = t.Media?._id ?? 0, offset = Ticks(t.Offset), name = t.Name ?? "" };
            if (t.Media is Subclip sc)
            {
                o.media_id = sc.ParentMedia._id;
                o.sub_start = sc._start;
                o.sub_length = Ticks(sc.Length);
                o.reverse = sc.IsReversed;
            }
            return o;
        }

        private static List<TakeOut> TakesOut(TrackEvent ev)
        {
            var list = new List<TakeOut>();
            foreach (var t in ev.Takes)
            {
                if (t == null)
                {
                    throw new InvalidOperationException("take nulo na lista de takes");
                }
                list.Add(TakeOutFor(t));
            }
            return list;
        }

        private static List<FxOut> FxOutList(Effects fx)
        {
            var list = new List<FxOut>();
            foreach (var e in fx)
            {
                var fo = new FxOut
                {
                    id = e._id,
                    unique_id = e.PlugIn.UniqueID ?? "",
                    bypass = e.Bypass,
                    preset = string.IsNullOrEmpty(e.Preset) ? null : e.Preset,
                    ofx_params = e.OfxChanged ? e.CurrentOfx() : null,
                };
                if (e.Keyframes.Count > 0)
                {
                    fo.keyframes = new List<FxKeyOut>();
                    foreach (var k in e.Keyframes)
                    {
                        fo.keyframes.Add(new FxKeyOut
                        {
                            time = Ticks(k.Time),
                            preset = string.IsNullOrEmpty(k.Preset) ? null : k.Preset,
                            curve = k.Curve.ToString(),
                        });
                    }
                }
                if (e.Parameters.Count > 0)
                {
                    fo.parameters = new List<FxParamOut>();
                    foreach (var p in e.Parameters)
                    {
                        fo.parameters.Add(new FxParamOut
                        {
                            name = p.Name ?? "",
                            value = p.Value,
                        });
                    }
                }
                list.Add(fo);
            }
            return list;
        }

        // snapshot da origem com os tempos andados `shift` (para comparar a cópia)
        private static List<FxSnap> ShiftFx(List<FxSnap> list, long shift)
        {
            var copy = JsonSerializer.Deserialize<List<FxSnap>>(JsonSerializer.Serialize(list ?? new List<FxSnap>()));
            foreach (var f in copy)
            {
                foreach (var k in f.keyframes ?? new List<FxKeySnap>())
                {
                    k.time -= shift;
                }
            }
            return copy;
        }

        private static List<EnvSnap> ShiftEnv(List<EnvSnap> list, long shift)
        {
            var copy = JsonSerializer.Deserialize<List<EnvSnap>>(JsonSerializer.Serialize(list ?? new List<EnvSnap>()));
            foreach (var e in copy)
            {
                foreach (var p in e.points ?? new List<EnvPointSnap>())
                {
                    p.x -= shift;
                }
            }
            return copy;
        }

        private static bool SameFx(List<FxOut> now, List<FxSnap> old)
        {
            old ??= new List<FxSnap>();
            if (now.Count != old.Count)
            {
                return false;
            }
            for (int i = 0; i < now.Count; i++)
            {
                var n = now[i];
                var o = old[i];
                if (n.id == 0 || n.id != o.id || n.bypass != o.bypass || n.ofx_params != null)
                {
                    return false;
                }
                if ((n.preset ?? "") != (o.preset ?? ""))
                {
                    return false;
                }
                var np = n.parameters ?? new List<FxParamOut>();
                var op = o.parameters ?? new List<FxParamSnap>();
                if (np.Count != op.Count)
                {
                    return false;
                }
                for (int j = 0; j < np.Count; j++)
                {
                    if (Math.Abs(np[j].value - op[j].value) > 1e-6)
                    {
                        return false;
                    }
                }
                var nk = n.keyframes ?? new List<FxKeyOut>();
                var ok = o.keyframes ?? new List<FxKeySnap>();
                if (nk.Count != ok.Count)
                {
                    return false;
                }
                for (int j = 0; j < nk.Count; j++)
                {
                    if (nk[j].time != ok[j].time
                        || (nk[j].preset ?? "") != (ok[j].preset ?? "")
                        || (nk[j].curve ?? "") != (ok[j].curve ?? ""))
                    {
                        return false;
                    }
                }
            }
            return true;
        }

        private static List<EnvOut> EnvOutList(Envelopes envs)
        {
            var list = new List<EnvOut>();
            foreach (var e in envs)
            {
                var o = new EnvOut { kind = e.Type.ToString() };
                foreach (var p in e.Points)
                {
                    o.points.Add(new EnvPointOut { x = Ticks(p.X), y = p.Y, curve = p.Curve.ToString() });
                }
                list.Add(o);
            }
            return list;
        }

        private static bool SameEnv(List<EnvOut> now, List<EnvSnap> old)
        {
            old ??= new List<EnvSnap>();
            if (now.Count != old.Count)
            {
                return false;
            }
            for (int i = 0; i < now.Count; i++)
            {
                var a = now[i];
                var o = old[i];
                var op = o.points ?? new List<EnvPointSnap>();
                if (a.kind != o.kind || a.points.Count != op.Count)
                {
                    return false;
                }
                for (int j = 0; j < op.Count; j++)
                {
                    if (a.points[j].x != op[j].x || a.points[j].y != op[j].y || a.points[j].curve != op[j].curve)
                    {
                        return false;
                    }
                }
            }
            return true;
        }

        private static bool SameTakes(List<TakeOut> now, List<TakeSnap> old)
        {
            old ??= new List<TakeSnap>();
            if (now.Count != old.Count)
            {
                return false;
            }
            for (int i = 0; i < now.Count; i++)
            {
                if (now[i].media_id != old[i].media_id
                    || now[i].offset != old[i].offset
                    || (now[i].name ?? "") != (old[i].name ?? ""))
                {
                    return false;
                }
            }
            return true;
        }

        // Devolve a lista FINAL de trilhas (com os eventos de cada uma, por
        // id), de marcadores, a seleção e o cursor. Cada item diz de onde
        // veio e só o que mudou, para nada se perder em silêncio (§0).
        // grupo do evento na saída: id original, ou negativo para um grupo novo
        // (mesmo número = mesmo grupo); 0 = fora de grupo
        private long GroupKey(TrackEvent ev)
        {
            int fresh = 0;
            foreach (var g in Project.TrackEventGroups)
            {
                if (g == null)
                {
                    continue;
                }
                if (g._origId == 0)
                {
                    fresh++;
                }
                if (g.Contains(ev))
                {
                    return g._origId != 0 ? (long)g._origId : -fresh;
                }
            }
            return 0;
        }

        internal OutputSnap BuildResult(InputSnap orig)
        {
            var tracksOut = new List<TrackOut>();
            var markersOut = new List<MarkerOut>();
            var addedBuses = new List<string>();
            var selectedEvents = new List<ulong>();

            var origTracks = orig.tracks ?? new List<TrackSnap>();
            var origEvents = new Dictionary<ulong, EventSnap>();
            foreach (var t in origTracks)
            {
                foreach (var e in t.events ?? new List<EventSnap>())
                {
                    origEvents[e.id] = e;
                }
            }
            var seenTracks = new HashSet<int>();
            var seenEvents = new HashSet<ulong>();
            var seenObjects = new HashSet<TrackEvent>(ReferenceEqualityComparer.Instance);
            foreach (var cur in Project.Tracks)
            {
                if (cur == null)
                {
                    continue;
                }
                var evOut = new List<EventOut>();
                foreach (var ev in cur.Events)
                {
                    if (ev == null)
                    {
                        continue;
                    }
                    if (!seenObjects.Add(ev))
                    {
                        throw new InvalidOperationException(
                            "o mesmo evento aparece mais de uma vez nas trilhas");
                    }
                    long st = Ticks(ev.Start), ln = Ticks(ev.Length);
                    long fi = Ticks(ev.FadeIn.Length), fo = Ticks(ev.FadeOut.Length);
                    var takesNow = TakesOut(ev);
                    int activeNow = ev.Takes.IndexOf(ev.ActiveTake);
                    List<PanCropKeySnap> PanCropOut(VideoEvent ve)
                    {
                        var list = new List<PanCropKeySnap>();
                        foreach (var kf in ve.VideoMotion.Keyframes)
                        {
                            list.Add(kf.ToSnap());
                        }
                        return list;
                    }
                    if (ev._isNew && ev._copyOf != 0)
                    {
                        // cópia (Split/Copy) de um evento do projeto: o Neoveg clona a
                        // origem; efeitos e envelopes só vão se o script os mudou
                        var fxCopy = FxOutList(ev.Effects);
                        var envCopy = EnvOutList(ev.Envelopes);
                        var aeCopy = ev as AudioEvent;
                        var veCopy = ev as VideoEvent;
                        evOut.Add(new EventOut
                        {
                            is_new = true,
                            copy_of = ev._copyOf,
                            shift = ev._shift,
                            selected = ev.Selected,
                            name = ev.Name ?? "",
                            start = st,
                            length = ln,
                            mute = ev.Mute,
                            locked = ev.Locked,
                            fade_in = fi,
                            fade_out = fo,
                            takes = takesNow,
                            active_take = activeNow,
                            rate_num = ev._rateNum,
                            rate_den = ev._rateDen,
                            group = GroupKey(ev) != 0 ? GroupKey(ev) : (long?)null,
                            effects = SameFx(fxCopy, ShiftFx(ev._snap?.effects, ev._shift)) ? null : fxCopy,
                            envelopes = SameEnv(envCopy, ShiftEnv(ev._snap?.envelopes, ev._shift)) ? null : envCopy,
                            channels = aeCopy != null ? aeCopy.Channels.ToString() : null,
                            maintain_aspect = veCopy != null ? veCopy.MaintainAspectRatio : (bool?)null,
                            scale_to_fill = veCopy != null ? veCopy.VideoMotion.ScaleToFill : (bool?)null,
                            pan_crop = veCopy != null && veCopy.VideoMotion._dirty ? PanCropOut(veCopy) : null
                        });
                        continue;
                    }
                    if (ev._isNew)
                    {
                        // evento criado pelo script: vai inteiro, sem id
                        var aeNew = ev as AudioEvent;
                        var veNew = ev as VideoEvent;
                        evOut.Add(new EventOut
                        {
                            is_new = true,
                            selected = ev.Selected,
                            name = string.IsNullOrWhiteSpace(ev.Name) ? null : ev.Name,
                            start = st,
                            length = ln,
                            mute = ev.Mute ? true : (bool?)null,
                            locked = ev.Locked ? true : (bool?)null,
                            fade_in = fi != 0 ? fi : (long?)null,
                            fade_out = fo != 0 ? fo : (long?)null,
                            takes = takesNow,
                            active_take = activeNow,
                            effects = ev.Effects.Count > 0 ? FxOutList(ev.Effects) : null,
                            envelopes = ev.Envelopes.Count > 0 ? EnvOutList(ev.Envelopes) : null,
                            group = GroupKey(ev) != 0 ? GroupKey(ev) : (long?)null,
                            channels = aeNew != null && aeNew.Channels != ChannelRemapping.None ? aeNew.Channels.ToString() : null,
                            maintain_aspect = veNew != null && !veNew.MaintainAspectRatio ? false : (bool?)null,
                            scale_to_fill = veNew != null && !veNew.VideoMotion.ScaleToFill ? false : (bool?)null,
                            pan_crop = veNew != null && veNew.VideoMotion._dirty ? PanCropOut(veNew) : null
                        });
                        continue;
                    }
                    if (!seenEvents.Add(ev._id))
                    {
                        throw new InvalidOperationException(
                            "o mesmo evento aparece mais de uma vez nas trilhas");
                    }
                    if (!origEvents.TryGetValue(ev._id, out var oe))
                    {
                        throw new InvalidOperationException("evento desconhecido");
                    }
                    if (ev.Selected)
                    {
                        selectedEvents.Add(ev._id);
                    }
                    bool takesChanged = !SameTakes(takesNow, oe.takes) || activeNow != oe.active_take;
                    var fxNow = FxOutList(ev.Effects);
                    var envNow = EnvOutList(ev.Envelopes);
                    var aeCur = ev as AudioEvent;
                    var veCur = ev as VideoEvent;
                    string chNow = aeCur?.Channels.ToString();
                    evOut.Add(new EventOut
                    {
                        id = ev._id,
                        name = (ev.Name ?? "") != (oe.name ?? "") ? (ev.Name ?? "") : null,
                        start = st != oe.start ? st : (long?)null,
                        length = ln != oe.length ? ln : (long?)null,
                        mute = ev.Mute != oe.mute ? ev.Mute : (bool?)null,
                        locked = ev.Locked != oe.locked ? ev.Locked : (bool?)null,
                        fade_in = fi != oe.fade_in ? fi : (long?)null,
                        fade_out = fo != oe.fade_out ? fo : (long?)null,
                        takes = takesChanged ? takesNow : null,
                        active_take = takesChanged ? activeNow : (int?)null,
                        effects = SameFx(fxNow, oe.effects) ? null : fxNow,
                        envelopes = SameEnv(envNow, oe.envelopes) ? null : envNow,
                        rate_num = ev._rateNum != oe.rate_num || ev._rateDen != oe.rate_den ? ev._rateNum : (ulong?)null,
                        rate_den = ev._rateNum != oe.rate_num || ev._rateDen != oe.rate_den ? ev._rateDen : (ulong?)null,
                        group = GroupKey(ev) != (long)oe.group ? GroupKey(ev) : (long?)null,
                        channels = aeCur != null && chNow != (oe.channels ?? "None") ? chNow : null,
                        maintain_aspect = veCur != null && veCur.MaintainAspectRatio != oe.maintain_aspect ? veCur.MaintainAspectRatio : (bool?)null,
                        scale_to_fill = veCur != null && veCur.VideoMotion.ScaleToFill != oe.scale_to_fill ? veCur.VideoMotion.ScaleToFill : (bool?)null,
                        pan_crop = veCur != null && veCur.VideoMotion._dirty ? PanCropOut(veCur) : null
                    });
                }
                if (cur._origIndex >= 0)
                {
                    if (!seenTracks.Add(cur._origIndex))
                    {
                        throw new InvalidOperationException(
                            "a mesma trilha aparece mais de uma vez em Project.Tracks");
                    }
                    TrackSnap old = null;
                    for (int j = 0; j < origTracks.Count; j++)
                    {
                        if (origTracks[j].index == cur._origIndex)
                        {
                            old = origTracks[j];
                            break;
                        }
                    }
                    if (old == null)
                    {
                        throw new InvalidOperationException("trilha original desconhecida");
                    }
                    var trFx = FxOutList(cur.Effects);
                    var trEnv = EnvOutList(cur.Envelopes);
                    tracksOut.Add(new TrackOut
                    {
                        orig = cur._origIndex,
                        is_video = cur.IsVideo(),
                        name = (cur.Name ?? "") != (old.name ?? "") ? (cur.Name ?? "") : null,
                        mute = cur.Mute != old.mute ? cur.Mute : (bool?)null,
                        solo = cur.Solo != old.solo ? cur.Solo : (bool?)null,
                        selected = cur.Selected,
                        events = evOut,
                        effects = SameFx(trFx, old.effects) ? null : trFx,
                        envelopes = SameEnv(trEnv, old.envelopes) ? null : trEnv
                    });
                }
                else
                {
                    tracksOut.Add(new TrackOut
                    {
                        orig = -1,
                        is_video = cur.IsVideo(),
                        name = string.IsNullOrWhiteSpace(cur.Name) ? null : cur.Name,
                        mute = cur.Mute ? true : (bool?)null,
                        solo = cur.Solo ? true : (bool?)null,
                        selected = cur.Selected,
                        events = evOut,
                        effects = cur.Effects.Count > 0 ? FxOutList(cur.Effects) : null,
                        envelopes = cur.Envelopes.Count > 0 ? EnvOutList(cur.Envelopes) : null
                    });
                }
            }

            var origMarkers = new Dictionary<int, MarkerSnap>();
            foreach (var om in orig.markers ?? new List<MarkerSnap>())
            {
                origMarkers[om.orig] = om;
            }
            var seenMarkers = new HashSet<int>();
            foreach (var mk in Project.Markers)
            {
                if (mk == null)
                {
                    continue;
                }
                long ticks = Ticks(mk.Position);
                string label = mk.Label ?? "";
                if (mk._origIndex >= 0 && origMarkers.TryGetValue(mk._origIndex, out var old))
                {
                    if (!seenMarkers.Add(mk._origIndex))
                    {
                        throw new InvalidOperationException(
                            "o mesmo marcador aparece mais de uma vez em Project.Markers");
                    }
                    markersOut.Add(new MarkerOut
                    {
                        orig = mk._origIndex,
                        ticks = ticks != old.position_ticks ? ticks : (long?)null,
                        label = label != (old.label ?? "") ? label : null
                    });
                }
                else
                {
                    markersOut.Add(new MarkerOut
                    {
                        orig = -1,
                        ticks = ticks,
                        label = label
                    });
                }
            }

            var cmdMarkersOut = new List<CommandMarkerOut>();
            var origCmdMarkers = new Dictionary<int, CommandMarkerSnap>();
            foreach (var oc in orig.command_markers ?? new List<CommandMarkerSnap>())
            {
                origCmdMarkers[oc.orig] = oc;
            }
            var seenCmdMarkers = new HashSet<int>();
            foreach (var cm in Project.CommandMarkers)
            {
                if (cm == null)
                {
                    continue;
                }
                long ticks = Ticks(cm.Position);
                string ctype = cm.CommandType?.Name ?? "";
                string param = cm.CommandParameter ?? "";
                string comment = cm.Comment ?? "";
                if (cm._origIndex >= 0 && origCmdMarkers.TryGetValue(cm._origIndex, out var old))
                {
                    if (!seenCmdMarkers.Add(cm._origIndex))
                    {
                        throw new InvalidOperationException(
                            "o mesmo marcador de comando aparece mais de uma vez em Project.CommandMarkers");
                    }
                    cmdMarkersOut.Add(new CommandMarkerOut
                    {
                        orig = cm._origIndex,
                        ticks = ticks != old.position_ticks ? ticks : (long?)null,
                        command_type = ctype != (old.command_type ?? "") ? ctype : null,
                        parameter = param != (old.parameter ?? "") ? param : null,
                        comment = comment != (old.comment ?? "") ? comment : null
                    });
                }
                else
                {
                    cmdMarkersOut.Add(new CommandMarkerOut
                    {
                        orig = -1,
                        ticks = ticks,
                        command_type = ctype,
                        parameter = param,
                        comment = comment
                    });
                }
            }

            var mediaEffectsOut = new List<MediaFxOut>();
            var origMediaFx = new Dictionary<ulong, List<FxSnap>>();
            foreach (var ms in orig.media ?? new List<MediaSnap>())
            {
                origMediaFx[ms.id] = ms.effects ?? new List<FxSnap>();
            }
            var seenMediaFx = new HashSet<ulong>();
            foreach (var m in Project.MediaPool)
            {
                if (m == null || m is Subclip || !seenMediaFx.Add(m._id))
                {
                    continue;
                }
                var fxNow = FxOutList(m.Effects);
                origMediaFx.TryGetValue(m._id, out var fxOld);
                if (!SameFx(fxNow, fxOld))
                {
                    mediaEffectsOut.Add(new MediaFxOut
                    {
                        media_id = m._id,
                        effects = fxNow
                    });
                }
            }

            var regionsOut = new List<RegionOut>();
            var origRegions = orig.regions ?? new List<RegionSnap>();
            var seenRegions = new HashSet<int>();
            foreach (var rg in Project.Regions)
            {
                if (rg == null)
                {
                    continue;
                }
                long rt = Ticks(rg.Position), rl = Ticks(rg.Length);
                string rlabel = rg.Label ?? "";
                if (rg._origIndex >= 0 && rg._origIndex < origRegions.Count)
                {
                    if (!seenRegions.Add(rg._origIndex))
                    {
                        throw new InvalidOperationException(
                            "a mesma região aparece mais de uma vez em Project.Regions");
                    }
                    var old = origRegions[rg._origIndex];
                    regionsOut.Add(new RegionOut
                    {
                        orig = rg._origIndex,
                        ticks = rt != old.start_ticks ? rt : (long?)null,
                        length = rl != old.length_ticks ? rl : (long?)null,
                        label = rlabel != (old.label ?? "") ? rlabel : null
                    });
                }
                else
                {
                    regionsOut.Add(new RegionOut { orig = -1, ticks = rt, length = rl, label = rlabel });
                }
            }

            for (int i = _origBusCount; i < Project.AudioBuses.Count; i++)
            {
                var bus = Project.AudioBuses[i];
                addedBuses.Add(string.IsNullOrWhiteSpace(bus) ? null : bus);
            }

            long cur_t = Ticks(Transport.CursorPosition);
            long sel_s = Ticks(Transport.SelectionStart), sel_l = Ticks(Transport.SelectionLength);
            return new OutputSnap
            {
                ok = true,
                protocol = 6,
                messages = _messages,
                commands = _commands,
                tracks = tracksOut,
                added_buses = addedBuses,
                markers = markersOut,
                command_markers = cmdMarkersOut,
                media_effects = mediaEffectsOut,
                regions = regionsOut,
                selected_events = selectedEvents,
                cursor_ticks = cur_t != orig.cursor_ticks ? cur_t : (long?)null,
                sel_start_ticks = sel_s != orig.sel_start_ticks || sel_l != orig.sel_length_ticks ? sel_s : (long?)null,
                sel_length_ticks = sel_s != orig.sel_start_ticks || sel_l != orig.sel_length_ticks ? sel_l : (long?)null
            };
        }
    }

    internal sealed class TakeSnap
    {
        public ulong media_id { get; set; }
        public long offset { get; set; }
        public string name { get; set; }
    }

    internal sealed class MediaSnap
    {
        public ulong id { get; set; }
        public string path { get; set; }
        public string name { get; set; }
        public bool has_video { get; set; }
        public bool has_audio { get; set; }
        public bool generated { get; set; }
        public long length { get; set; }
        public int width { get; set; }
        public int height { get; set; }
        public double fps { get; set; }
        public List<FxSnap> effects { get; set; }
    }

    internal sealed class ProbeReplySnap
    {
        public bool ok { get; set; }
        public string error { get; set; }
        public MediaSnap media { get; set; }
    }

    internal sealed class TakeOut
    {
        public ulong media_id { get; set; }
        public long offset { get; set; }
        public string name { get; set; }
        public long? sub_start { get; set; }
        public long? sub_length { get; set; }
        public bool reverse { get; set; }
    }

    internal sealed class FxParamSnap
    {
        public string name { get; set; }
        public double value { get; set; }
        public double min { get; set; }
        public double max { get; set; }
        public double default_value { get; set; }
    }

    internal sealed class FxKeySnap
    {
        public long time { get; set; }
        public string preset { get; set; }
        public string curve { get; set; }
    }

    internal sealed class FxSnap
    {
        public ulong id { get; set; }
        public string unique_id { get; set; }
        public string name { get; set; }
        public bool bypass { get; set; }
        public string preset { get; set; }
        public List<FxParamSnap> parameters { get; set; }
        public List<FxKeySnap> keyframes { get; set; }
        public List<OfxParamSnap> ofx_params { get; set; }
    }

    internal sealed class OfxKeySnap
    {
        public long time { get; set; }
        public double[] values { get; set; }
    }

    internal sealed class OfxParamSnap
    {
        public string name { get; set; }
        public string label { get; set; }
        public string kind { get; set; }
        public double[] values { get; set; }
        public double display_min { get; set; }
        public double display_max { get; set; }
        public List<string> choices { get; set; }
        public List<OfxKeySnap> keys { get; set; }
    }

    internal sealed class PluginSnap
    {
        public string unique_id { get; set; }
        public string name { get; set; }
        public bool is_audio { get; set; }
        public bool is_ofx { get; set; }
    }

    internal sealed class PanCropKeySnap
    {
        public long t { get; set; }
        public float cx { get; set; } = 0.5f;
        public float cy { get; set; } = 0.5f;
        public float size { get; set; } = 1.0f;
        public float rot { get; set; }
        public float ratio { get; set; } = 1.0f;
        public bool flip_h { get; set; }
        public bool flip_v { get; set; }
        public float smoothness { get; set; }
        public string curve { get; set; }
    }

    internal sealed class EventSnap
    {
        public ulong id { get; set; }
        public string name { get; set; }
        public long start { get; set; }
        public long length { get; set; }
        public bool mute { get; set; }
        public bool locked { get; set; }
        public long fade_in { get; set; }
        public long fade_out { get; set; }
        public List<TakeSnap> takes { get; set; }
        public int active_take { get; set; }
        public List<FxSnap> effects { get; set; }
        public List<EnvSnap> envelopes { get; set; }
        public ulong rate_num { get; set; } = 1;
        public ulong rate_den { get; set; } = 1;
        public ulong group { get; set; }
        public string channels { get; set; }
        public bool maintain_aspect { get; set; } = true;
        public bool scale_to_fill { get; set; } = true;
        public List<PanCropKeySnap> pan_crop { get; set; }
    }

    internal sealed class TrackSnap
    {
        public int index { get; set; }
        public string name { get; set; }
        public bool is_video { get; set; }
        public bool mute { get; set; }
        public bool solo { get; set; }
        public List<EventSnap> events { get; set; }
        public List<FxSnap> effects { get; set; }
        public List<EnvSnap> envelopes { get; set; }
    }

    internal sealed class MarkerSnap
    {
        public int orig { get; set; }
        public long position_ticks { get; set; }
        public string label { get; set; }
    }

    internal sealed class CommandMarkerSnap
    {
        public int orig { get; set; }
        public long position_ticks { get; set; }
        public string command_type { get; set; }
        public string parameter { get; set; }
        public string comment { get; set; }
    }

    internal sealed class RegionSnap
    {
        public long start_ticks { get; set; }
        public long length_ticks { get; set; }
        public string label { get; set; }
    }

    internal sealed class RegionOut
    {
        public int orig { get; set; }
        public long? ticks { get; set; }
        public long? length { get; set; }
        public string label { get; set; }
    }

    internal sealed class InputSnap
    {
        public string result_path { get; set; }
        public string target_assembly_path { get; set; }
        public long fps_num { get; set; }
        public long fps_den { get; set; }
        public long cursor_ticks { get; set; }
        public long sel_start_ticks { get; set; }
        public long sel_length_ticks { get; set; }
        public int selected_track { get; set; } = -1;
        public List<ulong> selected_events { get; set; }
        public List<TrackSnap> tracks { get; set; }
        public List<MarkerSnap> markers { get; set; }
        public List<CommandMarkerSnap> command_markers { get; set; }
        public List<RegionSnap> regions { get; set; }
        public List<string> audio_buses { get; set; }
        public List<MediaSnap> media { get; set; }
        public List<PluginSnap> plugins { get; set; }
        public ulong probe_fn { get; set; }
        public ulong ui_fn { get; set; }
        public ulong probe_token { get; set; }
        public string project_path { get; set; }
        public List<string> extension_paths { get; set; }
        public string extension_command { get; set; }
        public ulong host_window { get; set; }
        public int width { get; set; }
        public int height { get; set; }
        public int sample_rate { get; set; }
        public ulong render_fn { get; set; }
        public List<RenderFormatSnap> render_formats { get; set; }
        // eventos a disparar nas extensões (ExtensionHost.Notify)
        public List<ExtEventSnap> events { get; set; }
    }

    internal sealed class ExtEventSnap
    {
        public string name { get; set; }
        // ProjectOpening: arquivo; RenderFinished: arquivo de saída
        public string file { get; set; }
        // RenderFinished: Complete, Canceled ou Failed
        public string status { get; set; }
        public string error { get; set; }
        public int percent { get; set; }
    }

    internal sealed class RenderFormatSnap
    {
        public int index { get; set; }
        public string name { get; set; }
        public string ext { get; set; }
        public int video_streams { get; set; }
        public int audio_streams { get; set; }
    }

    internal sealed class FxParamOut
    {
        public string name { get; set; }
        public double value { get; set; }
    }

    internal sealed class FxKeyOut
    {
        public long time { get; set; }
        public string preset { get; set; }
        public string curve { get; set; }
    }

    internal sealed class FxOut
    {
        public ulong id { get; set; }
        public string unique_id { get; set; }
        public bool bypass { get; set; }
        public string preset { get; set; }
        public List<FxParamOut> parameters { get; set; }
        public List<FxKeyOut> keyframes { get; set; }
        public List<OfxParamSnap> ofx_params { get; set; }
    }

    internal sealed class EventOut
    {
        public ulong id { get; set; }
        public string name { get; set; }
        public long? start { get; set; }
        public long? length { get; set; }
        public bool? mute { get; set; }
        public bool? locked { get; set; }
        public long? fade_in { get; set; }
        public long? fade_out { get; set; }
        public bool is_new { get; set; }
        public bool selected { get; set; }
        public List<TakeOut> takes { get; set; }
        public int? active_take { get; set; }
        public List<FxOut> effects { get; set; }
        public List<EnvOut> envelopes { get; set; }
        public ulong? copy_of { get; set; }
        public long shift { get; set; }
        public ulong? rate_num { get; set; }
        public ulong? rate_den { get; set; }
        public long? group { get; set; }
        public string channels { get; set; }
        public bool? maintain_aspect { get; set; }
        public bool? scale_to_fill { get; set; }
        public List<PanCropKeySnap> pan_crop { get; set; }
    }

    internal sealed class TrackOut
    {
        public int orig { get; set; }
        public bool is_video { get; set; }
        public string name { get; set; }
        public bool? mute { get; set; }
        public bool? solo { get; set; }
        public bool selected { get; set; }
        public List<EventOut> events { get; set; } = new List<EventOut>();
        public List<FxOut> effects { get; set; }
        public List<EnvOut> envelopes { get; set; }
    }

    internal sealed class MarkerOut
    {
        public int orig { get; set; }
        public long? ticks { get; set; }
        public string label { get; set; }
    }

    internal sealed class CommandMarkerOut
    {
        public int orig { get; set; }
        public long? ticks { get; set; }
        public string command_type { get; set; }
        public string parameter { get; set; }
        public string comment { get; set; }
    }

    internal sealed class MediaFxOut
    {
        public ulong media_id { get; set; }
        public List<FxOut> effects { get; set; }
    }

    internal sealed class OutputSnap
    {
        public bool ok { get; set; }
        public string error { get; set; }
        public List<string> messages { get; set; } = new List<string>();
        public List<string> commands { get; set; } = new List<string>();
        public int protocol { get; set; }
        public List<TrackOut> tracks { get; set; } = new List<TrackOut>();
        public List<string> added_buses { get; set; } = new List<string>();
        public List<MarkerOut> markers { get; set; } = new List<MarkerOut>();
        public List<CommandMarkerOut> command_markers { get; set; } = new List<CommandMarkerOut>();
        public List<MediaFxOut> media_effects { get; set; } = new List<MediaFxOut>();
        public List<RegionOut> regions { get; set; } = new List<RegionOut>();
        public List<ulong> selected_events { get; set; } = new List<ulong>();
        public bool docks_open { get; set; }
        public long? cursor_ticks { get; set; }
        public long? sel_start_ticks { get; set; }
        public long? sel_length_ticks { get; set; }
    }

    internal sealed class NeovegScriptLoadContext : AssemblyLoadContext
    {
        private readonly string _baseDir;

        public NeovegScriptLoadContext(string baseDir) : base(isCollectible: true)
        {
            _baseDir = baseDir;
        }

        protected override Assembly Load(AssemblyName assemblyName)
        {
            if (string.Equals(assemblyName.Name, "ScriptPortal.Vegas", StringComparison.OrdinalIgnoreCase)
                || string.Equals(assemblyName.Name, "NeovegScript", StringComparison.OrdinalIgnoreCase))
            {
                return typeof(Vegas).Assembly;
            }
            // .dll do VEGAS Pro 13 ou anterior: os tipos dela ficam em Sony.Vegas, que
            // não existe aqui (só ScriptPortal.Vegas, como no VEGAS 14+)
            // (o erro de carga vira a explicação em DescribeFailure)
            if (string.Equals(assemblyName.Name, "Sony.Vegas", StringComparison.OrdinalIgnoreCase))
            {
                return null;
            }
            // .dll do .NET Framework 4.8 com WinForms, fora do Windows: usa a camada
            // de Forms própria, que está neste mesmo assembly
            if (string.Equals(assemblyName.Name, "System.Windows.Forms", StringComparison.OrdinalIgnoreCase)
                && typeof(Vegas).Assembly.GetType("System.Windows.Forms.Form", throwOnError: false) != null)
            {
                return typeof(Vegas).Assembly;
            }
            if (!string.IsNullOrEmpty(_baseDir) && !string.IsNullOrEmpty(assemblyName.Name))
            {
                string cand = Path.Combine(_baseDir, assemblyName.Name + ".dll");
                if (File.Exists(cand))
                {
                    return LoadFromAssemblyPath(cand);
                }
            }
            return null;
        }
    }

    // Extensões (Scripting API Summary: ICustomCommandModule, CustomCommand,
    // CommandCategory). Uma extensão é carregada uma vez e registra comandos; cada
    // comando roda sobre o estado atual do projeto e vira um passo de desfazer.
    public enum CommandCategory
    {
        File,
        Edit,
        View,
        Insert,
        Tools,
        Options,
        Help
    }

    // DockableControl e DockWindowStyle (Scripting API Summary): janela de uma
    // extensão. No Neoveg ela abre como janela própria do Windows.
    public enum DockWindowStyle
    {
        Docked,
        Floating
    }

    // Argumentos e delegates dos eventos (Scripting API Summary). Os campos e as
    // propriedades seguem o que a documentação lista, para uma .dll compilada
    // para o VEGAS achar o mesmo membro.
    public class ProjectOpeningEventArgs : EventArgs
    {
        public String ProjectFile;
        public ProjectOpeningEventArgs(String projectFile) { ProjectFile = projectFile ?? ""; }
    }

    public delegate void ProjectOpeningEventHandler(Object sender, ProjectOpeningEventArgs args);

    public class CreateJumpListEventArgs : EventArgs
    {
        public String CommandLineKeyString { get; set; } = "";
        public String MainString { get; set; } = "";
        public String DescString { get; set; } = "";
        public String CategoryString { get; set; } = "";
    }

    public delegate void CreateJumpListEventHandler(Object sender, CreateJumpListEventArgs args);

    public class RenderStatusEventArgs : EventArgs
    {
        public RenderStatus Status;
        public Int32 Result;
        public String ErrorMessage = "";
        public Int32 PercentComplete;
        public String TimeElapsed = "";
        public String TimeLeft = "";
        public String FilePath = "";
        public Boolean fCloseOnComplete;
        public Int64 cFrame;
        public Int64 iFrame;
        public Int64 totalBytes;
        public String Description = "";
        public String ResultDescription()
        {
            if (!string.IsNullOrEmpty(ErrorMessage))
            {
                return ErrorMessage;
            }
            return Status.ToString();
        }
    }

    public delegate void RenderStatusEventHandler(Object sender, RenderStatusEventArgs args);

    public class MissingMediaEventArgs : EventArgs
    {
        public MissingMediaEventArgs(String missingMedia) { MissingMedia = missingMedia ?? ""; }
        public String MissingMedia { get; }
        public Boolean IgnoreMissingMedia { get; set; }
    }

    public delegate void MissingMediaEventHandler(Object sender, MissingMediaEventArgs args);

    public class EnumEventArgs : EventArgs
    {
        public Int32 value;
    }

    public delegate void EnumEventHandler(Object sender, EnumEventArgs args);

    public class CaptionDoubleClickEventArgs : EventArgs
    {
        public Boolean NoSizeChange { get; internal set; }
        public Boolean GenericSizeChange { get; set; }
        public System.Drawing.Size ControlSize { get; set; }
    }

    public delegate void CaptionDoubleClickEventHandler(Object sender, CaptionDoubleClickEventArgs args);

    public class DockableControl : System.Windows.Forms.UserControl
    {
        public DockableControl(string internalName)
        {
            InternalName = internalName ?? "";
            DisplayName = InternalName;
        }
        public string InternalName { get; }
        [System.ComponentModel.DesignerSerializationVisibility(System.ComponentModel.DesignerSerializationVisibility.Hidden)]
        public string DisplayName { get; set; }
        [System.ComponentModel.DesignerSerializationVisibility(System.ComponentModel.DesignerSerializationVisibility.Hidden)]
        public System.Drawing.Size DefaultFloatingSize { get; set; } = new System.Drawing.Size(420, 320);
        [System.ComponentModel.DesignerSerializationVisibility(System.ComponentModel.DesignerSerializationVisibility.Hidden)]
        public DockWindowStyle DefaultDockWindowStyle { get; set; } = DockWindowStyle.Floating;
        [System.ComponentModel.DesignerSerializationVisibility(System.ComponentModel.DesignerSerializationVisibility.Hidden)]
        public bool PersistDockWindowState { get; set; }
        // InstanceName (Scripting API Summary): o nome que identifica a janela.
        [System.ComponentModel.DesignerSerializationVisibility(System.ComponentModel.DesignerSerializationVisibility.Hidden)]
        public string InstanceName => InternalName;

        // Eventos (Scripting API Summary: DockableControl). O Neoveg dispara
        // Loaded, WindowMove, Closing e Closed; a janela fica flutuante, então
        // ParentWindowChanged e CaptionDoubleClick não ocorrem, e o fechamento
        // do Neoveg ainda não passa por AppWindowClosing/AppWindowClosed.
        public event EventHandler ParentWindowChanged;
        public event CaptionDoubleClickEventHandler CaptionDoubleClick;
        public event EventHandler WindowMove;
        public event System.ComponentModel.CancelEventHandler Closing;
        public event EventHandler Closed;
        public event System.ComponentModel.CancelEventHandler AppWindowClosing;
        public event EventHandler AppWindowClosed;
        public event EventHandler Loaded;

        protected void OnParentWindowChanged(EventArgs args) => ParentWindowChanged?.Invoke(this, args);
        protected virtual void OnCaptionDoubleClick(CaptionDoubleClickEventArgs args) => CaptionDoubleClick?.Invoke(this, args);
        protected virtual void OnWindowMove(EventArgs args) => WindowMove?.Invoke(this, args);
        protected virtual void OnClosing(System.ComponentModel.CancelEventArgs args) => Closing?.Invoke(this, args);
        protected virtual void OnClosed(EventArgs args) => Closed?.Invoke(this, args);
        protected virtual void OnAppWindowClosing(System.ComponentModel.CancelEventArgs args) => AppWindowClosing?.Invoke(this, args);
        protected virtual void OnAppWindowClosed(EventArgs args) => AppWindowClosed?.Invoke(this, args);
        protected virtual void OnLoaded(EventArgs args) => Loaded?.Invoke(this, args);

        // Close (Scripting API Summary): fecha a janela da extensão.
        public void Close() => ExtensionHost.CloseDock(this);

        // chamadas pela janela do host; um erro da extensão não derruba a
        // thread da interface: vai para a barra de status na próxima sincronização
        internal void RaiseLoaded() => ExtensionHost.Guard("Loaded", () => OnLoaded(EventArgs.Empty));
        internal void RaiseWindowMove() => ExtensionHost.Guard("WindowMove", () => OnWindowMove(EventArgs.Empty));
        internal void RaiseClosed() => ExtensionHost.Guard("Closed", () => OnClosed(EventArgs.Empty));
        internal bool RaiseClosing()
        {
            var args = new System.ComponentModel.CancelEventArgs();
            ExtensionHost.Guard("Closing", () => OnClosing(args));
            return args.Cancel;
        }
    }

    public interface ICustomCommandModule
    {
        void InitializeModule(Vegas vegas);
        System.Collections.ICollection GetCustomCommands();
    }

    public class CustomCommand
    {
        internal string _id = "";
        public CustomCommand(CommandCategory category, string name)
        {
            Category = category;
            Name = name ?? "";
            DisplayName = Name;
        }
        // membros da Scripting API Summary (CustomCommand); uma .dll compilada
        // para o VEGAS acha cada um pela assinatura exata
        public CommandCategory Category { get; }
        public string Name { get; }
        public string FullName => Parent == null ? Name : Parent.FullName + "." + Name;
        public string DisplayName { get; set; }
        public string FullDisplayName => Parent == null ? DisplayName : Parent.FullDisplayName + " > " + DisplayName;
        public CustomCommand Parent { get; private set; }
        public UInt32 ID { get; internal set; }
        public string MenuItemName { get; set; }
        public string IconFile { get; set; } = "";
        public string MenuSelectMessage { get; set; } = "";
        public string HelpText { get; set; } = "";
        public bool CanAddToKeybindings { get; set; } = true;
        public bool CanAddToToolbar { get; set; } = true;
        public bool CanAddToMenu { get; set; } = true;
        public bool Checked { get; set; }
        public bool Enabled { get; set; } = true;
        public System.Collections.Generic.List<CustomCommand> Children { get; } = new System.Collections.Generic.List<CustomCommand>();
        public bool HasChildren() => Children.Count > 0;
        public bool AddChild(CustomCommand child)
        {
            if (child == null || child == this || Children.Contains(child))
            {
                return false;
            }
            child.Parent = this;
            Children.Add(child);
            return true;
        }
        public ICollection<CustomCommand> GetChildren() => Children;
        public void InvokeCommand(string argument) => RaiseInvoked();
        // rótulo do menu: MenuItemName quando a extensão define
        internal string MenuLabel => !string.IsNullOrWhiteSpace(MenuItemName) ? MenuItemName
            : string.IsNullOrWhiteSpace(DisplayName) ? Name : DisplayName;
        public event EventHandler Invoked;
        public event EventHandler MenuPopup;
        public event EventHandler MenuItemChecked;
        internal void RaiseInvoked()
        {
            MenuPopup?.Invoke(this, EventArgs.Empty);
            Invoked?.Invoke(this, EventArgs.Empty);
        }
        internal bool HasInvoked => Invoked != null;
    }

    internal sealed class ExtCommandOut
    {
        public string id { get; set; }
        public string name { get; set; }
        public string display_name { get; set; }
        public string category { get; set; }
        public string parent { get; set; }
        public string extension { get; set; }
        public bool enabled { get; set; }
        public bool is_checked { get; set; }
    }

    internal sealed class ExtLoadOut
    {
        public bool ok { get; set; } = true;
        public string error { get; set; }
        public int protocol { get; set; }
        public List<ExtCommandOut> commands { get; set; } = new List<ExtCommandOut>();
        public List<string> errors { get; set; } = new List<string>();
    }

    // contexto permanente de uma extensão (não descarrega: a extensão fica viva)
    internal sealed class NeovegExtensionLoadContext : AssemblyLoadContext
    {
        private readonly string _baseDir;
        public NeovegExtensionLoadContext(string baseDir) : base(isCollectible: false) { _baseDir = baseDir; }
        protected override Assembly Load(AssemblyName assemblyName)
        {
            if (string.Equals(assemblyName.Name, "ScriptPortal.Vegas", StringComparison.OrdinalIgnoreCase))
            {
                return typeof(Vegas).Assembly;
            }
            if (string.Equals(assemblyName.Name, "Sony.Vegas", StringComparison.OrdinalIgnoreCase))
            {
                return null;
            }
            if (string.Equals(assemblyName.Name, "System.Windows.Forms", StringComparison.OrdinalIgnoreCase)
                && typeof(Vegas).Assembly.GetType("System.Windows.Forms.Form", throwOnError: false) != null)
            {
                return typeof(Vegas).Assembly;
            }
            if (!string.IsNullOrEmpty(_baseDir) && !string.IsNullOrEmpty(assemblyName.Name))
            {
                string cand = Path.Combine(_baseDir, assemblyName.Name + ".dll");
                if (File.Exists(cand))
                {
                    return LoadFromAssemblyPath(cand);
                }
            }
            return null;
        }
    }

    public static class ExtensionHost
    {
        private static Vegas s_vegas;
        private static readonly HashSet<string> s_loaded = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        private static readonly Dictionary<string, CustomCommand> s_commands = new Dictionary<string, CustomCommand>();
        private static readonly List<ExtCommandOut> s_list = new List<ExtCommandOut>();
        // os módulos ficam vivos enquanto o Neoveg roda
        private static readonly List<object> s_modules = new List<object>();
        private const int MaxCommands = 512;

        // thread da interface das janelas de extensão (STA, laço de mensagens do
        // WinForms); tudo que mexe no Vegas enquanto há janela aberta passa por ela
        private static System.Threading.SynchronizationContext s_ui;
        private static readonly Dictionary<string, System.Windows.Forms.Form> s_docks =
            new Dictionary<string, System.Windows.Forms.Form>(StringComparer.Ordinal);
        // snapshot do último estado sincronizado com o Neoveg
        private static InputSnap s_baseline;
        // janela principal do Neoveg (dona das janelas de extensão)
        private static ulong s_hostWindow;

        private static bool FormsShim => typeof(Vegas).Assembly.GetType("System.Windows.Forms.Form", throwOnError: false) != null;

        private static void OnUi(Action body)
        {
            if (s_ui == null)
            {
                body();
                return;
            }
            ExceptionDispatchInfo failure = null;
            s_ui.Send(_ =>
            {
                try { body(); } catch (Exception ex) { failure = ExceptionDispatchInfo.Capture(ex); }
            }, null);
            failure?.Throw();
        }

        private static void EnsureUi()
        {
            if (s_ui != null)
            {
                return;
            }
            var ready = new System.Threading.ManualResetEventSlim(false);
            var t = new System.Threading.Thread(() =>
            {
                // um controle cria o contexto de sincronização do WinForms na thread
                var root = new System.Windows.Forms.Form();
                _ = root.Handle;
                s_ui = System.Threading.SynchronizationContext.Current;
                ready.Set();
                typeof(System.Windows.Forms.Application).GetMethod("Run", Type.EmptyTypes)?.Invoke(null, null);
            });
            t.SetApartmentState(System.Threading.ApartmentState.STA);
            t.IsBackground = true;
            t.Name = "neoveg-extension-ui";
            t.Start();
            ready.Wait();
            if (s_ui == null)
            {
                throw new NotSupportedException("não foi possível iniciar a interface das extensões");
            }
        }

        internal static void ShowDock(DockableControl control)
        {
            if (control is null)
            {
                throw new ArgumentNullException(nameof(control));
            }
            if (!OperatingSystem.IsWindows() || FormsShim)
            {
                throw new NotSupportedException("janelas de extensão (LoadDockView) só funcionam no Windows por enquanto");
            }
            EnsureUi();
            OnUi(() =>
            {
                if (s_docks.TryGetValue(control.InternalName, out var open))
                {
                    open.Activate();
                    return;
                }
                var f = new System.Windows.Forms.Form
                {
                    Text = (string.IsNullOrEmpty(control.DisplayName) ? control.InternalName : control.DisplayName) + " - Neoveg",
                    ClientSize = control.DefaultFloatingSize,
                };
                control.Dock = System.Windows.Forms.DockStyle.Fill;
                f.Controls.Add(control);
                string key = control.InternalName;
                f.FormClosed += (s, e) => s_docks.Remove(key);
                f.FormClosing += (s, e) =>
                {
                    if (control.RaiseClosing())
                    {
                        e.Cancel = true;
                    }
                };
                f.FormClosed += (s, e) => control.RaiseClosed();
                f.Shown += (s, e) => control.RaiseLoaded();
                // Move só existe no WinForms de verdade
                typeof(System.Windows.Forms.Form).GetEvent("Move")
                    ?.AddEventHandler(f, new EventHandler((s, e) => control.RaiseWindowMove()));
                s_docks[key] = f;
                // dona da janela principal do Neoveg: minimiza e volta junto com ela
                // e fica por cima só dela, não dos outros programas
                IntPtr main = new IntPtr(unchecked((long)s_hostWindow));
                var showOwned = typeof(System.Windows.Forms.Form).GetMethod(
                    "Show", new[] { typeof(System.Windows.Forms.IWin32Window) });
                if (main != IntPtr.Zero && showOwned != null)
                {
                    showOwned.Invoke(f, new object[] { new OwnerWindow(main) });
                }
                else
                {
                    f.Show();
                }
            });
        }

        private sealed class OwnerWindow : System.Windows.Forms.IWin32Window
        {
            public OwnerWindow(IntPtr handle) { Handle = handle; }
            public IntPtr Handle { get; }
        }

        internal static bool ActivateDock(string internalName)
        {
            bool found = false;
            OnUi(() =>
            {
                if (internalName != null && s_docks.TryGetValue(internalName, out var f))
                {
                    f.Activate();
                    found = true;
                }
            });
            return found;
        }

        // erros dos eventos das janelas, entregues na próxima sincronização
        private static readonly List<string> s_pendingErrors = new List<string>();
        private const int MaxPendingErrors = 32;

        internal static void Guard(string what, Action body)
        {
            try
            {
                body();
            }
            catch (Exception ex)
            {
                lock (s_pendingErrors)
                {
                    if (s_pendingErrors.Count < MaxPendingErrors)
                    {
                        s_pendingErrors.Add(what + ": " + NeovegBridge.Describe(ex));
                    }
                }
            }
        }

        private static void TakePendingErrors(List<string> into)
        {
            lock (s_pendingErrors)
            {
                into.AddRange(s_pendingErrors);
                s_pendingErrors.Clear();
            }
        }

        internal static void CloseDock(DockableControl control)
        {
            if (control == null || s_ui == null)
            {
                return;
            }
            OnUi(() =>
            {
                if (s_docks.TryGetValue(control.InternalName, out var f))
                {
                    f.Close();
                }
            });
        }

        private static string J(object o) => JsonSerializer.Serialize(o);

        // Eventos de mudança entre dois estados do projeto, na ordem em que o
        // VEGAS os documenta.
        internal static List<string> ChangeEvents(InputSnap a, InputSnap b)
        {
            var found = new List<string>();
            var ta = a.tracks ?? new List<TrackSnap>();
            var tb = b.tracks ?? new List<TrackSnap>();
            bool trackCount = ta.Count != tb.Count;
            bool trackState = false;
            for (int i = 0; i < Math.Min(ta.Count, tb.Count); i++)
            {
                var x = ta[i];
                var y = tb[i];
                if (x.name != y.name || x.mute != y.mute || x.solo != y.solo || x.is_video != y.is_video
                    || J(x.effects) != J(y.effects) || J(x.envelopes) != J(y.envelopes))
                {
                    trackState = true;
                }
            }
            var ea = EventsById(ta);
            var eb = EventsById(tb);
            bool evCount = ea.Count != eb.Count;
            bool evState = false, evTime = false, evData = false;
            foreach (var kv in ea)
            {
                if (!eb.TryGetValue(kv.Key, out var yb))
                {
                    evCount = true;
                    continue;
                }
                var (ti, x) = kv.Value;
                var (tj, y) = yb;
                if (ti != tj || x.start != y.start || x.length != y.length)
                {
                    evTime = true;
                }
                if (x.name != y.name || x.mute != y.mute || x.locked != y.locked || x.fade_in != y.fade_in
                    || x.fade_out != y.fade_out || x.rate_num != y.rate_num || x.rate_den != y.rate_den
                    || J(x.effects) != J(y.effects) || J(x.envelopes) != J(y.envelopes))
                {
                    evState = true;
                }
                if (x.active_take != y.active_take || J(x.takes) != J(y.takes))
                {
                    evData = true;
                }
            }
            // a seleção é estado do evento no VEGAS
            if (J(Sorted(a.selected_events)) != J(Sorted(b.selected_events)))
            {
                evState = true;
            }
            if (trackCount) found.Add("TrackCountChanged");
            if (trackState) found.Add("TrackStateChanged");
            if (evCount) found.Add("TrackEventCountChanged");
            if (evState) found.Add("TrackEventStateChanged");
            if (evTime) found.Add("TrackEventTimeChanged");
            if (J(a.markers) != J(b.markers) || J(a.command_markers) != J(b.command_markers)) found.Add("MarkersChanged");
            if (J(MediaIds(a)) != J(MediaIds(b))) found.Add("MediaPoolChanged");
            if (evData) found.Add("TrackEventDataChanged");
            if (a.selected_track != b.selected_track) found.Add("TrackSelectionChanged");
            return found;
        }

        private static Dictionary<ulong, (int, EventSnap)> EventsById(List<TrackSnap> tracks)
        {
            var d = new Dictionary<ulong, (int, EventSnap)>();
            for (int i = 0; i < tracks.Count; i++)
            {
                foreach (var e in tracks[i].events ?? new List<EventSnap>())
                {
                    d[e.id] = (i, e);
                }
            }
            return d;
        }

        private static List<ulong> Sorted(List<ulong> ids)
        {
            var l = new List<ulong>(ids ?? new List<ulong>());
            l.Sort();
            return l;
        }

        private static List<ulong> MediaIds(InputSnap s)
        {
            var l = new List<ulong>();
            foreach (var m in s.media ?? new List<MediaSnap>())
            {
                l.Add(m.id);
            }
            l.Sort();
            return l;
        }

        private static EventArgs ArgsFor(ExtEventSnap e)
        {
            switch (e.name)
            {
                case "ProjectOpening":
                    return new ProjectOpeningEventArgs(e.file);
                case "RenderProgress":
                case "RenderFinished":
                    var status = Enum.TryParse<RenderStatus>(e.status, out var st) ? st : RenderStatus.Unknown;
                    return new RenderStatusEventArgs
                    {
                        Status = status,
                        // HRESULT: 0 = sucesso, E_FAIL na falha, E_ABORT no cancelamento
                        Result = status == RenderStatus.Complete ? 0
                            : status == RenderStatus.Canceled ? unchecked((int)0x80004004) : unchecked((int)0x80004005),
                        ErrorMessage = e.error ?? "",
                        PercentComplete = Math.Clamp(e.percent, 0, 100),
                        FilePath = e.file ?? "",
                    };
                default:
                    return EventArgs.Empty;
            }
        }

        // Avisa as extensões do que aconteceu no Neoveg. Com o projeto mudado
        // desde a última base, recarrega o Vegas e dispara os eventos de mudança;
        // depois os eventos pedidos (ProjectOpened, AppActivated, RenderFinished...).
        // O resultado traz o que os inscritos mudaram, como o de um script.
        public static int Notify(IntPtr argsPtr, int sizeBytes)
        {
            string resultPath = null;
            try
            {
                var snap = JsonSerializer.Deserialize<InputSnap>(Marshal.PtrToStringUTF8(argsPtr, sizeBytes));
                resultPath = snap?.result_path;
                if (snap == null || string.IsNullOrWhiteSpace(resultPath))
                {
                    return 2;
                }
                if (s_vegas == null)
                {
                    File.WriteAllText(resultPath, JsonSerializer.Serialize(new OutputSnap { ok = true, protocol = 6 }));
                    return 0;
                }
                s_hostWindow = snap.host_window;
                var events = snap.events ?? new List<ExtEventSnap>();
                OutputSnap result = null;
                Action run = () =>
                {
                    var errors = new List<string>();
                    TakePendingErrors(errors);
                    bool opened = false;
                    // antes de trocar o estado: o projeto que fecha ainda está carregado
                    foreach (var e in events)
                    {
                        if (e.name == "ProjectOpening" || e.name == "ProjectClosed")
                        {
                            s_vegas.RaiseEvent(e.name, ArgsFor(e), errors);
                        }
                        opened |= e.name == "ProjectOpened";
                    }
                    var before = s_baseline;
                    var changes = before == null ? new List<string>() : ChangeEvents(before, snap);
                    if (before == null || changes.Count > 0 || opened)
                    {
                        s_vegas.Reload(snap);
                        s_baseline = snap;
                    }
                    // projeto novo não é mudança de trilhas e eventos
                    if (!opened)
                    {
                        foreach (var name in changes)
                        {
                            s_vegas.RaiseEvent(name, EventArgs.Empty, errors);
                        }
                    }
                    foreach (var e in events)
                    {
                        if (e.name != "ProjectOpening" && e.name != "ProjectClosed")
                        {
                            s_vegas.RaiseEvent(e.name, ArgsFor(e), errors);
                        }
                    }
                    result = s_vegas.BuildResult(s_baseline);
                    result.docks_open = s_docks.Count > 0;
                    result.messages.AddRange(errors);
                };
                if (s_ui != null)
                {
                    OnUi(run);
                }
                else
                {
                    NeovegBridge.RunOnSta(run);
                }
                File.WriteAllText(resultPath, JsonSerializer.Serialize(result));
                return 0;
            }
            catch (Exception ex)
            {
                var inner = ex is TargetInvocationException tie && tie.InnerException != null ? tie.InnerException : ex;
                if (!string.IsNullOrWhiteSpace(resultPath))
                {
                    try { File.WriteAllText(resultPath, JsonSerializer.Serialize(new OutputSnap { ok = false, error = NeovegBridge.Describe(inner) })); } catch { }
                }
                return 1;
            }
        }

        // Recarrega o Vegas a partir do estado atual do Neoveg (nova base).
        public static int Reload(IntPtr argsPtr, int sizeBytes)
        {
            try
            {
                var snap = JsonSerializer.Deserialize<InputSnap>(Marshal.PtrToStringUTF8(argsPtr, sizeBytes));
                if (snap == null || s_vegas == null)
                {
                    return 2;
                }
                OnUi(() =>
                {
                    s_vegas.Reload(snap);
                    s_baseline = snap;
                });
                s_hostWindow = snap.host_window;
                return 0;
            }
            catch
            {
                return 1;
            }
        }

        // O que as janelas de extensão mudaram desde a base (mesmo formato do
        // resultado de um script). Sem janela aberta, docks_open = false.
        public static int Sync(IntPtr argsPtr, int sizeBytes)
        {
            string resultPath = null;
            try
            {
                var req = JsonSerializer.Deserialize<InputSnap>(Marshal.PtrToStringUTF8(argsPtr, sizeBytes));
                resultPath = req?.result_path;
                if (string.IsNullOrWhiteSpace(resultPath))
                {
                    return 2;
                }
                OutputSnap outSnap = null;
                OnUi(() =>
                {
                    if (s_vegas != null && s_baseline != null && s_docks.Count > 0)
                    {
                        outSnap = s_vegas.BuildResult(s_baseline);
                        outSnap.docks_open = true;
                    }
                });
                outSnap ??= new OutputSnap { ok = true, protocol = 6 };
                TakePendingErrors(outSnap.messages);
                File.WriteAllText(resultPath, JsonSerializer.Serialize(outSnap));
                return 0;
            }
            catch (Exception ex)
            {
                if (!string.IsNullOrWhiteSpace(resultPath))
                {
                    try { File.WriteAllText(resultPath, JsonSerializer.Serialize(new OutputSnap { ok = false, error = NeovegBridge.Describe(ex) })); } catch { }
                }
                return 1;
            }
        }

        // Carrega as .dll de extensões (as já carregadas ficam como estão) e devolve
        // todos os comandos registrados. Uma extensão que falha não impede as outras.
        public static int Load(IntPtr argsPtr, int sizeBytes)
        {
            InputSnap snap = null;
            var res = new ExtLoadOut { protocol = 1 };
            try
            {
                snap = JsonSerializer.Deserialize<InputSnap>(Marshal.PtrToStringUTF8(argsPtr, sizeBytes));
                if (snap == null || string.IsNullOrWhiteSpace(snap.result_path))
                {
                    return 2;
                }
                if (s_vegas == null)
                {
                    s_vegas = new Vegas(snap);
                }
                else
                {
                    OnUi(() => s_vegas.Reload(snap));
                }
                s_baseline = snap;
                s_hostWindow = snap.host_window;
                foreach (var path in snap.extension_paths ?? new List<string>())
                {
                    string full;
                    try { full = Path.GetFullPath(path); } catch { continue; }
                    if (!s_loaded.Add(full) || !NeovegBridge.ReferencesVegasApi(full))
                    {
                        continue;
                    }
                    try
                    {
                        LoadOne(full);
                    }
                    catch (Exception ex)
                    {
                        var inner = ex is TargetInvocationException tie && tie.InnerException != null ? tie.InnerException : ex;
                        res.errors.Add(Path.GetFileName(full) + ": " + NeovegBridge.Describe(inner));
                    }
                }
                res.commands = s_list;
            }
            catch (Exception ex)
            {
                res.ok = false;
                res.error = NeovegBridge.Describe(ex);
            }
            if (snap != null && !string.IsNullOrWhiteSpace(snap.result_path))
            {
                File.WriteAllText(snap.result_path, JsonSerializer.Serialize(res));
            }
            return res.ok ? 0 : 1;
        }

        private static void LoadOne(string full)
        {
            var ctx = new NeovegExtensionLoadContext(Path.GetDirectoryName(full));
            var asm = ctx.LoadFromAssemblyPath(full);
            Type[] types;
            try { types = asm.GetTypes(); } catch (ReflectionTypeLoadException e) { types = e.Types; }
            string ext = Path.GetFileNameWithoutExtension(full);
            foreach (var t in types)
            {
                // como no VEGAS: só módulos com construtor público sem parâmetros
                if (t == null || t.IsAbstract || !typeof(ICustomCommandModule).IsAssignableFrom(t)
                    || t.GetConstructor(Type.EmptyTypes) == null)
                {
                    continue;
                }
                var module = (ICustomCommandModule)Activator.CreateInstance(t);
                module.InitializeModule(s_vegas);
                s_modules.Add(module);
                var cmds = module.GetCustomCommands();
                if (cmds == null)
                {
                    continue;
                }
                foreach (var o in cmds)
                {
                    if (o is CustomCommand c)
                    {
                        Register(c, null, ext);
                    }
                }
            }
        }

        private static void Register(CustomCommand c, string parent, string ext)
        {
            if (s_list.Count >= MaxCommands)
            {
                throw new InvalidOperationException("extensões demais: limite de " + MaxCommands + " comandos");
            }
            c.ID = (uint)s_list.Count + 1;
            c._id = "ext." + s_list.Count;
            s_commands[c._id] = c;
            s_list.Add(new ExtCommandOut
            {
                id = c._id,
                name = c.Name,
                display_name = c.MenuLabel,
                category = c.Category.ToString(),
                parent = parent,
                extension = ext,
                enabled = c.Enabled,
                is_checked = c.Checked,
            });
            foreach (var child in c.Children)
            {
                Register(child, c._id, ext);
            }
        }

        // Roda um comando sobre o estado atual do projeto; o resultado é o mesmo de
        // um script (um passo de desfazer).
        public static int Invoke(IntPtr argsPtr, int sizeBytes)
        {
            string resultPath = null;
            try
            {
                var snap = JsonSerializer.Deserialize<InputSnap>(Marshal.PtrToStringUTF8(argsPtr, sizeBytes));
                if (snap == null || string.IsNullOrWhiteSpace(snap.result_path))
                {
                    return 2;
                }
                resultPath = snap.result_path;
                if (s_vegas == null || string.IsNullOrEmpty(snap.extension_command)
                    || !s_commands.TryGetValue(snap.extension_command, out var cmd))
                {
                    File.WriteAllText(resultPath, JsonSerializer.Serialize(new OutputSnap
                    {
                        ok = false,
                        error = "comando de extensão desconhecido: " + (snap.extension_command ?? ""),
                    }));
                    return 1;
                }
                s_hostWindow = snap.host_window;
                OutputSnap result = null;
                Action run = () =>
                {
                    s_vegas.Reload(snap);
                    cmd.RaiseInvoked();
                    result = s_vegas.BuildResult(snap);
                    result.docks_open = s_docks.Count > 0;
                };
                if (s_ui != null)
                {
                    OnUi(run);
                }
                else
                {
                    NeovegBridge.RunOnSta(run);
                }
                File.WriteAllText(resultPath, JsonSerializer.Serialize(result));
                return 0;
            }
            catch (Exception ex)
            {
                var inner = ex is TargetInvocationException tie && tie.InnerException != null ? tie.InnerException : ex;
                if (!string.IsNullOrWhiteSpace(resultPath))
                {
                    try
                    {
                        File.WriteAllText(resultPath, JsonSerializer.Serialize(new OutputSnap { ok = false, error = NeovegBridge.Describe(inner) }));
                    }
                    catch { }
                }
                return 1;
            }
        }
    }

    public static class NeovegBridge
    {
        public static int RunEntry(IntPtr argsPtr, int sizeBytes)
        {
            // o script roda noutro método: quando ele volta, nada mais aponta para o
            // assembly do script e o contexto descartável pode ser coletado (o arquivo
            // da .dll fica livre)
            WeakReference ctxRef = null;
            int rc = RunEntryCore(argsPtr, sizeBytes, ref ctxRef);
            for (int i = 0; ctxRef != null && ctxRef.IsAlive && i < 10; i++)
            {
                GC.Collect();
                GC.WaitForPendingFinalizers();
            }
            return rc;
        }

        // a .dll referencia a API do VEGAS (ScriptPortal.Vegas ou Sony.Vegas)?
        internal static bool ReferencesVegasApi(string path)
        {
            try
            {
                using var fs = File.OpenRead(path);
                using var pe = new System.Reflection.PortableExecutable.PEReader(fs);
                if (!pe.HasMetadata)
                {
                    return false;
                }
                var md = System.Reflection.Metadata.PEReaderExtensions.GetMetadataReader(pe);
                foreach (var h in md.AssemblyReferences)
                {
                    string n = md.GetString(md.GetAssemblyReference(h).Name);
                    if (n == "ScriptPortal.Vegas" || n == "Sony.Vegas")
                    {
                        return true;
                    }
                }
            }
            catch
            {
            }
            return false;
        }

        [System.Runtime.CompilerServices.MethodImpl(System.Runtime.CompilerServices.MethodImplOptions.NoInlining)]
        private static int RunEntryCore(IntPtr argsPtr, int sizeBytes, ref WeakReference ctxRef)
        {
            if (argsPtr == IntPtr.Zero || sizeBytes <= 0)
            {
                return 2;
            }
            string resultPath = null;
            NeovegScriptLoadContext loadCtx = null;
            try
            {
                string json = Marshal.PtrToStringUTF8(argsPtr, sizeBytes);
                var snap = JsonSerializer.Deserialize<InputSnap>(json);
                if (snap == null || string.IsNullOrWhiteSpace(snap.result_path))
                {
                    return 2;
                }
                resultPath = snap.result_path;
                Assembly targetAsm = typeof(NeovegBridge).Assembly;
                if (!string.IsNullOrWhiteSpace(snap.target_assembly_path))
                {
                    string fullTarget = Path.GetFullPath(snap.target_assembly_path);
                    loadCtx = new NeovegScriptLoadContext(Path.GetDirectoryName(fullTarget));
                    // .dll feita para o VEGAS: pelo caminho, para Assembly.Location ser o
                    // arquivo do script (esses scripts acham a própria pasta por ele); o
                    // contexto é coletado no fim para soltar o arquivo. As outras vêm dos
                    // bytes e o arquivo nunca fica preso (com `dynamic`, o .NET guarda os
                    // tipos em cache e o contexto não é coletado).
                    if (ReferencesVegasApi(fullTarget))
                    {
                        targetAsm = loadCtx.LoadFromAssemblyPath(fullTarget);
                    }
                    else
                    {
                        byte[] raw = File.ReadAllBytes(fullTarget);
                        using var ms = new MemoryStream(raw, writable: false);
                        targetAsm = loadCtx.LoadFromStream(ms);
                    }

                    var foreignBridge = targetAsm.GetType("ScriptPortal.Vegas.NeovegBridge", throwOnError: false);
                    if (foreignBridge != null && foreignBridge != typeof(NeovegBridge))
                    {
                        var foreignEntry = foreignBridge.GetMethod(
                            "RunEntry",
                            BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Static,
                            null,
                            new[] { typeof(IntPtr), typeof(int) },
                            null
                        );
                        if (foreignEntry != null)
                        {
                            snap.target_assembly_path = null;
                            string fwdJson = JsonSerializer.Serialize(snap);
                            int fwdBytes = Encoding.UTF8.GetByteCount(fwdJson);
                            IntPtr fwdPtr = Marshal.StringToCoTaskMemUTF8(fwdJson);
                            try
                            {
                                object rc = foreignEntry.Invoke(null, new object[] { fwdPtr, fwdBytes });
                                return rc is int code ? code : 0;
                            }
                            finally
                            {
                                Marshal.ZeroFreeCoTaskMemUTF8(fwdPtr);
                            }
                        }
                    }
                }

                var vegas = new Vegas(snap);
                bool invoked = InvokeUserEntryPoint(targetAsm, vegas);
                if (!invoked)
                {
                    var err = new OutputSnap
                    {
                        ok = false,
                        error = "método EntryPoint.FromVegas(Vegas) ou Main() não encontrado no script C#/.NET"
                    };
                    File.WriteAllText(resultPath, JsonSerializer.Serialize(err));
                    return 1;
                }
                var outSnap = vegas.BuildResult(snap);
                File.WriteAllText(resultPath, JsonSerializer.Serialize(outSnap));
                return 0;
            }
            catch (Exception ex)
            {
                var inner = ex is TargetInvocationException tie && tie.InnerException != null ? tie.InnerException : ex;
                if (!string.IsNullOrWhiteSpace(resultPath))
                {
                    try
                    {
                        var err = new OutputSnap
                        {
                            ok = false,
                            error = DescribeFailure(inner)
                        };
                        File.WriteAllText(resultPath, JsonSerializer.Serialize(err));
                    }
                    catch { }
                }
                return 1;
            }
            finally
            {
                if (loadCtx != null)
                {
                    ctxRef = new WeakReference(loadCtx);
                    try { loadCtx.Unload(); } catch { }
                    loadCtx = null;
                }
            }
        }

        // Scripts do VEGAS foram escritos para o .NET Framework 4.8; o Neoveg roda no .NET
        // moderno. Quando a falha vem de uma API que não existe mais (ou só existe no
        // Windows), a mensagem diz isso em vez de só o nome da exceção.
        internal static string Describe(Exception ex) => DescribeFailure(ex);

        // roda numa thread STA no Windows (diálogos do WinForms), relançando a exceção
        internal static void RunOnSta(Action body)
        {
            if (!OperatingSystem.IsWindows()
                || System.Threading.Thread.CurrentThread.GetApartmentState() == System.Threading.ApartmentState.STA)
            {
                body();
                return;
            }
            ExceptionDispatchInfo failure = null;
            var sta = new System.Threading.Thread(() =>
            {
                try { body(); } catch (Exception ex) { failure = ExceptionDispatchInfo.Capture(ex); }
            });
            sta.SetApartmentState(System.Threading.ApartmentState.STA);
            sta.IsBackground = true;
            sta.Start();
            sta.Join();
            failure?.Throw();
        }

        private static string DescribeFailure(Exception ex)
        {
            string basic = ex.GetType().Name + ": " + ex.Message;
            string file = (ex as FileNotFoundException)?.FileName ?? (ex as FileLoadException)?.FileName;
            if (file != null && file.StartsWith("Sony.Vegas", StringComparison.OrdinalIgnoreCase))
            {
                return "esta .dll foi compilada para a API Sony.Vegas (VEGAS Pro 13 ou anterior); "
                    + "abra o script .cs original no Neoveg, que o converte para ScriptPortal.Vegas";
            }
            bool missingApi = ex is PlatformNotSupportedException
                || ex is MissingMethodException
                || ex is MissingFieldException
                || ex is TypeLoadException
                || (ex is FileNotFoundException fnf
                    && fnf.FileName != null
                    && (fnf.FileName.StartsWith("System.", StringComparison.OrdinalIgnoreCase)
                        || fnf.FileName.StartsWith("Microsoft.", StringComparison.OrdinalIgnoreCase)));
            if (ex is NotSupportedException && (ex.Message ?? "").Contains("BinaryFormatter"))
            {
                return basic + " (o BinaryFormatter foi removido do .NET moderno; o script precisa guardar os dados de outro jeito)";
            }
            if (missingApi && (ex.Message ?? "").Contains("ScriptPortal.Vegas"))
            {
                return basic + " (a API do VEGAS no Neoveg ainda não tem este membro)";
            }
            return missingApi
                ? basic + " (o script usa uma API do .NET Framework 4.8 que não existe no .NET usado pelo Neoveg)"
                : basic;
        }

        // No Windows o script roda numa thread STA, como no VEGAS: os diálogos
        // do WinForms (OpenFileDialog, FolderBrowserDialog...) exigem STA. A
        // exceção do script é relançada igual, com a pilha original.
        private static bool InvokeUserEntryPoint(Assembly asm, Vegas vegas)
        {
            if (!OperatingSystem.IsWindows()
                || System.Threading.Thread.CurrentThread.GetApartmentState() == System.Threading.ApartmentState.STA)
            {
                return InvokeUserEntryPointCore(asm, vegas);
            }
            bool invoked = false;
            ExceptionDispatchInfo failure = null;
            var sta = new System.Threading.Thread(() =>
            {
                try
                {
                    invoked = InvokeUserEntryPointCore(asm, vegas);
                }
                catch (Exception ex)
                {
                    failure = ExceptionDispatchInfo.Capture(ex);
                }
            });
            sta.SetApartmentState(System.Threading.ApartmentState.STA);
            sta.IsBackground = true;
            sta.Start();
            sta.Join();
            failure?.Throw();
            return invoked;
        }

        private static bool InvokeUserEntryPointCore(Assembly asm, Vegas vegas)
        {
            Type[] types;
            try
            {
                types = asm.GetTypes();
            }
            catch (ReflectionTypeLoadException rtle)
            {
                types = rtle.Types;
            }
            const BindingFlags flags =
                BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Instance | BindingFlags.Static;
            bool sawForeignVegasParam = false;

            foreach (var passType in new[] { typeof(Vegas), typeof(object) })
            {
                foreach (var ty in types)
                {
                    if (ty == null || ty.Namespace == "ScriptPortal.Vegas")
                    {
                        continue;
                    }
                    var mi = ty.GetMethod("FromVegas", flags, null, new[] { passType }, null);
                    if (mi != null && (mi.IsStatic || !ty.IsAbstract))
                    {
                        object target = mi.IsStatic ? null : Activator.CreateInstance(ty, nonPublic: true);
                        mi.Invoke(target, new object[] { vegas });
                        return true;
                    }
                    if (passType == typeof(Vegas))
                    {
                        foreach (var cand in ty.GetMethods(flags))
                        {
                            if (cand.Name != "FromVegas")
                            {
                                continue;
                            }
                            var ps = cand.GetParameters();
                            if (ps.Length == 1 && ps[0].ParameterType.FullName == "ScriptPortal.Vegas.Vegas")
                            {
                                sawForeignVegasParam = true;
                            }
                        }
                    }
                }
            }

            if (sawForeignVegasParam)
            {
                throw new InvalidOperationException(
                    "parâmetro 'ScriptPortal.Vegas.Vegas' incompatível em assembly externo; compile referenciando ScriptPortal.Vegas ou use 'FromVegas(dynamic vegas)'"
                );
            }

            foreach (var ty in types)
            {
                if (ty == null || ty.Namespace == "ScriptPortal.Vegas")
                {
                    continue;
                }
                foreach (var mainName in new[] { "Main", "<Main>$" })
                {
                    var mainNoArg = mainName == "Main"
                        ? ty.GetMethod(mainName, BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Static, null, Type.EmptyTypes, null)
                        : null;
                    if (mainNoArg != null)
                    {
                        mainNoArg.Invoke(null, null);
                        return true;
                    }
                    var mainArgs = ty.GetMethod(
                        mainName,
                        BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Static,
                        null,
                        new[] { typeof(string[]) },
                        null
                    );
                    if (mainArgs != null)
                    {
                        mainArgs.Invoke(null, new object[] { Array.Empty<string>() });
                        return true;
                    }
                }
            }
            return false;
        }
    }
}
"#;

fn media_snap(m: &MediaItem, fx: &[FxInstance], lang: neoveg_common::Language) -> ScriptMediaSnap {
    let (path, generated) = match &m.source {
        MediaSource::File { path } | MediaSource::NestedProject { path } => (path.clone(), false),
        MediaSource::ImageSequence { paths, .. } => {
            (paths.first().cloned().unwrap_or_default(), false)
        }
        MediaSource::Generated(_) => (String::new(), true),
        MediaSource::Sequence { id } => (format!("sequence:{id}"), false),
    };
    ScriptMediaSnap {
        id: m.id,
        path,
        name: m.name.clone(),
        has_video: m.has_video,
        has_audio: m.has_audio,
        generated,
        length: m.duration.map_or(0, |d| d.0.max(0)),
        width: m.width,
        height: m.height,
        fps: m
            .fps
            .map_or(0.0, |f| f64::from(f.num) / f64::from(f.den.max(1))),
        effects: fx_snaps(fx, lang),
    }
}

// ---------------------------------------------------------------------------
// Importação de mídia durante o script (MediaPool.AddMedia, new Media(path))
// ---------------------------------------------------------------------------

/// Limite de arquivos que um script importa numa execução.
const MAX_SCRIPT_IMPORTS: usize = 64;
/// Limite do caminho recebido do script, em bytes.
pub(crate) const MAX_PROBE_PATH_BYTES: usize = 32 * 1024;

/// Maior pedido de render vindo do script.
pub(crate) const MAX_RENDER_REQUEST_BYTES: usize = 256 * 1024;

/// Projeto de cada execução, como estava quando o script começou (`Vegas.Render`).
static RENDER_RUNS: Mutex<BTreeMap<u64, Arc<neoveg_engine::model::Project>>> =
    Mutex::new(BTreeMap::new());

fn render_runs() -> MutexGuard<'static, BTreeMap<u64, Arc<neoveg_engine::model::Project>>> {
    RENDER_RUNS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Estado atual de Mute/Solo de uma trilha original para `Vegas.Render`.
#[derive(Deserialize)]
struct ScriptRenderTrackState {
    orig: usize,
    mute: bool,
    solo: bool,
}

/// Pedido de `Vegas.Render`: arquivo, trecho (ticks), formato (`RenderFormat::ALL`)
/// e estado atual de Mute/Solo das trilhas originais.
#[derive(Deserialize)]
struct ScriptRenderRequest {
    output_file: String,
    start: i64,
    length: i64,
    format: usize,
    #[serde(default)]
    track_states: Vec<ScriptRenderTrackState>,
}

#[derive(Serialize)]
struct ScriptRenderReply {
    ok: bool,
    error: String,
}

/// `Vegas.Render`: renderiza o trecho do projeto (com o estado atual de
/// Mute/Solo das trilhas originais) para o arquivo pedido, com o mesmo motor do
/// `--render`. Responde `{ok, error}` em JSON; nunca entra em pânico (§0).
pub(crate) fn render_for_script(token: u64, raw: &[u8]) -> Vec<u8> {
    let reply = match render_inner(token, raw) {
        Ok(()) => ScriptRenderReply {
            ok: true,
            error: String::new(),
        },
        Err(e) => ScriptRenderReply {
            ok: false,
            error: truncate_str(&e, 1024),
        },
    };
    serde_json::to_vec(&reply).unwrap_or_default()
}

fn render_inner(token: u64, raw: &[u8]) -> Result<(), String> {
    use neoveg_engine::render::{self, RenderFormat, RenderProgress, RenderSettings};
    let req: ScriptRenderRequest =
        serde_json::from_slice(raw).map_err(|e| format!("pedido de render inválido: {e}"))?;
    let base_project = render_runs()
        .get(&token)
        .cloned()
        .ok_or("render fora de uma execução de script")?;
    let project = if req.track_states.is_empty() {
        base_project
    } else {
        if req.track_states.len() > MAX_SCRIPT_ITEMS {
            return Err("estado de trilhas no pedido de render excede o limite".into());
        }
        let mut p = (*base_project).clone();
        for st in &req.track_states {
            if let Some(tr) = p.tracks.get_mut(st.orig) {
                tr.mute = st.mute;
                tr.solo = st.solo;
            }
        }
        Arc::new(p)
    };
    let format = *RenderFormat::ALL
        .get(req.format)
        .ok_or("RenderTemplate desconhecido")?;
    let out = PathBuf::from(req.output_file.trim());
    if out.as_os_str().is_empty() {
        return Err("RenderArgs.OutputFile vazio".into());
    }
    if !out
        .parent()
        .is_some_and(|d| d.as_os_str().is_empty() || d.is_dir())
    {
        return Err(format!("a pasta de '{}' não existe", out.display()));
    }
    if req.start < 0 || req.length <= 0 {
        return Err("trecho de render vazio ou negativo".into());
    }
    let start = Ticks::from_raw(req.start);
    let end = Ticks::from_raw(
        req.start
            .checked_add(req.length)
            .ok_or("fim do render fora do limite")?,
    );
    let cache = media::MediaCache::default();
    for m in &project.media {
        let mut m = m.clone();
        if let Ok(imp) = media::load_entry(&mut m) {
            cache.insert(m.id, imp.entry);
        }
    }
    let settings = RenderSettings {
        format,
        path: out,
        width: project.settings.width,
        height: project.settings.height,
        start,
        end,
        ..RenderSettings::default()
    };
    render::run(&project, &cache, &settings, &RenderProgress::default())
        .map_err(|e| format!("{e:#}"))
}

/// Mídia importada por execução de script. Só entra no projeto se o script
/// terminar sem erro (§0: nada muda num script que falha).
static PROBE_RUNS: Mutex<BTreeMap<u64, Vec<MediaItem>>> = Mutex::new(BTreeMap::new());

fn probe_runs() -> MutexGuard<'static, BTreeMap<u64, Vec<MediaItem>>> {
    PROBE_RUNS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Registro de uma execução; removido ao sair, com erro ou não.
struct ProbeRun(u64);

impl ProbeRun {
    fn start(token: u64) -> Self {
        probe_runs().insert(token, Vec::new());
        Self(token)
    }

    fn token(&self) -> u64 {
        self.0
    }

    fn take(&self) -> Vec<MediaItem> {
        probe_runs()
            .get_mut(&self.0)
            .map(std::mem::take)
            .unwrap_or_default()
    }
}

impl Drop for ProbeRun {
    fn drop(&mut self) {
        probe_runs().remove(&self.0);
        render_runs().remove(&self.0);
        ui_runs().remove(&self.0);
    }
}

/// Opções de uma execução de script.
#[derive(Clone, Default)]
pub struct ScriptRunOptions {
    /// Quem mostra as janelas da camada de Forms própria; `None`: sem
    /// interface (CLI), a camada responde com o padrão.
    pub ui: Option<Arc<dyn crate::script_ui::ScriptUi>>,
    /// Compila com a camada de Forms própria mesmo onde o WinForms real
    /// existe (testes no Windows).
    pub force_forms_shim: bool,
}

/// Quem mostra as janelas de cada execução (mesmo `token` do [`ProbeRun`]).
static UI_RUNS: Mutex<BTreeMap<u64, Arc<dyn crate::script_ui::ScriptUi>>> =
    Mutex::new(BTreeMap::new());

fn ui_runs() -> MutexGuard<'static, BTreeMap<u64, Arc<dyn crate::script_ui::ScriptUi>>> {
    UI_RUNS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Pedido de janela da execução `token`, vindo da fronteira FFI. O lock não
/// fica preso enquanto o usuário responde.
pub(crate) fn ui_request_for_script(token: u64, raw: &[u8]) -> Vec<u8> {
    let ui = ui_runs().get(&token).cloned();
    crate::script_ui::handle_request(ui.as_deref(), raw)
}

#[derive(Serialize)]
struct ProbeReply {
    ok: bool,
    error: Option<String>,
    media: Option<ScriptMediaSnap>,
}

/// Abre `path` como mídia para a execução `token` e responde em JSON
/// (`ProbeReplySnap` na ponte C#). Chamado pela fronteira FFI em
/// `dotnet_host`, na thread do host .NET, enquanto o script roda.
pub(crate) fn probe_media_for_script(token: u64, path: &[u8]) -> Vec<u8> {
    let reply = match probe_media_inner(token, path) {
        Ok(snap) => ProbeReply {
            ok: true,
            error: None,
            media: Some(snap),
        },
        Err(e) => ProbeReply {
            ok: false,
            error: Some(e),
            media: None,
        },
    };
    serde_json::to_vec(&reply).unwrap_or_else(|_| {
        r#"{"ok":false,"error":"falha ao serializar a resposta da importação"}"#
            .as_bytes()
            .to_vec()
    })
}

fn probe_media_inner(token: u64, raw: &[u8]) -> Result<ScriptMediaSnap, String> {
    if raw.len() > MAX_PROBE_PATH_BYTES {
        return Err("caminho de mídia longo demais".into());
    }
    let text = std::str::from_utf8(raw)
        .map_err(|_| "caminho de mídia não é UTF-8 válido".to_string())?
        .trim();
    if text.is_empty() {
        return Err("caminho de mídia vazio".into());
    }
    let path = std::path::absolute(Path::new(text)).unwrap_or_else(|_| PathBuf::from(text));
    let key = path.to_string_lossy().to_string();
    {
        let runs = probe_runs();
        let Some(items) = runs.get(&token) else {
            return Err("execução de script desconhecida".into());
        };
        let same = items
            .iter()
            .find(|m| matches!(&m.source, MediaSource::File { path: p } if *p == key));
        if let Some(m) = same {
            return Ok(media_snap(m, &[], neoveg_common::Language::PtBr));
        }
        if items.len() >= MAX_SCRIPT_IMPORTS {
            return Err(format!(
                "o script passou do limite de {MAX_SCRIPT_IMPORTS} mídias importadas"
            ));
        }
    }
    if !path.is_file() {
        return Err(format!("arquivo não encontrado: {key}"));
    }
    // o lock não fica preso enquanto o arquivo é aberto
    let imp = media::import_file(&path).map_err(|e| format!("{e:#}"))?;
    let snap = media_snap(&imp.item, &[], neoveg_common::Language::PtBr);
    let mut runs = probe_runs();
    let Some(items) = runs.get_mut(&token) else {
        return Err("execução de script desconhecida".into());
    };
    if items.len() >= MAX_SCRIPT_IMPORTS {
        return Err(format!(
            "o script passou do limite de {MAX_SCRIPT_IMPORTS} mídias importadas"
        ));
    }
    items.push(imp.item);
    Ok(snap)
}

fn build_snapshot(
    session: &EditorSession,
    result_path: &Path,
    target_assembly: Option<&Path>,
    probe_token: u64,
) -> Result<Vec<u8>, NeovegError> {
    build_snapshot_ext(
        session,
        result_path,
        target_assembly,
        probe_token,
        Vec::new(),
        None,
    )
}

/// [`build_snapshot`] com os campos do host de extensões.
fn build_snapshot_ext(
    session: &EditorSession,
    result_path: &Path,
    target_assembly: Option<&Path>,
    probe_token: u64,
    extension_paths: Vec<String>,
    extension_command: Option<String>,
) -> Result<Vec<u8>, NeovegError> {
    let lang = session.lang;
    let tracks = session
        .project
        .tracks
        .iter()
        .enumerate()
        .map(|(index, t)| ScriptTrackSnap {
            index,
            name: t.name.clone(),
            is_video: t.kind == TrackKind::Video,
            mute: t.mute,
            solo: t.solo,
            events: t
                .events
                .iter()
                .map(|e| ScriptEventSnap {
                    rate_num: e.rate.num,
                    rate_den: e.rate.den,
                    group: e.group.unwrap_or(0),
                    id: e.id,
                    name: e.name.clone(),
                    start: e.start.0,
                    length: e.length.0,
                    mute: e.mute,
                    locked: e.locked,
                    fade_in: e.fade_in.len.0,
                    fade_out: e.fade_out.len.0,
                    takes: takes::takes(e)
                        .into_iter()
                        .map(|t| ScriptTakeSnap {
                            media_id: t.media_id,
                            offset: t.offset.0,
                            name: t.name,
                        })
                        .collect(),
                    active_take: takes::active_index(e),
                    effects: fx_snaps(&e.fx, lang),
                    envelopes: e.envelopes.iter().map(env_snap).collect(),
                    channels: audio_channel_mode_name(e.audio_channels),
                    maintain_aspect: e.maintain_aspect,
                    scale_to_fill: e.pan_crop_stretch_to_fill,
                    pan_crop: pan_crop_snaps(&e.pan_crop),
                })
                .collect(),
            effects: fx_snaps(&t.fx, lang),
            envelopes: t.envelopes.iter().map(env_snap).collect(),
        })
        .collect();
    let media = session
        .project
        .media
        .iter()
        .map(|m| media_snap(m, session.project.media_fx(m.id), lang))
        .collect();
    let mut markers = Vec::new();
    let mut command_markers = Vec::new();
    for (orig, m) in session.project.markers.iter().enumerate() {
        if m.kind == MarkerKind::Command {
            command_markers.push(ScriptCommandMarkerSnap {
                orig,
                position_ticks: m.t.0,
                command_type: m.command_type.clone(),
                parameter: m.command_arg.clone(),
                comment: m.label.clone(),
            });
        } else {
            markers.push(ScriptMarkerSnap {
                orig,
                position_ticks: m.t.0,
                label: m.label.clone(),
            });
        }
    }
    let regions = session
        .project
        .regions
        .iter()
        .map(|r| ScriptRegionSnap {
            start_ticks: r.start.0,
            length_ticks: (r.end - r.start).0.max(0),
            label: r.label.clone(),
        })
        .collect();
    let audio_buses = session
        .project
        .audio_buses
        .iter()
        .map(|b| b.name.clone())
        .collect();
    let (sel_start, sel_len) = session
        .time_sel
        .map_or((0, 0), |(a, b)| (a.0, (b - a).0.max(0)));
    let mut selected_events: Vec<u64> = session.sel_events.iter().copied().collect();
    selected_events.sort_unstable();
    let fps = session.project.settings.fps;
    let payload = ScriptInputPayload {
        result_path: result_path.to_string_lossy().to_string(),
        target_assembly_path: target_assembly.map(|p| p.to_string_lossy().to_string()),
        fps_num: i64::from(fps.num.max(1)),
        fps_den: i64::from(fps.den.max(1)),
        cursor_ticks: session.cursor.0,
        sel_start_ticks: sel_start,
        sel_length_ticks: sel_len,
        selected_track: session
            .sel_track
            .and_then(|i| i64::try_from(i).ok())
            .unwrap_or(-1),
        selected_events,
        tracks,
        markers,
        command_markers,
        regions,
        audio_buses,
        media,
        plugins: {
            let mut pl: Vec<ScriptPluginSnap> = FxKind::VIDEO
                .into_iter()
                .chain(FxKind::AUDIO)
                .map(|k| ScriptPluginSnap {
                    unique_id: k.id().to_string(),
                    name: k.name_in(lang).to_string(),
                    is_audio: k.is_audio(),
                    is_ofx: false,
                })
                .collect();
            for ext in neoveg_engine::plugins::scan_default() {
                let bin = ext
                    .binary
                    .as_ref()
                    .or(Some(&ext.path))
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default();
                match ext.kind {
                    neoveg_engine::plugins::ExternalKind::Ofx => {
                        let uid = format!("ofx:{}|{}", bin, ext.name);
                        pl.push(ScriptPluginSnap {
                            unique_id: uid,
                            name: ext.name,
                            is_audio: false,
                            is_ofx: true,
                        });
                    }
                    neoveg_engine::plugins::ExternalKind::Vst3 => {
                        if ext.classes.is_empty() {
                            let uid = format!("vst3:{}|{}", bin, ext.name);
                            pl.push(ScriptPluginSnap {
                                unique_id: uid,
                                name: ext.name,
                                is_audio: true,
                                is_ofx: false,
                            });
                        } else {
                            for cid in &ext.classes {
                                let uid = format!("vst3:{}|{}", bin, cid);
                                pl.push(ScriptPluginSnap {
                                    unique_id: uid,
                                    name: format!("{} ({})", ext.name, cid),
                                    is_audio: true,
                                    is_ofx: false,
                                });
                            }
                        }
                    }
                }
            }
            pl
        },
        probe_fn: dotnet_host::media_probe_fn_addr(),
        probe_token,
        ui_fn: dotnet_host::ui_request_fn_addr(),
        render_fn: dotnet_host::render_fn_addr(),
        render_formats: neoveg_engine::render::RenderFormat::ALL
            .iter()
            .enumerate()
            .map(|(index, f)| ScriptRenderFormatSnap {
                index,
                name: f.name_in(lang).to_string(),
                ext: f.ext().to_string(),
                video_streams: i32::from(!f.is_audio_only()),
                audio_streams: i32::from(f.has_embedded_audio()),
            })
            .collect(),
        extension_paths,
        extension_command,
        host_window: HOST_WINDOW.load(Ordering::Relaxed),
        width: session.project.settings.width,
        height: session.project.settings.height,
        sample_rate: session.project.settings.sample_rate,
        project_path: session
            .path
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default(),
    };
    serde_json::to_vec(&payload)
        .map_err(|e| NeovegError::Json(format!("erro ao serializar contexto do script: {e}")))
}

/// Efeitos por trilha ou evento que um script pode deixar (§0.4).
const MAX_SCRIPT_FX: usize = 64;
/// Pontos por envelope que um script pode deixar (§0.4).
const MAX_SCRIPT_ENV_POINTS: usize = 100_000;

fn fx_snaps(list: &[FxInstance], lang: neoveg_common::Language) -> Vec<ScriptFxSnap> {
    list.iter()
        .map(|f| {
            let (unique_id, name) = match f.kind {
                FxKind::Ofx => {
                    let ofx = f.ofx.as_ref();
                    let bin = ofx.map(|o| o.binary.as_str()).unwrap_or("");
                    let pid = ofx.map(|o| o.plugin_id.as_str()).unwrap_or("Ofx");
                    let label = ofx
                        .map(|o| o.label.as_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or(pid);
                    (format!("ofx:{bin}|{pid}"), label.to_string())
                }
                FxKind::Vst3 => {
                    let vst3 = f.vst3.as_ref();
                    let bin = vst3.map(|v| v.binary.as_str()).unwrap_or("");
                    let cid = vst3.map(|v| v.class_id.as_str()).unwrap_or("Vst3");
                    let label = vst3
                        .map(|v| v.label.as_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or(cid);
                    (format!("vst3:{bin}|{cid}"), label.to_string())
                }
                _ => (f.kind.id().to_string(), f.kind.name_in(lang).to_string()),
            };

            let specs = f.kind.params();
            let parameters = f
                .params
                .iter()
                .zip(specs.iter())
                .map(|(p, spec)| ScriptFxParamSnap {
                    name: spec.name_in(lang).to_string(),
                    value: f64::from(p.value),
                    min: f64::from(spec.min),
                    max: f64::from(spec.max),
                    default_value: f64::from(spec.default),
                })
                .collect();

            let mut key_times: Vec<Ticks> = Vec::new();
            for p in &f.params {
                for (t, _) in &p.keys {
                    if !key_times.contains(t) {
                        key_times.push(*t);
                    }
                }
            }
            key_times.sort();
            let keyframes = key_times
                .into_iter()
                .map(|t| {
                    let curve = f
                        .params
                        .iter()
                        .find_map(|p| {
                            p.keys
                                .iter()
                                .position(|k| k.0 == t)
                                .map(|idx| p.curves.get(idx).copied().unwrap_or(Curve::Linear))
                        })
                        .unwrap_or(Curve::Linear);
                    ScriptFxKeySnap {
                        time: t.0,
                        preset: String::new(),
                        curve: curve_name(curve),
                    }
                })
                .collect();

            ScriptFxSnap {
                ofx_params: ofx_param_snaps(f, lang),
                id: f.id,
                unique_id,
                name,
                bypass: !f.enabled,
                preset: "Padrão".into(),
                parameters,
                keyframes,
            }
        })
        .collect()
}

/// Nome de `EnvelopeType` (Scripting API Summary) de cada envelope do Neoveg.
fn env_type_name(k: EnvKind) -> &'static str {
    match k {
        EnvKind::Volume => "Volume",
        EnvKind::Pan => "Pan",
        EnvKind::Opacity => "Composite",
        EnvKind::FadeToColor => "FadeToColor",
        EnvKind::Velocity => "Velocity",
        EnvKind::MotionBlur => "MotionBlur",
        EnvKind::DuckingControl => "AutoDuckingControl",
    }
}

/// Nome de `CurveType` (Scripting API Summary) de cada curva do Neoveg.
fn curve_name(c: Curve) -> &'static str {
    match c {
        Curve::Linear => "Linear",
        Curve::Fast => "Fast",
        Curve::Slow => "Slow",
        Curve::Smooth => "Smooth",
        Curve::Sharp => "Sharp",
        Curve::Hold => "None",
    }
}

fn curve_from_name(name: &str) -> Result<Curve, NeovegError> {
    Ok(match name.trim() {
        "Linear" => Curve::Linear,
        "Fast" => Curve::Fast,
        "Slow" => Curve::Slow,
        "Smooth" => Curve::Smooth,
        "Sharp" => Curve::Sharp,
        "None" => Curve::Hold,
        other => {
            return Err(bad(format!(
                "curva de envelope inválida: '{}'",
                truncate_str(other, 32)
            )))
        }
    })
}

fn audio_channel_mode_name(m: AudioChannelMode) -> &'static str {
    match m {
        AudioChannelMode::Both => "None",
        AudioChannelMode::LeftOnly => "DisableRight",
        AudioChannelMode::RightOnly => "DisableLeft",
        AudioChannelMode::Combine => "Mono",
        AudioChannelMode::Swap => "Swap",
        AudioChannelMode::MuteLeft => "MuteLeft",
        AudioChannelMode::MuteRight => "MuteRight",
    }
}

fn audio_channel_mode_from_name(name: &str) -> Result<AudioChannelMode, NeovegError> {
    Ok(match name.trim() {
        "None" | "Both" => AudioChannelMode::Both,
        "DisableRight" | "LeftOnly" => AudioChannelMode::LeftOnly,
        "DisableLeft" | "RightOnly" => AudioChannelMode::RightOnly,
        "Mono" | "Combine" => AudioChannelMode::Combine,
        "Swap" => AudioChannelMode::Swap,
        "MuteLeft" => AudioChannelMode::MuteLeft,
        "MuteRight" => AudioChannelMode::MuteRight,
        other => {
            return Err(bad(format!(
                "remapeamento de canais inválido: '{}'",
                truncate_str(other, 32)
            )))
        }
    })
}

fn video_curve_name(c: Curve) -> &'static str {
    match c {
        Curve::Linear => "Linear",
        Curve::Fast => "Fast",
        Curve::Slow => "Slow",
        Curve::Smooth => "Smooth",
        Curve::Sharp => "Sharp",
        Curve::Hold => "Hold",
    }
}

fn video_curve_from_name(name: &str) -> Result<Curve, NeovegError> {
    Ok(match name.trim() {
        "Linear" => Curve::Linear,
        "Fast" => Curve::Fast,
        "Slow" => Curve::Slow,
        "Smooth" | "" => Curve::Smooth,
        "Sharp" => Curve::Sharp,
        "Hold" | "None" => Curve::Hold,
        other => {
            return Err(bad(format!(
                "tipo de quadro-chave de vídeo inválido: '{}'",
                truncate_str(other, 32)
            )))
        }
    })
}

fn pan_crop_snaps(kf: &Keyframes<PanCropKey>) -> Vec<ScriptPanCropKeySnap> {
    kf.keys
        .iter()
        .map(|k| ScriptPanCropKeySnap {
            t: k.t.0,
            cx: k.value.cx,
            cy: k.value.cy,
            size: k.value.size,
            rot: k.value.rot,
            ratio: k.value.ratio_safe(),
            flip_h: k.value.flip_h,
            flip_v: k.value.flip_v,
            smoothness: k.value.smoothness_safe(),
            curve: video_curve_name(k.curve).to_string(),
        })
        .collect()
}

fn script_pan_crop(raw: &[ScriptPanCropKeySnap]) -> Result<Keyframes<PanCropKey>, NeovegError> {
    if raw.is_empty() {
        return Err(bad("Pan/Crop sem quadros-chave"));
    }
    if raw.len() > MAX_SCRIPT_PARAM_KEYS {
        return Err(bad(format!(
            "mais de {MAX_SCRIPT_PARAM_KEYS} quadros-chave de Pan/Crop"
        )));
    }
    let mut keys = Vec::with_capacity(raw.len());
    for k in raw {
        let t = script_ticks(k.t, "tempo do quadro-chave de Pan/Crop")?;
        if !k.cx.is_finite()
            || !k.cy.is_finite()
            || !k.size.is_finite()
            || !k.rot.is_finite()
            || !k.ratio.is_finite()
            || !k.smoothness.is_finite()
        {
            return Err(bad("valor não finito em quadro-chave de Pan/Crop"));
        }
        if k.size <= 0.0 || k.ratio <= 0.0 {
            return Err(bad("tamanho ou proporção inválida no Pan/Crop"));
        }
        let curve = video_curve_from_name(&k.curve)?;
        keys.push(Keyframe {
            t,
            value: PanCropKey {
                cx: k.cx,
                cy: k.cy,
                size: k.size.clamp(0.001, 10.0),
                rot: k.rot,
                ratio: k.ratio.clamp(0.01, 100.0),
                flip_h: k.flip_h,
                flip_v: k.flip_v,
                smoothness: k.smoothness.clamp(0.0, 100.0),
            },
            curve,
            ease: None,
        });
    }
    keys.sort_by_key(|k| k.t);
    Ok(Keyframes { keys })
}

fn env_snap(e: &Envelope) -> ScriptEnvSnap {
    ScriptEnvSnap {
        kind: env_type_name(e.kind),
        points: e
            .points
            .iter()
            .map(|p| ScriptEnvPointSnap {
                x: p.t.0,
                y: f64::from(p.v),
                curve: curve_name(p.curve),
            })
            .collect(),
    }
}

/// Lista final de efeitos de uma trilha ou de um evento (`Effects`): os que
/// já existiam mantêm id e parâmetros (só `Bypass` muda), os novos vêm de
/// `Vegas.VideoFX` / `Vegas.AudioFX` pelo `UniqueID`. Efeito de áudio em
/// vídeo (ou o contrário), id repetido ou desconhecido recusam o script.
fn script_effects(
    list: &[ScriptFxOut],
    old: &[FxInstance],
    video: bool,
    what: &str,
) -> Result<Vec<FxInstance>, NeovegError> {
    if list.len() > MAX_SCRIPT_FX {
        return Err(bad(format!(
            "mais de {MAX_SCRIPT_FX} efeitos num(a) {what}"
        )));
    }
    let mut used = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(list.len());
    for f in list {
        let mut fx = if f.id != 0 {
            let Some(src) = old.iter().find(|o| o.id == f.id) else {
                return Err(bad(format!("efeito desconhecido na {what}: {}", f.id)));
            };
            if !used.insert(f.id) {
                return Err(bad(format!("o efeito {} aparece mais de uma vez", f.id)));
            }
            src.clone()
        } else if let Some(rest) = f.unique_id.strip_prefix("ofx:") {
            if !video {
                return Err(bad(format!("efeito OFX numa {what} de áudio")));
            }
            let (bin, id) = rest.split_once('|').unwrap_or(("", rest));
            let id = id.trim();
            if id.is_empty() {
                return Err(bad("identificador de plug-in OFX vazio"));
            }
            FxInstance::new_ofx(bin.trim(), id, id)
        } else if let Some(rest) = f.unique_id.strip_prefix("vst3:") {
            if video {
                return Err(bad(format!("efeito VST3 numa {what} de vídeo")));
            }
            let (bin, id) = rest.split_once('|').unwrap_or(("", rest));
            let id = id.trim();
            if id.is_empty() {
                return Err(bad("identificador de plug-in VST3 vazio"));
            }
            FxInstance::new_vst3(bin.trim(), id, id)
        } else {
            let Some(kind) = FxKind::from_id(&f.unique_id) else {
                return Err(bad(format!(
                    "plug-in de efeito desconhecido: '{}' (use Vegas.VideoFX ou Vegas.AudioFX)",
                    truncate_str(&f.unique_id, 64)
                )));
            };
            if kind == FxKind::Ofx || kind == FxKind::Vst3 {
                return Err(bad(
                    "para criar plug-ins de terceiros por script, use o UniqueID retornado por Vegas.VideoFX/AudioFX (ex.: 'ofx:...' ou 'vst3:...')"
                ));
            }
            if kind.is_audio() == video {
                return Err(bad(format!(
                    "efeito de {} numa {what} de {}",
                    if video { "áudio" } else { "vídeo" },
                    if video { "vídeo" } else { "áudio" }
                )));
            }
            FxInstance::new(kind)
        };
        fx.enabled = !f.bypass;

        if let Some(preset) = &f.preset {
            let p_trim = preset.trim();
            if p_trim.eq_ignore_ascii_case("Padrão") || p_trim.eq_ignore_ascii_case("Default") {
                let specs = fx.kind.params();
                for (p, s) in fx.params.iter_mut().zip(specs.iter()) {
                    p.value = s.default;
                }
            }
        }

        if let Some(params) = &f.parameters {
            let specs = fx.kind.params();
            for po in params {
                let name = po.name.trim();
                for (p, spec) in fx.params.iter_mut().zip(specs.iter()) {
                    let matches_name = spec.name.eq_ignore_ascii_case(name)
                        || spec
                            .name_in(neoveg_common::Language::PtBr)
                            .eq_ignore_ascii_case(name)
                        || spec
                            .name_in(neoveg_common::Language::En)
                            .eq_ignore_ascii_case(name);
                    if matches_name && po.value.is_finite() {
                        p.value = (po.value as f32).clamp(spec.min, spec.max);
                    }
                }
            }
        }

        if let Some(keys) = &f.keyframes {
            if keys.len() > MAX_SCRIPT_ENV_POINTS {
                return Err(bad(format!(
                    "mais de {MAX_SCRIPT_ENV_POINTS} quadros-chave num efeito"
                )));
            }
            for k in keys {
                if k.time < 0 {
                    return Err(bad("tempo de quadro-chave de efeito negativo"));
                }
                let t = Ticks(k.time);
                let curve = match &k.curve {
                    Some(c) => curve_from_name(c)?,
                    None => Curve::Linear,
                };
                for p in &mut fx.params {
                    p.set_key(t, p.value, Ticks::from_millis_i64(5));
                    p.set_curve(t, curve, Ticks::from_millis_i64(5));
                }
            }
        }

        if let Some(list) = &f.ofx_params {
            apply_ofx_params(&mut fx, list)?;
        }

        out.push(fx);
    }
    Ok(out)
}

/// Lista final de envelopes de uma trilha (`Envelopes`). Só os tipos que o
/// Neoveg tem: Volume e Pan (áudio), Composite e FadeToColor (vídeo); os
/// outros `EnvelopeType` recusam o script com o nome do tipo. Pontos em
/// ordem de tempo, valores finitos limitados à faixa do envelope.
fn script_envelopes(
    list: &[ScriptEnvOut],
    old: &[Envelope],
    kind: TrackKind,
) -> Result<Vec<Envelope>, NeovegError> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(list.len());
    for e in list {
        let env_kind = match (e.kind.trim(), kind) {
            ("Volume", TrackKind::Audio) => EnvKind::Volume,
            ("Pan", TrackKind::Audio) => EnvKind::Pan,
            ("Composite", TrackKind::Video) => EnvKind::Opacity,
            ("FadeToColor", TrackKind::Video) => EnvKind::FadeToColor,
            (other, _) => {
                return Err(bad(format!(
                    "envelope '{}' não existe numa trilha de {} do Neoveg",
                    truncate_str(other, 32),
                    if kind == TrackKind::Video {
                        "vídeo"
                    } else {
                        "áudio"
                    }
                )))
            }
        };
        if !seen.insert(env_kind) {
            return Err(bad(format!("envelope '{}' repetido", e.kind.trim())));
        }
        if e.points.is_empty() {
            return Err(bad("envelope sem pontos"));
        }
        if e.points.len() > MAX_SCRIPT_ENV_POINTS {
            return Err(bad(format!(
                "mais de {MAX_SCRIPT_ENV_POINTS} pontos num envelope"
            )));
        }
        let (lo, hi) = env_kind.range();
        let mut points = Vec::with_capacity(e.points.len());
        for p in &e.points {
            if !p.y.is_finite() {
                return Err(bad("valor de ponto de envelope não finito"));
            }
            points.push(EnvPoint {
                t: script_ticks(p.x, "tempo do ponto de envelope")?,
                v: (p.y as f32).clamp(lo, hi),
                curve: curve_from_name(&p.curve)?,
                smoothness: 0.0,
            });
        }
        points.sort_by_key(|p| p.t);
        let mut env = old
            .iter()
            .find(|o| o.kind == env_kind)
            .cloned()
            .unwrap_or_else(|| Envelope::new(env_kind));
        env.points = points;
        out.push(env);
    }
    Ok(out)
}

fn validate_managed_dll_header(path: &Path) -> Result<(), NeovegError> {
    let mut file = std::fs::File::open(path).map_err(|e| {
        NeovegError::Io(format!("erro ao abrir assembly '{}': {e}", path.display()))
    })?;
    let meta = file.metadata().map_err(|e| {
        NeovegError::Io(format!(
            "erro ao inspecionar assembly '{}': {e}",
            path.display()
        ))
    })?;
    let file_len = meta.len();
    if file_len < 128 {
        return Err(NeovegError::InvalidInput(format!(
            "arquivo '{}' é pequeno demais para ser um assembly .NET (.dll) válido",
            path.display()
        )));
    }
    let mut dos = [0u8; 64];
    file.read_exact(&mut dos).map_err(|e| {
        NeovegError::InvalidInput(format!(
            "erro ao ler cabeçalho DOS de '{}': {e}",
            path.display()
        ))
    })?;
    if dos.get(0..2) != Some(b"MZ".as_slice()) {
        return Err(NeovegError::InvalidInput(format!(
            "arquivo '{}' não possui assinatura PE ('MZ') válida",
            path.display()
        )));
    }
    let e_lfanew = u32::from_le_bytes([dos[60], dos[61], dos[62], dos[63]]) as u64;
    if !(64..=1024 * 1024).contains(&e_lfanew)
        || e_lfanew.checked_add(120).is_none_or(|end| end > file_len)
    {
        return Err(NeovegError::InvalidInput(format!(
            "cabeçalho PE de '{}' possui deslocamento inválido",
            path.display()
        )));
    }
    file.seek(SeekFrom::Start(e_lfanew)).map_err(|e| {
        NeovegError::InvalidInput(format!(
            "falha ao posicionar cabeçalho PE de '{}': {e}",
            path.display()
        ))
    })?;
    let mut pe = [0u8; 264];
    let mut read_total = 0usize;
    while read_total < pe.len() {
        let Some(slice) = pe.get_mut(read_total..) else {
            break;
        };
        match file.read(slice) {
            Ok(0) => break,
            Ok(n) => read_total += n,
            Err(e) => {
                return Err(NeovegError::InvalidInput(format!(
                    "falha ao ler cabeçalho PE de '{}': {e}",
                    path.display()
                )));
            }
        }
    }
    let Some(head) = pe.get(..read_total) else {
        return Err(NeovegError::InvalidInput(
            "cabeçalho PE truncado em arquivo .dll".into(),
        ));
    };
    if head.get(0..4) != Some(b"PE\0\0".as_slice()) {
        return Err(NeovegError::InvalidInput(format!(
            "assinatura 'PE\\0\\0' ausente em '{}'",
            path.display()
        )));
    }
    let (Some(opt_sz_b), Some(magic_b)) = (head.get(20..22), head.get(24..26)) else {
        return Err(NeovegError::InvalidInput(format!(
            "cabeçalho COFF/Opcional truncado em '{}'",
            path.display()
        )));
    };
    let opt_size = u16::from_le_bytes([opt_sz_b[0], opt_sz_b[1]]) as usize;
    let magic = u16::from_le_bytes([magic_b[0], magic_b[1]]);
    let (rva_cnt_off, clr_off) = match magic {
        0x010b => (24 + 92, 24 + 208),
        0x020b => (24 + 108, 24 + 224),
        _ => {
            return Err(NeovegError::InvalidInput(format!(
                "formato PE opcional (0x{magic:04x}) inválido em '{}'",
                path.display()
            )));
        }
    };
    if opt_size < (clr_off - 24) + 8 || head.len() < clr_off + 8 {
        return Err(NeovegError::InvalidInput(format!(
            "diretório CLR ausente no cabeçalho opcional de '{}'",
            path.display()
        )));
    }
    let Some(cnt_b) = head.get(rva_cnt_off..rva_cnt_off + 4) else {
        return Err(NeovegError::InvalidInput(
            "cabeçalho PE truncado antes de NumberOfRvaAndSizes".into(),
        ));
    };
    let num_dirs = u32::from_le_bytes([cnt_b[0], cnt_b[1], cnt_b[2], cnt_b[3]]);
    let Some(clr_b) = head.get(clr_off..clr_off + 8) else {
        return Err(NeovegError::InvalidInput(
            "cabeçalho PE truncado antes do diretório CLR".into(),
        ));
    };
    let clr_rva = u32::from_le_bytes([clr_b[0], clr_b[1], clr_b[2], clr_b[3]]);
    let clr_size = u32::from_le_bytes([clr_b[4], clr_b[5], clr_b[6], clr_b[7]]);
    if num_dirs < 15 || clr_rva == 0 || clr_size < 72 {
        return Err(NeovegError::InvalidInput(format!(
            "arquivo '{}' não é um assembly .NET gerenciado válido (metadados CLR ausentes)",
            path.display()
        )));
    }
    Ok(())
}

/// Nome do assembly compilado: um script `.cs` vira `NeovegScript` (a API vai
/// junto, no mesmo assembly); a ponte sozinha, que roda `.dll` prontas, chama-se
/// `ScriptPortal.Vegas`, como a API do VEGAS. Uma `.dll` compilada contra o
/// `ScriptPortal.Vegas.dll` do VEGAS pede esse nome, e o .NET só aceita devolver
/// um assembly com o mesmo nome pedido.
fn assembly_name(with_user_source: bool) -> &'static str {
    if with_user_source {
        "NeovegScript"
    } else {
        "ScriptPortal.Vegas"
    }
}

/// Envolve um caminho para arquivo de resposta (`@csc.rsp`) do Roslyn,
/// rejeitando quebras de linha ou aspas que quebrariam a análise (§0.4).
fn rsp_path(path: &Path) -> Result<String, NeovegError> {
    let s = path.to_str().ok_or_else(|| {
        NeovegError::InvalidInput(format!(
            "caminho não UTF-8 para o compilador: {}",
            path.display()
        ))
    })?;
    if s.contains('"') || s.contains('\n') || s.contains('\r') || s.contains('\0') {
        return Err(NeovegError::InvalidInput(format!(
            "caminho contém caractere inválido para o compilador: {s}"
        )));
    }
    Ok(format!("\"{s}\""))
}

/// Referências gerenciadas do runtime `.NET 10` (e `WindowsDesktop`, no
/// Windows) para passar diretamente ao Roslyn `csc.dll` sem MSBuild nem SDK.
fn framework_reference_dlls(env: &DotnetEnv) -> Result<Vec<PathBuf>, NeovegError> {
    let mut dirs = vec![env
        .dotnet_root
        .join("shared")
        .join("Microsoft.NETCore.App")
        .join(&env.framework_version)];
    if let Some(wd) = &env.windows_desktop_version {
        dirs.push(
            env.dotnet_root
                .join("shared")
                .join("Microsoft.WindowsDesktop.App")
                .join(wd),
        );
    }
    let mut seen = std::collections::HashSet::new();
    let mut refs = Vec::new();
    for dir in dirs {
        let entries = std::fs::read_dir(&dir).map_err(|e| {
            NeovegError::Io(format!(
                "erro ao listar assemblies do runtime em '{}': {e}",
                dir.display()
            ))
        })?;
        let mut found: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("dll"))
            })
            .collect();
        found.sort();
        for p in found {
            let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !seen.insert(name.to_ascii_lowercase()) {
                continue;
            }
            if validate_managed_dll_header(&p).is_ok() {
                refs.push(p);
            }
        }
    }
    if refs.is_empty() {
        return Err(NeovegError::Unsupported(
            "nenhum assembly gerenciado encontrado no runtime .NET 10 para compilar C#".into(),
        ));
    }
    Ok(refs)
}

/// Compila arquivos `.cs` diretamente com o compilador C# Roslyn (`csc.dll`),
/// usando apenas o runtime .NET 10 (sem `dotnet build`, MSBuild ou rede).
fn invoke_csc(
    env: &DotnetEnv,
    rsp_file: &Path,
    out_dll: &Path,
    sources: &[PathBuf],
    extra_refs: &[PathBuf],
    context: &str,
) -> Result<(), NeovegError> {
    let (Some(cli), Some(csc)) = (env.dotnet_cli.as_deref(), env.csc.as_deref()) else {
        return Err(NeovegError::Unsupported(
            "compilador C# (Roslyn csc.dll) não encontrado: falta a pasta dotnet/roslyn do Neoveg e não há .NET 10 SDK instalado; use '--command <id>' ou um assembly compilado (.dll)".into(),
        ));
    };
    let mut rsp = String::with_capacity(8192);
    rsp.push_str(
        "-nologo\n-utf8output\n-target:library\n-optimize+\n-nullable:disable\n-nostdlib+\n",
    );
    rsp.push_str("-out:");
    rsp.push_str(&rsp_path(out_dll)?);
    rsp.push('\n');
    for r in framework_reference_dlls(env)? {
        rsp.push_str("-r:");
        rsp.push_str(&rsp_path(&r)?);
        rsp.push('\n');
    }
    for r in extra_refs {
        rsp.push_str("-r:");
        rsp.push_str(&rsp_path(r)?);
        rsp.push('\n');
    }
    for s in sources {
        rsp.push_str(&rsp_path(s)?);
        rsp.push('\n');
    }
    std::fs::write(rsp_file, rsp.as_bytes())
        .map_err(|e| NeovegError::Io(format!("erro ao gravar arquivo de compilação C#: {e}")))?;

    let mut cmd = Command::new(cli);
    cmd.arg(csc)
        .arg(format!("@{}", rsp_file.display()))
        .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
        .env("DOTNET_NOLOGO", "1")
        .env("DOTNET_MULTILEVEL_LOOKUP", "0");
    if let Some(cli_root) = cli.parent() {
        if cli_root.join("host").is_dir() {
            cmd.env("DOTNET_ROOT", cli_root);
        }
    }
    let output = cmd
        .output()
        .map_err(|e| NeovegError::Io(format!("falha ao invocar compilador C# (csc.dll): {e}")))?;

    if !output.status.success() || !out_dll.is_file() {
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let raw = match (stderr.trim().is_empty(), stdout.trim().is_empty()) {
            (true, _) => stdout.trim().to_string(),
            (false, true) => stderr.trim().to_string(),
            (false, false) => format!("{}\n{}", stderr.trim(), stdout.trim()),
        };
        let diag = truncate_str(&raw, MAX_DIAGNOSTIC_CHARS);
        return Err(NeovegError::InvalidInput(format!(
            "erro ao compilar {context}: {diag}"
        )));
    }
    Ok(())
}

fn compile_cs_project(
    env: &DotnetEnv,
    source_or_none: Option<&str>,
    stage_dir: &Path,
) -> Result<PathBuf, NeovegError> {
    if !env.has_sdk || env.csc.is_none() {
        return Err(NeovegError::Unsupported(
            "compilador C# (Roslyn csc.dll) não encontrado: falta a pasta dotnet/roslyn do Neoveg e não há .NET 10 SDK instalado; use '--command <id>' ou um assembly compilado (.dll)".into(),
        ));
    }
    let src_dir = stage_dir.join("src");
    let out_dir = stage_dir.join("out");
    std::fs::create_dir_all(&src_dir)
        .map_err(|e| NeovegError::Io(format!("erro ao criar pasta de script: {e}")))?;
    std::fs::create_dir_all(&out_dir)
        .map_err(|e| NeovegError::Io(format!("erro ao criar pasta de saída do script: {e}")))?;

    let mut sources = Vec::new();
    let bridge_src = src_dir.join("ScriptPortalVegas.cs");
    std::fs::write(&bridge_src, SCRIPT_PORTAL_VEGAS_CS)
        .map_err(|e| NeovegError::Io(format!("erro ao gravar ScriptPortalVegas.cs: {e}")))?;
    sources.push(bridge_src);
    // sem o WinForms real (Linux, macOS), a camada de Forms própria
    if !env.use_winforms() {
        let wf_src = src_dir.join("WinFormsNeoveg.cs");
        std::fs::write(&wf_src, crate::winforms_shim::WINFORMS_SHIM_CS)
            .map_err(|e| NeovegError::Io(format!("erro ao gravar WinFormsNeoveg.cs: {e}")))?;
        sources.push(wf_src);
    }
    if let Some(source) = source_or_none {
        let source = rewrite_sony_vegas_namespace(source);
        let user_src = src_dir.join("UserScript.cs");
        std::fs::write(&user_src, source.as_bytes())
            .map_err(|e| NeovegError::Io(format!("erro ao preparar UserScript.cs: {e}")))?;
        sources.push(user_src);
    }

    let dll_path = out_dir.join(format!("{}.dll", assembly_name(source_or_none.is_some())));
    invoke_csc(
        env,
        &src_dir.join("csc.rsp"),
        &dll_path,
        &sources,
        &[],
        "script C#",
    )?;
    Ok(dll_path)
}

fn ensure_bridge_dll(env: &DotnetEnv) -> Result<PathBuf, NeovegError> {
    let cached = BRIDGE_DLL.get_or_init(|| {
        let dir = std::env::temp_dir()
            .join(format!("neoveg_hostfxr_{}", std::process::id()))
            .join("bridge");
        compile_cs_project(env, None, &dir).map_err(|e| e.to_string())
    });
    match cached {
        Ok(p) => Ok(p.clone()),
        Err(msg) => Err(NeovegError::Internal(msg.clone())),
    }
}

/// A lista final é a original, na mesma ordem, com os mesmos eventos e sem
/// mudanças?
fn tracks_unchanged(out: &[ScriptTrackOut], old: &[Track]) -> bool {
    out.len() == old.len()
        && out.iter().zip(old).enumerate().all(|(i, (t, o))| {
            usize::try_from(t.orig).ok() == Some(i)
                && t.name.is_none()
                && t.mute.is_none()
                && t.solo.is_none()
                && t.effects.is_none()
                && t.envelopes.is_none()
                && t.events.len() == o.events.len()
                && t.events
                    .iter()
                    .zip(&o.events)
                    .all(|(e, oe)| e.id == oe.id && e.unchanged())
        })
}

fn markers_unchanged(out: &[ScriptMarkerOut], old: &[Marker]) -> bool {
    let orig: Vec<usize> = old
        .iter()
        .enumerate()
        .filter(|(_, m)| m.kind != MarkerKind::Command)
        .map(|(i, _)| i)
        .collect();
    out.len() == orig.len()
        && out.iter().zip(orig).all(|(m, idx)| {
            usize::try_from(m.orig).ok() == Some(idx) && m.ticks.is_none() && m.label.is_none()
        })
}

fn command_markers_unchanged(out: Option<&[ScriptCommandMarkerOut]>, old: &[Marker]) -> bool {
    let Some(out) = out else {
        return true;
    };
    let orig: Vec<usize> = old
        .iter()
        .enumerate()
        .filter(|(_, m)| m.kind == MarkerKind::Command)
        .map(|(i, _)| i)
        .collect();
    out.len() == orig.len()
        && out.iter().zip(orig).all(|(m, idx)| {
            usize::try_from(m.orig).ok() == Some(idx)
                && m.ticks.is_none()
                && m.command_type.is_none()
                && m.parameter.is_none()
                && m.comment.is_none()
        })
}

fn regions_unchanged(out: &[ScriptRegionOut], n: usize) -> bool {
    out.len() == n
        && out.iter().enumerate().all(|(i, r)| {
            usize::try_from(r.orig).ok() == Some(i)
                && r.ticks.is_none()
                && r.length.is_none()
                && r.label.is_none()
        })
}

/// Índice original válido e ainda não usado (§3.1: cada identidade uma vez).
fn take_orig(orig: i64, used: &mut [bool], what: &str) -> Result<Option<usize>, NeovegError> {
    let Ok(i) = usize::try_from(orig) else {
        return Ok(None);
    };
    match used.get_mut(i) {
        None => Err(NeovegError::InvalidInput(format!(
            "script .NET referenciou {what} original inexistente: {i}"
        ))),
        Some(true) => Err(NeovegError::InvalidInput(format!(
            "script .NET repetiu {what} {i} na lista final"
        ))),
        Some(u) => {
            *u = true;
            Ok(Some(i))
        }
    }
}

fn bad(msg: impl Into<String>) -> NeovegError {
    NeovegError::InvalidInput(format!("script .NET: {}", msg.into()))
}

/// Ticks informados pelo script, sem valor negativo.
fn script_ticks(v: i64, what: &str) -> Result<Ticks, NeovegError> {
    if v < 0 {
        return Err(bad(format!("{what} negativo")));
    }
    Ok(Ticks::from_raw(v))
}

/// Aplica as mudanças do script num evento, validando os valores (§0.4):
/// nada é cortado em silêncio; um valor inválido recusa o script inteiro.
fn apply_event_changes(
    ev: &mut neoveg_engine::model::Event,
    o: &ScriptEventOut,
) -> Result<(), NeovegError> {
    if let Some(n) = &o.name {
        ev.name = truncate_str(n.trim(), 256);
    }
    if let Some(s) = o.start {
        ev.start = script_ticks(s, "início do evento")?;
    }
    if let Some(l) = o.length {
        if l <= 0 {
            return Err(bad("evento com duração zero ou negativa"));
        }
        ev.length = Ticks::from_raw(l);
    }
    if ev.start.0.checked_add(ev.length.0).is_none() {
        return Err(bad("fim do evento fora do limite"));
    }
    if let Some(m) = o.mute {
        ev.mute = m;
    }
    if let Some(k) = o.locked {
        ev.locked = k;
    }
    if let Some(f) = o.fade_in {
        ev.fade_in.len = script_ticks(f, "fade in")?;
    }
    if let Some(f) = o.fade_out {
        ev.fade_out.len = script_ticks(f, "fade out")?;
    }
    if ev.fade_in.len > ev.length || ev.fade_out.len > ev.length {
        return Err(bad("fade maior que o evento"));
    }
    match (o.rate_num, o.rate_den) {
        (Some(n), Some(d)) => {
            // TrackEvent.PlaybackRate: maior que zero e até 4x, como no VEGAS
            if n == 0 || d == 0 || n > d.saturating_mul(4) {
                return Err(bad("velocidade de reprodução fora de (0, 4]"));
            }
            ev.rate = neoveg_common::time::Rate::from_ratio(n, d)
                .ok_or_else(|| bad("velocidade de reprodução inválida"))?;
        }
        (None, None) => {}
        _ => return Err(bad("velocidade de reprodução incompleta")),
    }
    // negativo: grupo novo do script (assign_new_groups dá o id definitivo)
    if let Some(g) = o.group {
        ev.group = (g != 0).then_some(g as u64);
    }
    if let Some(ch) = &o.channels {
        ev.audio_channels = audio_channel_mode_from_name(ch)?;
    }
    if let Some(ma) = o.maintain_aspect {
        ev.maintain_aspect = ma;
    }
    if let Some(sf) = o.scale_to_fill {
        ev.pan_crop_stretch_to_fill = sf;
    }
    if let Some(pc) = &o.pan_crop {
        ev.pan_crop = script_pan_crop(pc)?;
    }
    Ok(())
}

/// Conteúdo de uma cópia (`TrackEvent.Split`/`Copy`): id novo, efeitos com ids
/// novos, fora de grupo e sem transição; com `shift` > 0 (a parte da direita de
/// um Split) o Pan/Crop, os quadros-chave dos efeitos e os envelopes andam junto,
/// como na divisão do programa (`split_event_in_track`).
fn script_copy_content(
    src: &neoveg_engine::model::Event,
    shift: i64,
) -> Result<neoveg_engine::model::Event, NeovegError> {
    if shift < 0 || shift >= src.length.0 {
        return Err(bad("deslocamento da cópia fora do evento"));
    }
    let d = Ticks::from_raw(shift);
    let mut ev = src.clone();
    ev.id = neoveg_engine::model::new_id();
    ev.group = None;
    ev.transition = None;
    for k in &mut ev.pan_crop.keys {
        k.t -= d;
    }
    ev.fx = ev
        .fx
        .iter()
        .map(|f| {
            let mut f = f.duplicate();
            for p in &mut f.params {
                for k in &mut p.keys {
                    k.0 -= d;
                }
            }
            f
        })
        .collect();
    for env in &mut ev.envelopes {
        for p in &mut env.points {
            p.t -= d;
        }
    }
    Ok(ev)
}

/// Takes informados pelo script, validados (§0.4): a mídia existe e é do
/// tipo da trilha, offset não negativo, no máximo [`takes::MAX_TAKES`].
fn script_takes(
    list: &[ScriptTakeOut],
    kind: TrackKind,
    media: &[MediaItem],
    total: Ticks,
) -> Result<Vec<Take>, NeovegError> {
    if list.is_empty() {
        return Err(bad(
            "evento sem take: use AddTake com uma mídia que está no projeto",
        ));
    }
    if list.len() > takes::MAX_TAKES {
        return Err(bad(format!(
            "mais de {} takes num evento",
            takes::MAX_TAKES
        )));
    }
    list.iter()
        .map(|t| {
            let Some(m) = media.iter().find(|m| m.id == t.media_id) else {
                return Err(bad("take com uma mídia que não está no projeto"));
            };
            let fits = match kind {
                TrackKind::Video => m.has_video,
                TrackKind::Audio => m.has_audio,
            };
            if !fits {
                return Err(bad("take de áudio em evento de vídeo, ou o contrário"));
            }
            Ok(Take {
                media_id: m.id,
                offset: take_media_offset(t, total)?,
                name: truncate_str(t.name.trim(), 256),
            })
        })
        .collect()
}

/// Offset na mídia-mãe de um take. Num `Subclip` o offset do script conta a
/// partir do início do trecho; invertido, o trecho é lido de trás para frente e
/// o evento toca `total` (duração × velocidade) de mídia, como em
/// `Event::media_time` com `reverse`. Antes do começo da mídia, fica em zero.
fn take_media_offset(t: &ScriptTakeOut, total: Ticks) -> Result<Ticks, NeovegError> {
    let x = script_ticks(t.offset, "offset do take")?;
    let Some(start) = t.sub_start else {
        return Ok(x);
    };
    let start = script_ticks(start, "início do subclipe")?;
    let len = script_ticks(t.sub_length.unwrap_or(0), "duração do subclipe")?;
    if t.reverse {
        Ok((start + len - x - total).max(Ticks::ZERO))
    } else {
        Ok(start + x)
    }
}

/// Com algum take de `Subclip` na lista, o evento toca invertido quando o take
/// ativo é de um subclipe invertido. Sem subclipes, a inversão não muda.
fn subclip_reverse(list: &[ScriptTakeOut], active: usize) -> Option<bool> {
    list.iter().any(|t| t.sub_start.is_some()).then(|| {
        list.get(active)
            .is_some_and(|t| t.sub_start.is_some() && t.reverse)
    })
}

/// Índice do take ativo informado pelo script, dentro da lista.
fn script_active(a: Option<i64>, n: usize) -> Result<usize, NeovegError> {
    let a = a.unwrap_or(0);
    usize::try_from(a)
        .ok()
        .filter(|&i| i < n)
        .ok_or_else(|| bad("ActiveTake fora da lista de takes do evento"))
}

/// Cria o evento que o script adicionou (AddVideoEvent/AddAudioEvent).
fn new_script_event(
    eo: &ScriptEventOut,
    kind: TrackKind,
    media: &[MediaItem],
) -> Result<neoveg_engine::model::Event, NeovegError> {
    let raw = eo.takes.as_deref().unwrap_or(&[]);
    if raw.is_empty() {
        return Err(bad(
            "evento sem take: use AddTake com uma mídia que está no projeto",
        ));
    }
    let active = script_active(eo.active_take, raw.len())?;
    let m = raw
        .get(active)
        .and_then(|t| media.iter().find(|m| m.id == t.media_id))
        .ok_or_else(|| bad("take com uma mídia que não está no projeto"))?;
    let start = script_ticks(eo.start.unwrap_or(0), "início do evento")?;
    let mut ev = neoveg_engine::model::Event::new(m, start, Ticks::from_raw(1));
    let o = ScriptEventOut {
        name: eo.name.clone().filter(|n| !n.trim().is_empty()),
        length: Some(eo.length.unwrap_or(0)),
        mute: eo.mute,
        locked: eo.locked,
        fade_in: eo.fade_in,
        fade_out: eo.fade_out,
        rate_num: eo.rate_num,
        rate_den: eo.rate_den,
        group: eo.group,
        channels: eo.channels.clone(),
        maintain_aspect: eo.maintain_aspect,
        scale_to_fill: eo.scale_to_fill,
        pan_crop: eo.pan_crop.clone(),
        ..Default::default()
    };
    apply_event_changes(&mut ev, &o)?;
    let total = ev.rate.scale_ticks(ev.length);
    let list = script_takes(raw, kind, media, total)?;
    if !takes::replace_takes(&mut ev, list, active) {
        return Err(NeovegError::Internal("lista de takes recusada".into()));
    }
    if let Some(r) = subclip_reverse(raw, active) {
        ev.reverse = r;
    }
    Ok(ev)
}

/// Remonta as trilhas na ordem final do script, com os eventos de cada uma.
/// Trilhas e eventos que ficaram de fora foram apagados pelo script; um
/// evento só pode ficar numa trilha do mesmo tipo (vídeo ou áudio) e
/// aparecer uma vez (§3.1). Trilhas e eventos existentes mantêm id e tudo o
/// que o script não mudou.
/// Devolve também os ids dos eventos criados que o script deixou
/// selecionados.
fn rebuild_tracks(
    old: &[Track],
    out: Vec<ScriptTrackOut>,
    media: &[MediaItem],
) -> Result<(Vec<Track>, Vec<u64>), NeovegError> {
    use std::collections::HashMap;
    let mut pool: HashMap<u64, (TrackKind, &neoveg_engine::model::Event)> = HashMap::new();
    for t in old {
        for e in &t.events {
            pool.insert(e.id, (t.kind, e));
        }
    }
    let mut used_events: std::collections::HashSet<u64> = std::collections::HashSet::new();
    let mut used = vec![false; old.len()];
    let mut tracks: Vec<Track> = Vec::with_capacity(out.len());
    let mut new_selected = Vec::new();
    for t in out {
        let mut tr = match take_orig(t.orig, &mut used, "trilha")? {
            Some(i) => {
                let Some(src) = old.get(i) else {
                    return Err(NeovegError::Internal(
                        "índice de trilha fora da lista".into(),
                    ));
                };
                let mut tr = src.clone();
                if let Some(name) = &t.name {
                    tr.name = truncate_str(name.trim(), 128);
                }
                tr
            }
            None => {
                let kind = if t.is_video {
                    TrackKind::Video
                } else {
                    TrackKind::Audio
                };
                let n = tracks.iter().filter(|x| x.kind == kind).count() + 1;
                let name = t
                    .name
                    .as_deref()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| match kind {
                        TrackKind::Video => format!("Vídeo {n}"),
                        TrackKind::Audio => format!("Áudio {n}"),
                    });
                Track::new(kind, &truncate_str(&name, 128))
            }
        };
        if let Some(m) = t.mute {
            tr.mute = m;
        }
        if let Some(s) = t.solo {
            tr.solo = s;
        }
        let video = tr.kind == TrackKind::Video;
        if let Some(list) = &t.effects {
            tr.fx = script_effects(list, &tr.fx, video, "trilha")?;
        }
        if let Some(list) = &t.envelopes {
            tr.envelopes = script_envelopes(list, &tr.envelopes, tr.kind)?;
        }
        let mut events = Vec::with_capacity(t.events.len());
        for eo in &t.events {
            if let (true, Some(src_id)) = (eo.is_new, eo.copy_of) {
                let Some((kind, src)) = pool.get(&src_id) else {
                    return Err(bad(format!("evento de origem desconhecido: {src_id}")));
                };
                if *kind != tr.kind {
                    return Err(bad(
                        "cópia de evento de vídeo em trilha de áudio, ou o contrário",
                    ));
                }
                let mut ev = script_copy_content(src, eo.shift)?;
                apply_event_changes(&mut ev, eo)?;
                if let Some(list) = &eo.effects {
                    ev.fx = script_effects(list, &ev.fx, video, "evento")?;
                }
                if let Some(list) = &eo.envelopes {
                    ev.envelopes = script_envelopes(list, &ev.envelopes, tr.kind)?;
                }
                if let Some(raw) = &eo.takes {
                    let total = ev.rate.scale_ticks(ev.length);
                    let list = script_takes(raw, tr.kind, media, total)?;
                    let a = script_active(eo.active_take, list.len())?;
                    if !takes::replace_takes(&mut ev, list, a) {
                        return Err(NeovegError::Internal("lista de takes recusada".into()));
                    }
                    if let Some(r) = subclip_reverse(raw, a) {
                        ev.reverse = r;
                    }
                }
                if eo.selected {
                    new_selected.push(ev.id);
                }
                events.push(ev);
                continue;
            }
            if eo.is_new {
                let mut ev = new_script_event(eo, tr.kind, media)?;
                if let Some(list) = &eo.effects {
                    ev.fx = script_effects(list, &[], video, "evento")?;
                }
                if let Some(list) = &eo.envelopes {
                    ev.envelopes = script_envelopes(list, &[], tr.kind)?;
                }
                if eo.selected {
                    new_selected.push(ev.id);
                }
                events.push(ev);
                continue;
            }
            let Some((kind, src)) = pool.get(&eo.id) else {
                return Err(bad(format!("evento desconhecido: {}", eo.id)));
            };
            if !used_events.insert(eo.id) {
                return Err(bad(format!("o evento {} aparece mais de uma vez", eo.id)));
            }
            if *kind != tr.kind {
                return Err(bad("evento de vídeo em trilha de áudio, ou o contrário"));
            }
            let mut ev = (*src).clone();
            apply_event_changes(&mut ev, eo)?;
            if let Some(list) = &eo.effects {
                ev.fx = script_effects(list, &ev.fx, video, "evento")?;
            }
            if let Some(list) = &eo.envelopes {
                ev.envelopes = script_envelopes(list, &ev.envelopes, tr.kind)?;
            }
            if let Some(raw) = &eo.takes {
                let total = ev.rate.scale_ticks(ev.length);
                let list = script_takes(raw, tr.kind, media, total)?;
                let a = script_active(eo.active_take, list.len())?;
                if !takes::replace_takes(&mut ev, list, a) {
                    return Err(NeovegError::Internal("lista de takes recusada".into()));
                }
                if let Some(r) = subclip_reverse(raw, a) {
                    ev.reverse = r;
                }
            } else if eo.active_take.is_some() {
                let a = script_active(eo.active_take, takes::take_count(&ev))?;
                takes::set_active(&mut ev, a);
            }
            events.push(ev);
        }
        tr.events = events;
        tracks.push(tr);
    }
    Ok((tracks, new_selected))
}

fn marker_ticks(ticks: i64) -> Result<Ticks, NeovegError> {
    let t = script_ticks(ticks, "tempo do marcador")?;
    Ok(t.clamp_safe(Ticks::ZERO, Ticks::from_secs_i64(48 * 3600)))
}

fn marker_label(label: &str) -> String {
    if label.trim().is_empty() {
        "Marcador".into()
    } else {
        truncate_str(label.trim(), 128)
    }
}

fn command_marker_type(raw: &str) -> String {
    let clean: String = raw.trim().chars().filter(|&c| c != '\0').take(64).collect();
    if clean.is_empty() {
        "Unknown".into()
    } else {
        clean
    }
}

fn command_marker_param(raw: &str) -> String {
    raw.chars().filter(|&c| c != '\0').take(512).collect()
}

fn command_marker_comment(raw: &str) -> String {
    raw.trim()
        .chars()
        .filter(|&c| c != '\0')
        .take(256)
        .collect()
}

/// Remonta os marcadores comuns e de comando (`Project.Markers` e
/// `Project.CommandMarkers`). Um marcador que não mudou mantém id, tipo e
/// tempo exatos. Se `cmd_out` for `None`, os marcadores de comando existentes
/// são preservados intactos.
fn rebuild_all_markers(
    old: &[Marker],
    regular_out: Vec<ScriptMarkerOut>,
    cmd_out: Option<Vec<ScriptCommandMarkerOut>>,
) -> Result<Vec<Marker>, NeovegError> {
    let mut used = vec![false; old.len()];
    let extra = cmd_out.as_ref().map_or_else(
        || old.iter().filter(|m| m.kind == MarkerKind::Command).count(),
        Vec::len,
    );
    let mut markers: Vec<Marker> = Vec::with_capacity(regular_out.len().saturating_add(extra));
    for m in regular_out {
        match take_orig(m.orig, &mut used, "marcador")? {
            Some(i) => {
                let Some(src) = old.get(i) else {
                    return Err(NeovegError::Internal(
                        "índice de marcador fora da lista".into(),
                    ));
                };
                if src.kind == MarkerKind::Command {
                    return Err(bad("marcador de comando na lista Project.Markers"));
                }
                let mut mk = src.clone();
                if let Some(t) = m.ticks {
                    mk.t = marker_ticks(t)?;
                }
                if let Some(l) = m.label {
                    mk.label = marker_label(&l);
                }
                markers.push(mk);
            }
            None => markers.push(Marker {
                id: neoveg_engine::model::new_id(),
                t: marker_ticks(m.ticks.unwrap_or(0))?,
                label: marker_label(m.label.as_deref().unwrap_or("")),
                ..Default::default()
            }),
        }
    }
    match cmd_out {
        Some(list) => {
            for cm in list {
                match take_orig(cm.orig, &mut used, "marcador de comando")? {
                    Some(i) => {
                        let Some(src) = old.get(i) else {
                            return Err(NeovegError::Internal(
                                "índice de marcador de comando fora da lista".into(),
                            ));
                        };
                        if src.kind != MarkerKind::Command {
                            return Err(bad("marcador comum na lista Project.CommandMarkers"));
                        }
                        let mut mk = src.clone();
                        if let Some(t) = cm.ticks {
                            mk.t = marker_ticks(t)?;
                        }
                        if let Some(ct) = cm.command_type {
                            mk.command_type = command_marker_type(&ct);
                        }
                        if let Some(param) = cm.parameter {
                            mk.command_arg = command_marker_param(&param);
                        }
                        if let Some(comment) = cm.comment {
                            mk.label = command_marker_comment(&comment);
                        }
                        markers.push(mk);
                    }
                    None => markers.push(Marker {
                        id: neoveg_engine::model::new_id(),
                        t: marker_ticks(cm.ticks.unwrap_or(0))?,
                        label: command_marker_comment(cm.comment.as_deref().unwrap_or("")),
                        kind: MarkerKind::Command,
                        command_type: command_marker_type(
                            cm.command_type.as_deref().unwrap_or("Unknown"),
                        ),
                        command_arg: command_marker_param(cm.parameter.as_deref().unwrap_or("")),
                    }),
                }
            }
        }
        None => {
            for m in old {
                if m.kind == MarkerKind::Command {
                    markers.push(m.clone());
                }
            }
        }
    }
    Ok(markers)
}

/// Remonta as regiões na ordem final do script (mesmas regras dos
/// marcadores). Uma região que não mudou mantém id e tempos exatos.
fn rebuild_regions(
    old: &[neoveg_engine::model::Region],
    out: Vec<ScriptRegionOut>,
) -> Result<Vec<neoveg_engine::model::Region>, NeovegError> {
    let mut used = vec![false; old.len()];
    let mut regions = Vec::with_capacity(out.len());
    for r in out {
        let mut reg = match take_orig(r.orig, &mut used, "região")? {
            Some(i) => old
                .get(i)
                .cloned()
                .ok_or_else(|| NeovegError::Internal("índice de região fora da lista".into()))?,
            None => neoveg_engine::model::Region {
                id: neoveg_engine::model::new_id(),
                start: Ticks::ZERO,
                end: Ticks::ZERO,
                label: String::new(),
            },
        };
        let len = reg.end - reg.start;
        if let Some(t) = r.ticks {
            reg.start = marker_ticks(t)?;
        }
        let len = match r.length {
            Some(l) => script_ticks(l, "duração da região")?,
            None => len,
        };
        if len < Ticks::ZERO {
            return Err(bad("região com duração negativa"));
        }
        reg.end = reg.start + len;
        if let Some(l) = r.label {
            reg.label = truncate_str(l.trim(), 128);
        }
        regions.push(reg);
    }
    Ok(regions)
}

/// Grupos criados pelo script vêm com número negativo (mesmo número = mesmo
/// grupo): cada um ganha um id novo.
fn assign_new_groups(project: &mut neoveg_engine::model::Project) {
    let mut fresh: std::collections::HashMap<u64, u64> = std::collections::HashMap::new();
    for t in &mut project.tracks {
        for ev in &mut t.events {
            if let Some(g) = ev.group {
                if (g as i64) < 0 {
                    ev.group = Some(*fresh.entry(g).or_insert_with(neoveg_engine::model::new_id));
                }
            }
        }
    }
}

fn apply_script_output(
    out: ScriptOutputPayload,
    imported: Vec<MediaItem>,
    session: &mut EditorSession,
    host: &mut HeadlessHost,
    messages_out: &mut Vec<String>,
) -> Result<(), NeovegError> {
    if !out.ok {
        let msg = out
            .error
            .unwrap_or_else(|| "exceção desconhecida ao executar script C#".into());
        return Err(NeovegError::InvalidInput(format!(
            "erro em tempo de execução no script C#: {msg}"
        )));
    }

    if out.protocol != SCRIPT_OUTPUT_PROTOCOL {
        return Err(NeovegError::Unsupported(
            "o assembly '.dll' foi gerado com uma versão antiga da ponte ScriptPortal.Vegas \
             do Neoveg; recompile o script"
                .into(),
        ));
    }
    let n_tracks = session.project.tracks.len();
    let n_markers = session.project.markers.len();
    let n_regions = session.project.regions.len();
    let n_events: usize = session.project.tracks.iter().map(|t| t.events.len()).sum();
    let out_events: usize = out.tracks.iter().map(|t| t.events.len()).sum();
    let out_cmd_markers = out.command_markers.as_ref().map_or(0, Vec::len);
    if out.tracks.len() > n_tracks.saturating_add(MAX_SCRIPT_ITEMS)
        || out_events > n_events.saturating_add(MAX_SCRIPT_ITEMS)
        || out.selected_events.len() > n_events
        || out.added_buses.len() > MAX_SCRIPT_ITEMS
        || out.markers.len().saturating_add(out_cmd_markers)
            > n_markers.saturating_add(MAX_SCRIPT_ITEMS)
        || out.media_effects.len() > MAX_SCRIPT_ITEMS
        || out.regions.len() > n_regions.saturating_add(MAX_SCRIPT_ITEMS)
        || out.commands.len() > MAX_SCRIPT_ITEMS
        || out.messages.len() > MAX_SCRIPT_ITEMS
    {
        return Err(NeovegError::InvalidInput(format!(
            "saída do script excede o limite de {MAX_SCRIPT_ITEMS} operações por execução"
        )));
    }

    let tracks_changed = !tracks_unchanged(&out.tracks, &session.project.tracks);
    let markers_changed = !markers_unchanged(&out.markers, &session.project.markers);
    let command_markers_changed =
        !command_markers_unchanged(out.command_markers.as_deref(), &session.project.markers);
    let media_fx_changed = !out.media_effects.is_empty();
    let regions_changed = !regions_unchanged(&out.regions, n_regions);
    let has_project_mutations = tracks_changed
        || !out.added_buses.is_empty()
        || markers_changed
        || command_markers_changed
        || media_fx_changed
        || regions_changed
        || !imported.is_empty();
    let had_history_cmd = out
        .commands
        .iter()
        .any(|c| matches!(c.as_str(), "edit.undo" | "edit.redo"));

    let orig_project = session.project.clone();
    let mut staged = session.clone();
    let saved_undo = if !had_history_cmd {
        std::mem::take(&mut staged.undo)
    } else {
        if has_project_mutations {
            staged.checkpoint();
        }
        Vec::new()
    };

    // seleção de trilha: o Neoveg seleciona uma por vez
    let selected_tracks: Vec<usize> = out
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| t.selected)
        .map(|(i, _)| i)
        .collect();
    // a mídia importada entra antes das trilhas, para os takes novos a acharem
    for item in imported {
        if !staged.project.media.iter().any(|m| m.id == item.id) {
            staged.project.media.push(item);
        }
    }
    if media_fx_changed {
        let mut seen_media = std::collections::HashSet::new();
        for mf in &out.media_effects {
            if !seen_media.insert(mf.media_id) {
                return Err(bad(format!(
                    "a mídia {} aparece mais de uma vez em media_effects",
                    mf.media_id
                )));
            }
            let Some(m) = staged.project.media.iter().find(|m| m.id == mf.media_id) else {
                return Err(bad(format!("mídia desconhecida: {}", mf.media_id)));
            };
            let video = m.has_video || !m.has_audio;
            let prev = staged.project.media_fx(mf.media_id);
            let fx = script_effects(&mf.effects, prev, video, "mídia")?;
            staged.project.set_media_fx(mf.media_id, fx);
        }
    }
    let mut new_selected = Vec::new();
    if tracks_changed {
        let (tracks, sel) =
            rebuild_tracks(&staged.project.tracks, out.tracks, &staged.project.media)?;
        staged.project.tracks = tracks;
        new_selected = sel;
        assign_new_groups(&mut staged.project);
        staged.project.sort_events();
    }

    for bus_name in out.added_buses {
        let clean = bus_name.as_deref().map(str::trim).filter(|s| !s.is_empty());
        if staged.project.add_audio_bus(clean).is_none() {
            return Err(NeovegError::InvalidInput(
                "script .NET excedeu o limite máximo de 26 barramentos auxiliares de áudio".into(),
            ));
        }
    }

    if markers_changed || command_markers_changed {
        staged.project.markers =
            rebuild_all_markers(&staged.project.markers, out.markers, out.command_markers)?;
    }
    if regions_changed {
        staged.project.regions = rebuild_regions(&staged.project.regions, out.regions)?;
    }

    let mut selection_changed = false;
    let mut staged_warnings: Vec<String> = Vec::new();
    let new_sel_track = selected_tracks.first().copied();
    if new_sel_track != staged.sel_track {
        staged.sel_track = new_sel_track;
        selection_changed = true;
    }
    if selected_tracks.len() > 1 {
        let n = selected_tracks.first().map_or(0, |i| i + 1);
        staged_warnings.push(format!(
            "O Neoveg seleciona uma trilha por vez; ficou selecionada a trilha {n}."
        ));
    }
    let existing: std::collections::HashSet<u64> = staged
        .project
        .tracks
        .iter()
        .flat_map(|t| t.events.iter().map(|e| e.id))
        .collect();
    let new_sel_events: std::collections::HashSet<u64> = out
        .selected_events
        .iter()
        .copied()
        .filter(|id| existing.contains(id))
        .chain(new_selected)
        .collect();
    if new_sel_events != staged.sel_events {
        staged.sel_events = new_sel_events;
        selection_changed = true;
    }
    if let (Some(s), Some(l)) = (out.sel_start_ticks, out.sel_length_ticks) {
        let s = script_ticks(s, "início da seleção")?;
        let l = script_ticks(l, "duração da seleção")?;
        let end = Ticks::from_raw(
            s.0.checked_add(l.0)
                .ok_or_else(|| bad("fim da seleção fora do limite"))?,
        );
        // como na linha do tempo: a seleção de tempo e a região de loop andam juntas
        if l > Ticks::ZERO {
            staged.time_sel = Some((s, end));
            staged.project.loop_region = Some((s, end));
        } else {
            staged.time_sel = None;
        }
        selection_changed = true;
    }

    let cursor_changed = if let Some(t) = out.cursor_ticks {
        staged.cursor = script_ticks(t, "cursor")?.clamp_safe(Ticks::ZERO, Ticks::MAX);
        true
    } else {
        false
    };

    for cmd_id in out.commands {
        let host_trait: &mut dyn CommandHost = host;
        if let Err(e) = run_command(&cmd_id, &mut staged, host_trait) {
            return Err(NeovegError::InvalidInput(format!(
                "script C# falhou ao executar comando '{cmd_id}': {e}"
            )));
        }
    }

    let cmd_checkpointed = if !had_history_cmd {
        let pushed = !staged.undo.is_empty();
        staged.undo = saved_undo;
        if has_project_mutations || pushed {
            staged.undo.push(orig_project);
            if staged.undo.len() > MAX_UNDO {
                staged.undo.remove(0);
            }
            staged.redo.clear();
        }
        pushed
    } else {
        false
    };

    if has_project_mutations || cmd_checkpointed {
        let _ = staged.project.sanitize();
        staged.changed();
    } else if cursor_changed || selection_changed {
        staged.generation += 1;
    }

    *session = staged;
    messages_out.extend(staged_warnings);
    messages_out.extend(out.messages);
    Ok(())
}

/// Comando que uma extensão registrou (`CustomCommand`), para os menus.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct ExtensionCommand {
    /// Id estável enquanto o Neoveg roda (`ext.N`).
    pub id: String,
    pub name: String,
    pub display_name: String,
    /// `CommandCategory` (File, Edit, View, Insert, Tools, Options, Help).
    pub category: String,
    /// Comando pai (submenu), se houver.
    pub parent: Option<String>,
    /// Nome do arquivo da extensão, sem extensão.
    pub extension: String,
    pub enabled: bool,
    pub is_checked: bool,
}

impl Default for ExtensionCommand {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            display_name: String::new(),
            category: String::new(),
            parent: None,
            extension: String::new(),
            enabled: true,
            is_checked: false,
        }
    }
}

/// Resultado de [`load_extensions`]: todos os comandos registrados e as
/// extensões que falharam ao carregar (uma não impede as outras).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExtensionLoad {
    pub commands: Vec<ExtensionCommand>,
    pub errors: Vec<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ExtLoadPayload {
    ok: bool,
    error: Option<String>,
    commands: Vec<ExtensionCommand>,
    errors: Vec<String>,
}

/// Máximo de `.dll` lidas das pastas de extensões (§0.4).
const MAX_EXTENSION_FILES: usize = 256;

/// `.dll` nas pastas de extensões (e nas subpastas diretas, uma por extensão),
/// em ordem. O host só carrega as que referenciam a API do VEGAS.
pub fn find_extension_files(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let push_dir = |d: &Path, out: &mut Vec<PathBuf>| {
        let Ok(rd) = std::fs::read_dir(d) else {
            return;
        };
        let mut files: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dll")))
            .collect();
        files.sort();
        out.extend(files);
    };
    for d in dirs {
        push_dir(d, &mut out);
        if let Ok(rd) = std::fs::read_dir(d) {
            let mut subs: Vec<PathBuf> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            subs.sort();
            for sd in subs {
                push_dir(&sd, &mut out);
            }
        }
    }
    out.truncate(MAX_EXTENSION_FILES);
    out
}

/// Limites de uma extensão em código-fonte (§0.4: o pacote vem da internet).
const MAX_SOURCE_MANIFEST_BYTES: u64 = 64 * 1024;
const MAX_SOURCE_FILES: usize = 64;
const MAX_SOURCE_FILE_BYTES: u64 = 1 << 20;

/// Manifesto de uma extensão em código-fonte (o `.json` de entrada de um
/// pacote `extensao` da loja).
#[derive(Deserialize)]
struct SourceExtensionManifest {
    #[serde(default)]
    formato: u32,
    #[serde(default)]
    fontes: Vec<String>,
}

/// Lê o manifesto e devolve os `.cs` da extensão, todos dentro da pasta dele.
pub(crate) fn source_extension_files(manifest: &Path) -> Result<Vec<PathBuf>, NeovegError> {
    let meta = std::fs::metadata(manifest)
        .map_err(|e| NeovegError::Io(format!("manifesto da extensão: {e}")))?;
    if meta.len() > MAX_SOURCE_MANIFEST_BYTES {
        return Err(NeovegError::InvalidInput(
            "manifesto da extensão grande demais".into(),
        ));
    }
    let text = std::fs::read_to_string(manifest)
        .map_err(|e| NeovegError::Io(format!("manifesto da extensão: {e}")))?;
    let m: SourceExtensionManifest = serde_json::from_str(&text)
        .map_err(|e| NeovegError::Json(format!("manifesto da extensão inválido: {e}")))?;
    if m.formato != 1 {
        return Err(NeovegError::Unsupported(format!(
            "formato {} de manifesto de extensão não suportado",
            m.formato
        )));
    }
    if m.fontes.is_empty() || m.fontes.len() > MAX_SOURCE_FILES {
        return Err(NeovegError::InvalidInput(format!(
            "a extensão deve listar de 1 a {MAX_SOURCE_FILES} arquivos .cs em \"fontes\""
        )));
    }
    let dir = manifest.parent().unwrap_or_else(|| Path::new("."));
    let mut out = Vec::new();
    for rel in &m.fontes {
        let ok_name = !rel.is_empty()
            && rel.len() <= 200
            && rel.to_ascii_lowercase().ends_with(".cs")
            && rel
                .split('/')
                .all(|c| !c.is_empty() && c != "." && c != ".." && !c.contains(['\\', ':']));
        if !ok_name {
            return Err(NeovegError::InvalidInput(format!(
                "arquivo de extensão inválido: {rel}"
            )));
        }
        let p = rel.split('/').fold(dir.to_path_buf(), |p, c| p.join(c));
        let len = std::fs::metadata(&p)
            .map_err(|e| NeovegError::Io(format!("{rel}: {e}")))?
            .len();
        if len > MAX_SOURCE_FILE_BYTES {
            return Err(NeovegError::InvalidInput(format!(
                "{rel}: arquivo grande demais"
            )));
        }
        out.push(p);
    }
    Ok(out)
}

/// Nome de assembly seguro para o id de um pacote.
fn source_extension_assembly(id: &str) -> String {
    let clean: String = id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .take(64)
        .collect();
    format!("NeovegExt_{clean}")
}

/// Compila uma extensão em código-fonte (pacote `extensao` da loja) contra a
/// ponte, para ela usar o mesmo `Vegas` do host. O resultado fica em cache
/// pelo conteúdo dos fontes e da API: só compila de novo quando algo muda.
pub fn build_source_extension(id: &str, manifest: &Path) -> Result<PathBuf, NeovegError> {
    let env = dotnet_host::find_dotnet_env()?;
    if !env.has_sdk || env.csc.is_none() {
        return Err(NeovegError::Unsupported(
            "o compilador C# (Roslyn csc.dll) é necessário para compilar extensões em código-fonte"
                .into(),
        ));
    }
    let sources = source_extension_files(manifest)?;
    let asm = source_extension_assembly(id);
    let mut key = Vec::new();
    key.extend_from_slice(b"csc-v1:");
    key.extend_from_slice(SCRIPT_PORTAL_VEGAS_CS.as_bytes());
    key.extend_from_slice(env.tfm.as_bytes());
    key.push(u8::from(env.use_winforms()));
    let mut texts = Vec::new();
    for p in &sources {
        let text = std::fs::read_to_string(p)
            .map_err(|e| NeovegError::Io(format!("{}: {e}", p.display())))?;
        key.extend_from_slice(
            p.file_name()
                .map(|n| n.as_encoded_bytes())
                .unwrap_or_default(),
        );
        key.push(0);
        key.extend_from_slice(text.as_bytes());
        key.push(0);
        texts.push(text);
    }
    let hash = neoveg_engine::store::sha256_hex(&key);
    let stage = std::env::temp_dir()
        .join("neoveg_extsrc")
        .join(format!("{asm}_{}", hash.get(..16).unwrap_or(&hash)));
    let out_dir = stage.join("out");
    let dll = out_dir.join(format!("{asm}.dll"));
    if dll.is_file() {
        return Ok(dll);
    }
    let bridge = ensure_bridge_dll(&env)?;
    let src_dir = stage.join("src");
    std::fs::create_dir_all(&src_dir)
        .map_err(|e| NeovegError::Io(format!("erro ao criar pasta da extensão: {e}")))?;
    std::fs::create_dir_all(&out_dir)
        .map_err(|e| NeovegError::Io(format!("erro ao criar saída da extensão: {e}")))?;
    let mut cs_files = Vec::with_capacity(texts.len());
    for (i, text) in texts.iter().enumerate() {
        let p = src_dir.join(format!("Fonte{i}.cs"));
        std::fs::write(&p, rewrite_sony_vegas_namespace(text).as_bytes())
            .map_err(|e| NeovegError::Io(format!("erro ao preparar a extensão: {e}")))?;
        cs_files.push(p);
    }
    if let Err(err) = invoke_csc(
        &env,
        &src_dir.join("csc.rsp"),
        &dll,
        &cs_files,
        &[bridge],
        &format!("a extensão {id}"),
    ) {
        // sem cache de uma compilação que falhou
        let _ = std::fs::remove_dir_all(&stage);
        return Err(err);
    }
    Ok(dll)
}

/// Extensões em código-fonte numa pasta de extensões: cada subpasta com um
/// `extensao.json` (id = nome da subpasta), em ordem.
pub fn find_source_extensions(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<(String, PathBuf)> = rd
        .flatten()
        .map(|e| e.path())
        .filter_map(|p| {
            let m = p.join("extensao.json");
            let id = p.file_name()?.to_str()?.to_string();
            m.is_file().then_some((id, m))
        })
        .take(MAX_EXTENSION_FILES)
        .collect();
    out.sort();
    out
}

/// Carrega as extensões (`ICustomCommandModule`) das `.dll` indicadas no host
/// .NET, que fica com elas vivas; as já carregadas não recarregam. Devolve os
/// comandos de todas.
pub fn load_extensions(
    files: &[PathBuf],
    session: &EditorSession,
) -> Result<ExtensionLoad, NeovegError> {
    let env = dotnet_host::find_dotnet_env()?;
    if !env.has_sdk {
        return Err(NeovegError::Unsupported(
            "o host de extensões precisa do .NET SDK para preparar a API ScriptPortal.Vegas".into(),
        ));
    }
    let seq = RUN_SEQ.fetch_add(1, Ordering::Relaxed);
    let probe = ProbeRun::start(seq);
    render_runs().insert(seq, Arc::new(session.project.clone()));
    let stage = TempDirGuard(std::env::temp_dir().join(format!(
        "neoveg_ext_{}_{}",
        std::process::id(),
        seq
    )));
    std::fs::create_dir_all(&stage.0)
        .map_err(|e| NeovegError::Io(format!("erro ao criar pasta temporária .NET: {e}")))?;
    let result_path = stage.0.join("ext_result.json");
    let paths = files
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let payload = build_snapshot_ext(session, &result_path, None, probe.token(), paths, None)?;
    let bridge = ensure_bridge_dll(&env)?;
    dotnet_host::invoke_component(
        &env,
        &bridge,
        "ScriptPortal.Vegas.ExtensionHost, ScriptPortal.Vegas",
        "Load",
        &payload,
    )?;
    let text = read_bridge_result(&result_path)?;
    let parsed: ExtLoadPayload = serde_json::from_str(&text)
        .map_err(|e| NeovegError::Json(format!("resposta inválida do host de extensões: {e}")))?;
    if !parsed.ok {
        return Err(NeovegError::InvalidInput(
            parsed
                .error
                .unwrap_or_else(|| "falha ao carregar extensões".into()),
        ));
    }
    *ext_baseline() = Some(session.project.clone());
    Ok(ExtensionLoad {
        commands: parsed.commands,
        errors: parsed.errors,
    })
}

/// Roda um comando de extensão sobre o estado atual da sessão; as mudanças
/// entram como um passo de desfazer, como as de um script.
pub fn run_extension_command(
    command_id: &str,
    session: &mut EditorSession,
    host: &mut HeadlessHost,
    messages_out: &mut Vec<String>,
    options: &ScriptRunOptions,
) -> Result<(), NeovegError> {
    let env = dotnet_host::find_dotnet_env()?;
    let seq = RUN_SEQ.fetch_add(1, Ordering::Relaxed);
    let probe = ProbeRun::start(seq);
    render_runs().insert(seq, Arc::new(session.project.clone()));
    if let Some(ui) = &options.ui {
        ui_runs().insert(seq, Arc::clone(ui));
    }
    let stage = TempDirGuard(std::env::temp_dir().join(format!(
        "neoveg_extcmd_{}_{}",
        std::process::id(),
        seq
    )));
    std::fs::create_dir_all(&stage.0)
        .map_err(|e| NeovegError::Io(format!("erro ao criar pasta temporária .NET: {e}")))?;
    let result_path = stage.0.join("ext_result.json");
    let payload = build_snapshot_ext(
        session,
        &result_path,
        None,
        probe.token(),
        Vec::new(),
        Some(truncate_str(command_id, 64)),
    )?;
    let bridge = ensure_bridge_dll(&env)?;
    dotnet_host::invoke_component(
        &env,
        &bridge,
        "ScriptPortal.Vegas.ExtensionHost, ScriptPortal.Vegas",
        "Invoke",
        &payload,
    )?;
    let text = read_bridge_result(&result_path)?;
    let parsed: ScriptOutputPayload = serde_json::from_str(&text)
        .map_err(|e| NeovegError::Json(format!("resposta JSON inválida da extensão: {e}")))?;
    let result = apply_script_output(parsed, probe.take(), session, host, messages_out);
    // a extensão continua do estado atual (o que o comando mudou já está nele)
    ext_reload(session)?;
    result
}

/// Janela principal do Neoveg, informada pela interface (0 = desconhecida).
static HOST_WINDOW: AtomicU64 = AtomicU64::new(0);

/// A interface informa a janela principal (HWND no Windows): as janelas de
/// extensão ficam presas a ela (minimizam e voltam junto).
pub fn set_host_window(handle: u64) {
    HOST_WINDOW.store(handle, Ordering::Relaxed);
}

/// Último projeto sincronizado com o host de extensões (a base das mudanças
/// feitas pelas janelas de extensão).
static EXT_BASELINE: Mutex<Option<neoveg_engine::model::Project>> = Mutex::new(None);

fn ext_baseline() -> MutexGuard<'static, Option<neoveg_engine::model::Project>> {
    EXT_BASELINE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Mesmo conteúdo (o projeto não tem `PartialEq`; compara a serialização).
fn same_project(a: &neoveg_engine::model::Project, b: &neoveg_engine::model::Project) -> bool {
    match (serde_json::to_vec(a), serde_json::to_vec(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

/// Recarrega o host de extensões com o estado atual (nova base).
fn ext_reload(session: &EditorSession) -> Result<(), NeovegError> {
    let env = dotnet_host::find_dotnet_env()?;
    let seq = RUN_SEQ.fetch_add(1, Ordering::Relaxed);
    let probe = ProbeRun::start(seq);
    let stage = TempDirGuard(std::env::temp_dir().join(format!(
        "neoveg_extrl_{}_{}",
        std::process::id(),
        seq
    )));
    std::fs::create_dir_all(&stage.0)
        .map_err(|e| NeovegError::Io(format!("erro ao criar pasta temporária .NET: {e}")))?;
    let payload = build_snapshot_ext(
        session,
        &stage.0.join("unused.json"),
        None,
        probe.token(),
        Vec::new(),
        None,
    )?;
    let bridge = ensure_bridge_dll(&env)?;
    dotnet_host::invoke_component(
        &env,
        &bridge,
        "ScriptPortal.Vegas.ExtensionHost, ScriptPortal.Vegas",
        "Reload",
        &payload,
    )?;
    *ext_baseline() = Some(session.project.clone());
    Ok(())
}

/// Resultado de [`sync_extensions`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtensionSync {
    /// Nenhuma janela de extensão aberta: não precisa sincronizar de novo
    /// até outro comando de extensão rodar.
    Idle,
    /// Janelas abertas, nada mudou por elas.
    NoChange,
    /// As mudanças das janelas entraram no projeto (um passo de desfazer).
    Applied,
    /// O projeto também mudou fora da extensão desde a última sincronização: a
    /// mudança da extensão foi descartada para não perder a do usuário (§0).
    Conflict,
}

/// Traz para a sessão o que as janelas de extensão mudaram desde a última
/// sincronização e recarrega a extensão com o estado atual.
pub fn sync_extensions(
    session: &mut EditorSession,
    host: &mut HeadlessHost,
    messages_out: &mut Vec<String>,
) -> Result<ExtensionSync, NeovegError> {
    let Some(base) = ext_baseline().clone() else {
        return Ok(ExtensionSync::Idle);
    };
    let env = dotnet_host::find_dotnet_env()?;
    let seq = RUN_SEQ.fetch_add(1, Ordering::Relaxed);
    let stage = TempDirGuard(std::env::temp_dir().join(format!(
        "neoveg_extsync_{}_{}",
        std::process::id(),
        seq
    )));
    std::fs::create_dir_all(&stage.0)
        .map_err(|e| NeovegError::Io(format!("erro ao criar pasta temporária .NET: {e}")))?;
    let result_path = stage.0.join("sync.json");
    let req = serde_json::to_vec(&serde_json::json!({
        "result_path": result_path.to_string_lossy(),
    }))
    .map_err(|e| NeovegError::Json(e.to_string()))?;
    let bridge = ensure_bridge_dll(&env)?;
    dotnet_host::invoke_component(
        &env,
        &bridge,
        "ScriptPortal.Vegas.ExtensionHost, ScriptPortal.Vegas",
        "Sync",
        &req,
    )?;
    let text = read_bridge_result(&result_path)?;
    let parsed: ScriptOutputPayload = serde_json::from_str(&text)
        .map_err(|e| NeovegError::Json(format!("resposta inválida da sincronização: {e}")))?;
    if !parsed.docks_open {
        return Ok(ExtensionSync::Idle);
    }
    let user_changed = !same_project(&session.project, &base);
    // aplica numa cópia da base para saber se a extensão mudou algo
    let mut tmp = session.clone();
    tmp.project = base.clone();
    tmp.undo.clear();
    tmp.redo.clear();
    let mut msgs = Vec::new();
    apply_script_output(parsed, Vec::new(), &mut tmp, host, &mut msgs)?;
    let ext_changed = !same_project(&tmp.project, &base);
    let outcome = match (ext_changed, user_changed) {
        (false, _) => ExtensionSync::NoChange,
        (true, false) => {
            session
                .undo
                .push(std::mem::replace(&mut session.project, tmp.project));
            if session.undo.len() > MAX_UNDO {
                session.undo.remove(0);
            }
            session.redo.clear();
            session.dirty = true;
            messages_out.extend(msgs);
            ExtensionSync::Applied
        }
        (true, true) => ExtensionSync::Conflict,
    };
    if outcome != ExtensionSync::NoChange || user_changed {
        ext_reload(session)?;
    }
    Ok(outcome)
}

/// Evento do Neoveg entregue às extensões (eventos da classe `Vegas`,
/// Scripting API Summary). As mudanças na timeline (`TrackCountChanged`,
/// `MarkersChanged`...) não precisam ser listadas: o host as descobre
/// comparando o projeto com o da última sincronização.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExtensionEvent {
    /// Um projeto começa a abrir (com o arquivo, se houver).
    ProjectOpening(Option<PathBuf>),
    ProjectOpened,
    ProjectClosed,
    AppInitialized,
    AppActivated,
    AppDeactivate,
    RenderStarted,
    /// Render terminado: arquivo de saída e o erro, se falhou.
    RenderFinished {
        path: PathBuf,
        canceled: bool,
        error: Option<String>,
    },
}

impl ExtensionEvent {
    fn to_json(&self) -> serde_json::Value {
        match self {
            Self::ProjectOpening(p) => serde_json::json!({
                "name": "ProjectOpening",
                "file": p.as_ref().map(|p| p.to_string_lossy().to_string()).unwrap_or_default(),
            }),
            Self::ProjectOpened => serde_json::json!({ "name": "ProjectOpened" }),
            Self::ProjectClosed => serde_json::json!({ "name": "ProjectClosed" }),
            Self::AppInitialized => serde_json::json!({ "name": "AppInitialized" }),
            Self::AppActivated => serde_json::json!({ "name": "AppActivated" }),
            Self::AppDeactivate => serde_json::json!({ "name": "AppDeactivate" }),
            Self::RenderStarted => serde_json::json!({ "name": "RenderStarted" }),
            Self::RenderFinished {
                path,
                canceled,
                error,
            } => {
                let status = if *canceled {
                    "Canceled"
                } else if error.is_some() {
                    "Failed"
                } else {
                    "Complete"
                };
                serde_json::json!({
                    "name": "RenderFinished",
                    "file": path.to_string_lossy(),
                    "status": status,
                    "error": error.clone().unwrap_or_default(),
                    "percent": if status == "Complete" { 100 } else { 0 },
                })
            }
        }
    }
}

/// Máximo de eventos entregues numa chamada (o resto fica para a próxima).
pub const MAX_EXTENSION_EVENTS: usize = 64;

/// Avisa as extensões carregadas: dispara os `events` e os eventos de mudança
/// desde a última sincronização (trilhas, eventos, marcadores, mídia,
/// seleção). O que os inscritos mudarem entra no projeto como um passo de
/// desfazer, como na sincronização das janelas. Sem extensão carregada,
/// devolve `Idle` sem abrir o .NET.
pub fn notify_extensions(
    session: &mut EditorSession,
    host: &mut HeadlessHost,
    events: &[ExtensionEvent],
    messages_out: &mut Vec<String>,
) -> Result<ExtensionSync, NeovegError> {
    if ext_baseline().is_none() {
        return Ok(ExtensionSync::Idle);
    }
    let env = dotnet_host::find_dotnet_env()?;
    let seq = RUN_SEQ.fetch_add(1, Ordering::Relaxed);
    let probe = ProbeRun::start(seq);
    let stage = TempDirGuard(std::env::temp_dir().join(format!(
        "neoveg_extev_{}_{}",
        std::process::id(),
        seq
    )));
    std::fs::create_dir_all(&stage.0)
        .map_err(|e| NeovegError::Io(format!("erro ao criar pasta temporária .NET: {e}")))?;
    let result_path = stage.0.join("notify.json");
    let payload = build_snapshot_ext(session, &result_path, None, probe.token(), Vec::new(), None)?;
    let mut snap: serde_json::Value =
        serde_json::from_slice(&payload).map_err(|e| NeovegError::Json(e.to_string()))?;
    if let Some(obj) = snap.as_object_mut() {
        obj.insert(
            "events".into(),
            serde_json::Value::Array(
                events
                    .iter()
                    .take(MAX_EXTENSION_EVENTS)
                    .map(ExtensionEvent::to_json)
                    .collect(),
            ),
        );
    }
    let payload = serde_json::to_vec(&snap).map_err(|e| NeovegError::Json(e.to_string()))?;
    let bridge = ensure_bridge_dll(&env)?;
    dotnet_host::invoke_component(
        &env,
        &bridge,
        "ScriptPortal.Vegas.ExtensionHost, ScriptPortal.Vegas",
        "Notify",
        &payload,
    )?;
    let text = read_bridge_result(&result_path)?;
    let parsed: ScriptOutputPayload = serde_json::from_str(&text)
        .map_err(|e| NeovegError::Json(format!("resposta inválida dos eventos: {e}")))?;
    if !parsed.ok {
        return Err(NeovegError::InvalidInput(format!(
            "erro nas extensões: {}",
            parsed.error.clone().unwrap_or_default()
        )));
    }
    let docks_open = parsed.docks_open;
    // o host .NET agora tem o estado atual como base
    *ext_baseline() = Some(session.project.clone());
    let mut tmp = session.clone();
    tmp.undo.clear();
    tmp.redo.clear();
    let mut msgs = Vec::new();
    apply_script_output(parsed, Vec::new(), &mut tmp, host, &mut msgs)?;
    messages_out.extend(msgs);
    if same_project(&tmp.project, &session.project) {
        return Ok(if docks_open {
            ExtensionSync::NoChange
        } else {
            ExtensionSync::Idle
        });
    }
    session
        .undo
        .push(std::mem::replace(&mut session.project, tmp.project));
    if session.undo.len() > MAX_UNDO {
        session.undo.remove(0);
    }
    session.redo.clear();
    session.dirty = true;
    ext_reload(session)?;
    Ok(ExtensionSync::Applied)
}

/// Lê a resposta da ponte, com limite de tamanho (§0.4).
fn read_bridge_result(path: &Path) -> Result<String, NeovegError> {
    let meta = std::fs::metadata(path).map_err(|e| {
        NeovegError::InvalidInput(format!("a ponte .NET não produziu resposta: {e}"))
    })?;
    if meta.len() > MAX_SCRIPT_OUTPUT_BYTES {
        return Err(NeovegError::InvalidInput(
            "resposta da ponte .NET excede o limite de 4 MiB".into(),
        ));
    }
    std::fs::read_to_string(path)
        .map_err(|e| NeovegError::Io(format!("erro ao ler a resposta da ponte .NET: {e}")))
}

/// Compila (para `.cs`) e executa um script C# ou assembly `.dll` usando o
/// runtime `.NET Core` carregado sob demanda por `netcorehost`.
pub fn run_cs_script_impl(
    script_path: &Path,
    source_or_none: Option<&str>,
    session: &mut EditorSession,
    host: &mut HeadlessHost,
    messages_out: &mut Vec<String>,
    options: &ScriptRunOptions,
) -> Result<(), NeovegError> {
    if source_or_none.is_none() {
        validate_managed_dll_header(script_path)?;
    }

    let env = dotnet_host::find_dotnet_env()?;
    let seq = RUN_SEQ.fetch_add(1, Ordering::Relaxed);
    // mídia importada pelo script (AddMedia) fica aqui até o fim da execução
    let probe = ProbeRun::start(seq);
    render_runs().insert(seq, Arc::new(session.project.clone()));
    if let Some(ui) = &options.ui {
        ui_runs().insert(seq, Arc::clone(ui));
    }
    // compila sem o WinForms real quando pedido; o runtime carregado não muda
    let compile_env = if options.force_forms_shim {
        env.without_winforms()
    } else {
        env.clone()
    };
    let stage = TempDirGuard(std::env::temp_dir().join(format!(
        "neoveg_cs_{}_{}",
        std::process::id(),
        seq
    )));
    std::fs::create_dir_all(&stage.0)
        .map_err(|e| NeovegError::Io(format!("erro ao criar pasta temporária .NET: {e}")))?;

    let result_path = stage.0.join("script_result.json");
    let mut last_exit_code = 0;

    if let Some(src) = source_or_none {
        let dll_path = compile_cs_project(&compile_env, Some(src), &stage.0)?;
        let payload = build_snapshot(session, &result_path, None, probe.token())?;
        last_exit_code = dotnet_host::invoke_component(
            &env,
            &dll_path,
            "ScriptPortal.Vegas.NeovegBridge, NeovegScript",
            "RunEntry",
            &payload,
        )?;
    } else if env.has_sdk {
        let loader_dll = ensure_bridge_dll(&env)?;
        let bridge_payload =
            build_snapshot(session, &result_path, Some(script_path), probe.token())?;
        last_exit_code = dotnet_host::invoke_component(
            &env,
            &loader_dll,
            "ScriptPortal.Vegas.NeovegBridge, ScriptPortal.Vegas",
            "RunEntry",
            &bridge_payload,
        )?;
    } else {
        // Sem SDK: faz cópia temporária para não bloquear o `.dll` original em disco (Windows)
        // e invoca diretamente `ScriptPortal.Vegas.NeovegBridge` caso o assembly a exporte.
        let file_name = script_path
            .file_name()
            .unwrap_or_else(|| std::ffi::OsStr::new("script.dll"));
        let shadow_dll = stage.0.join(file_name);
        std::fs::copy(script_path, &shadow_dll).map_err(|e| {
            NeovegError::Io(format!(
                "erro ao preparar cópia temporária de '{}': {e}",
                script_path.display()
            ))
        })?;

        let payload = build_snapshot(session, &result_path, None, probe.token())?;
        let mut type_candidates = Vec::new();
        if let Some(stem) = script_path.file_stem().and_then(|s| s.to_str()) {
            let trimmed = stem.trim();
            if !trimmed.is_empty() && !trimmed.contains(',') {
                type_candidates.push(format!("ScriptPortal.Vegas.NeovegBridge, {trimmed}"));
            }
        }
        let neoveg_default = "ScriptPortal.Vegas.NeovegBridge, NeovegScript".to_string();
        if !type_candidates.contains(&neoveg_default) {
            type_candidates.push(neoveg_default);
        }

        let mut direct_err: Option<NeovegError> = None;
        for cand_type in &type_candidates {
            match dotnet_host::invoke_component(&env, &shadow_dll, cand_type, "RunEntry", &payload)
            {
                Ok(code) => {
                    last_exit_code = code;
                    break;
                }
                Err(e) => {
                    if result_path.is_file() {
                        break;
                    }
                    direct_err = Some(e);
                }
            }
        }

        if !result_path.is_file() {
            let detail = direct_err.map(|e| format!(" ({e})")).unwrap_or_default();
            return Err(NeovegError::Unsupported(format!(
                "assembly '.dll' não expõe ponto de entrada direto 'ScriptPortal.Vegas.NeovegBridge' e o .NET SDK não está disponível para hospedar assemblies externos{detail}"
            )));
        }
    }

    if !result_path.is_file() {
        return Err(NeovegError::InvalidInput(format!(
            "script .NET retornou código {last_exit_code} sem produzir resposta de bridge ScriptPortal.Vegas"
        )));
    }
    let meta = std::fs::metadata(&result_path)
        .map_err(|e| NeovegError::Io(format!("erro ao inspecionar saída do script: {e}")))?;
    if meta.len() > MAX_SCRIPT_OUTPUT_BYTES {
        return Err(NeovegError::InvalidInput(
            "saída do script C# excede o limite de 4 MiB".into(),
        ));
    }
    let res_text = std::fs::read_to_string(&result_path)
        .map_err(|e| NeovegError::Io(format!("erro ao ler saída do script C#: {e}")))?;
    let parsed: ScriptOutputPayload = serde_json::from_str(&res_text)
        .map_err(|e| NeovegError::Json(format!("resposta JSON inválida do script C#: {e}")))?;

    apply_script_output(parsed, probe.take(), session, host, messages_out)
}

#[cfg(test)]
mod sony_vegas_rewrite_tests {
    use super::rewrite_sony_vegas_namespace as rw;

    #[test]
    fn using_and_qualified_names_move_to_script_portal() {
        let src = "using Sony.Vegas;\nclass E { void F(Sony.Vegas.Vegas v) { global::Sony.Vegas.Track t; } }";
        assert_eq!(
            rw(src),
            "using ScriptPortal.Vegas;\nclass E { void F(ScriptPortal.Vegas.Vegas v) { global::ScriptPortal.Vegas.Track t; } }"
        );
    }

    #[test]
    fn strings_comments_and_longer_names_are_left_alone() {
        let src = concat!(
            "// Sony.Vegas in a comment\n",
            "/* Sony.Vegas */ var a = \"Sony.Vegas\"; var b = @\"x \"\"Sony.Vegas\"\" y\";\n",
            "var c = $\"{1} Sony.Vegas\"; char d = '\\''; var e = MySony.Vegas; var f = Sony.VegasTools;\n",
            "var g = Foo.Sony.Vegas;"
        );
        assert_eq!(rw(src), src);
    }

    #[test]
    fn text_without_the_old_namespace_is_returned_untouched_and_odd_input_does_not_panic() {
        assert!(matches!(
            rw("using ScriptPortal.Vegas;"),
            std::borrow::Cow::Borrowed(_)
        ));
        for odd in [
            "\"Sony.Vegas",
            "/* Sony.Vegas",
            "'",
            "@",
            "$@",
            "Sony.Vegas",
            "çSony.Vegas Sony.Vegas",
        ] {
            let _ = rw(odd);
        }
        assert_eq!(rw("Sony.Vegas"), "ScriptPortal.Vegas");
        assert_eq!(
            rw("çSony.Vegas Sony.Vegas"),
            "çSony.Vegas ScriptPortal.Vegas"
        );
    }
}

#[cfg(test)]
mod efeitos_envelopes_tests {
    use super::*;

    fn fx_out(id: u64, unique_id: &str, bypass: bool) -> ScriptFxOut {
        ScriptFxOut {
            id,
            unique_id: unique_id.into(),
            bypass,
            preset: None,
            parameters: None,
            keyframes: None,
            ofx_params: None,
        }
    }

    #[test]
    fn efeitos_mantem_os_existentes_criam_novos_e_recusam_o_resto() {
        let blur = FxInstance::new(FxKind::GaussianBlur);
        let old = vec![blur.clone()];
        // reordenar, ligar bypass e criar um novo
        let out = script_effects(
            &[fx_out(0, "Sepia", false), fx_out(blur.id, "", true)],
            &old,
            true,
            "trilha",
        )
        .expect("válido");
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].kind, FxKind::Sepia);
        assert_eq!(out[1].id, blur.id);
        assert!(!out[1].enabled);
        // id desconhecido, repetido, plug-in inexistente, tipo trocado
        assert!(script_effects(&[fx_out(12345, "", false)], &old, true, "trilha").is_err());
        assert!(script_effects(
            &[fx_out(blur.id, "", false), fx_out(blur.id, "", false)],
            &old,
            true,
            "trilha"
        )
        .is_err());
        assert!(script_effects(&[fx_out(0, "NaoExiste", false)], &[], true, "trilha").is_err());
        assert!(script_effects(&[fx_out(0, "Reverb", false)], &[], true, "trilha").is_err());
        assert!(script_effects(&[fx_out(0, "Sepia", false)], &[], false, "trilha").is_err());
        // OFX/VST3 exigem identificador com prefixo ofx: ou vst3:
        assert!(script_effects(&[fx_out(0, "Ofx", false)], &[], true, "trilha").is_err());
        assert!(script_effects(&[fx_out(0, "Vst3", false)], &[], false, "trilha").is_err());
        // limite
        let muitos: Vec<_> = (0..=MAX_SCRIPT_FX)
            .map(|_| fx_out(0, "Sepia", false))
            .collect();
        assert!(script_effects(&muitos, &[], true, "trilha").is_err());
    }

    #[test]
    fn efeitos_criam_ofx_e_vst3_com_prefixo_e_validam_trilha() {
        // Criar OFX em trilha de vídeo com sucesso
        let ofx_out = ScriptFxOut {
            id: 0,
            unique_id: "ofx:C:/plugins/invert.ofx|com.example.invert".into(),
            bypass: false,
            ..Default::default()
        };
        let out = script_effects(&[ofx_out], &[], true, "trilha").expect("OFX válido");
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].kind, FxKind::Ofx);
        assert_eq!(
            out[0].ofx.as_ref().map(|o| o.plugin_id.as_str()),
            Some("com.example.invert")
        );

        // OFX em trilha de áudio é rejeitado
        let ofx_audio = ScriptFxOut {
            id: 0,
            unique_id: "ofx:C:/plugins/invert.ofx|com.example.invert".into(),
            bypass: false,
            ..Default::default()
        };
        assert!(script_effects(&[ofx_audio], &[], false, "trilha").is_err());

        // Criar VST3 em trilha de áudio com sucesso
        let vst3_out = ScriptFxOut {
            id: 0,
            unique_id: "vst3:C:/plugins/delay.vst3|Class123".into(),
            bypass: false,
            ..Default::default()
        };
        let out = script_effects(&[vst3_out], &[], false, "trilha").expect("VST3 válido");
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].kind, FxKind::Vst3);
        assert_eq!(
            out[0].vst3.as_ref().map(|v| v.class_id.as_str()),
            Some("Class123")
        );

        // VST3 em trilha de vídeo é rejeitado
        let vst3_video = ScriptFxOut {
            id: 0,
            unique_id: "vst3:C:/plugins/delay.vst3|Class123".into(),
            bypass: false,
            ..Default::default()
        };
        assert!(script_effects(&[vst3_video], &[], true, "trilha").is_err());

        // Identificador vazio é rejeitado
        assert!(script_effects(
            &[ScriptFxOut {
                id: 0,
                unique_id: "ofx:".into(),
                ..Default::default()
            }],
            &[],
            true,
            "trilha"
        )
        .is_err());
        assert!(script_effects(
            &[ScriptFxOut {
                id: 0,
                unique_id: "vst3:".into(),
                ..Default::default()
            }],
            &[],
            false,
            "trilha"
        )
        .is_err());
    }

    #[test]
    fn efeitos_aplicam_presets_parametros_e_keyframes() {
        let mut blur = FxInstance::new(FxKind::GaussianBlur);
        blur.params[0].value = 0.9;
        let old = vec![blur.clone()];

        // Preset "Padrão" reseta aos valores default
        let reset_out = ScriptFxOut {
            id: blur.id,
            unique_id: "".into(),
            bypass: false,
            preset: Some("Padrão".into()),
            ..Default::default()
        };
        let out = script_effects(&[reset_out], &old, true, "trilha").expect("preset válido");
        assert_eq!(
            out[0].params[0].value,
            FxKind::GaussianBlur.params()[0].default
        );

        // Modificar parâmetro pelo nome e adicionar keyframes com curvas
        let mod_out = ScriptFxOut {
            ofx_params: None,
            id: blur.id,
            unique_id: "".into(),
            bypass: false,
            preset: None,
            parameters: Some(vec![ScriptFxParamOut {
                name: "Raio horizontal (%)".into(),
                value: 0.75,
            }]),
            keyframes: Some(vec![
                ScriptFxKeyOut {
                    time: 0,
                    preset: None,
                    curve: Some("Linear".into()),
                },
                ScriptFxKeyOut {
                    time: Ticks::from_secs_i64(1).0,
                    preset: None,
                    curve: Some("Fast".into()),
                },
            ]),
        };
        let out = script_effects(&[mod_out], &old, true, "trilha").expect("modificação válida");
        assert_eq!(out[0].params[0].value, 0.75);
        assert_eq!(out[0].params[0].keys.len(), 2);
        assert_eq!(out[0].params[0].curves.len(), 2);
        assert_eq!(out[0].params[0].curves[1], Curve::Fast);

        // Keyframe com tempo negativo é rejeitado
        let neg_kf = ScriptFxOut {
            id: blur.id,
            unique_id: "".into(),
            bypass: false,
            keyframes: Some(vec![ScriptFxKeyOut {
                time: -100,
                preset: None,
                curve: None,
            }]),
            ..Default::default()
        };
        assert!(script_effects(&[neg_kf], &old, true, "trilha").is_err());
    }

    #[test]
    fn envelopes_de_evento_sao_suportados_e_validados() {
        let media = MediaItem {
            id: 1,
            name: "video.mp4".into(),
            source: MediaSource::File {
                path: "C:/video.mp4".into(),
            },
            has_video: true,
            has_audio: true,
            duration: Some(Ticks::from_secs_i64(10)),
            width: 1920,
            height: 1080,
            fps: None,
            info: String::new(),
            proxy_path: None,
        };
        let mut ev = neoveg_engine::model::Event::new(&media, Ticks::ZERO, Ticks::from_secs_i64(5));
        assert!(ev.envelopes.is_empty());

        let env = Envelope::new(EnvKind::Volume);
        ev.envelopes.push(env);
        assert!(ev.envelope(EnvKind::Volume).is_some());
        assert!(ev.envelope(EnvKind::Pan).is_none());

        // ScriptEventSnap serializa envelopes de evento
        let snap = ScriptEventSnap {
            id: ev.id,
            name: ev.name.clone(),
            start: ev.start.0,
            length: ev.length.0,
            mute: ev.mute,
            locked: ev.locked,
            fade_in: ev.fade_in.len.0,
            fade_out: ev.fade_out.len.0,
            takes: vec![],
            active_take: 0,
            effects: vec![],
            envelopes: ev.envelopes.iter().map(env_snap).collect(),
            rate_num: 1,
            rate_den: 1,
            group: 0,
            channels: "None",
            maintain_aspect: true,
            scale_to_fill: true,
            pan_crop: vec![],
        };
        assert_eq!(snap.envelopes.len(), 1);
        assert_eq!(snap.envelopes[0].kind, "Volume");
    }

    fn env_out(kind: &str, pts: &[(i64, f64, &str)]) -> ScriptEnvOut {
        ScriptEnvOut {
            kind: kind.into(),
            points: pts
                .iter()
                .map(|&(x, y, c)| ScriptEnvPointOut {
                    x,
                    y,
                    curve: c.into(),
                })
                .collect(),
        }
    }

    #[test]
    fn envelopes_validam_tipo_pontos_valores_e_curvas() {
        let t2 = Ticks::from_secs_i64(2).0;
        let out = script_envelopes(
            &[env_out("Volume", &[(t2, 9.0, "Smooth"), (0, 0.5, "None")])],
            &[],
            TrackKind::Audio,
        )
        .expect("válido");
        let e = &out[0];
        assert_eq!(e.kind, EnvKind::Volume);
        assert_eq!(e.points[0].t, Ticks::ZERO, "ordenado por tempo");
        assert_eq!(e.points[0].curve, Curve::Hold);
        assert_eq!(e.points[1].v, 4.0, "limitado à faixa do volume");
        assert_eq!(e.points[1].curve, Curve::Smooth);
        // nomes do Neoveg para vídeo
        assert!(script_envelopes(
            &[env_out("Composite", &[(0, 1.0, "Linear")])],
            &[],
            TrackKind::Video
        )
        .is_ok());
        // tipo de outra trilha, tipo que não existe, repetido, vazio
        for (kind, tk) in [
            ("Volume", TrackKind::Video),
            ("Composite", TrackKind::Audio),
            ("BusA", TrackKind::Audio),
            ("Lixo", TrackKind::Audio),
        ] {
            assert!(
                script_envelopes(&[env_out(kind, &[(0, 0.0, "Linear")])], &[], tk).is_err(),
                "{kind}"
            );
        }
        assert!(script_envelopes(
            &[
                env_out("Pan", &[(0, 0.0, "Linear")]),
                env_out("Pan", &[(0, 0.0, "Linear")])
            ],
            &[],
            TrackKind::Audio
        )
        .is_err());
        assert!(script_envelopes(&[env_out("Pan", &[])], &[], TrackKind::Audio).is_err());
        // valores e tempos hostis
        for pts in [
            [(0, f64::NAN, "Linear")],
            [(0, f64::INFINITY, "Linear")],
            [(-1, 0.0, "Linear")],
            [(0, 0.0, "Invalid")],
        ] {
            assert!(
                script_envelopes(&[env_out("Pan", &pts)], &[], TrackKind::Audio).is_err(),
                "{pts:?}"
            );
        }
    }

    #[test]
    fn nomes_da_api_vao_e_voltam() {
        for c in [
            Curve::Linear,
            Curve::Fast,
            Curve::Slow,
            Curve::Smooth,
            Curve::Sharp,
            Curve::Hold,
        ] {
            assert_eq!(curve_from_name(curve_name(c)).ok(), Some(c));
        }
        let e = Envelope::new(EnvKind::Opacity);
        let s = env_snap(&e);
        assert_eq!(s.kind, "Composite");
        assert_eq!(s.points.len(), 1);
    }
}

#[cfg(test)]
mod csc_rsp_tests {
    use super::*;

    #[test]
    fn rsp_path_protege_espacos_e_recusa_caracteres_hostis() {
        assert_eq!(
            rsp_path(Path::new("C:/Program Files/dotnet/csc.dll")).ok(),
            Some("\"C:/Program Files/dotnet/csc.dll\"".to_string())
        );
        for bad in ["a\"b.cs", "a\nb.cs", "a\rb.cs", "a\0b.cs"] {
            assert!(
                rsp_path(Path::new(bad)).is_err(),
                "caminho hostil '{bad:?}' deve ser recusado"
            );
        }
    }

    fn grava_wav_pcm16(path: &Path, ms: u32, amp: i16) {
        let n = 48 * ms;
        let data = n * 2;
        let mut b = Vec::with_capacity(44 + data as usize);
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes()); // PCM
        b.extend_from_slice(&1u16.to_le_bytes()); // mono
        b.extend_from_slice(&48_000u32.to_le_bytes());
        b.extend_from_slice(&96_000u32.to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data.to_le_bytes());
        for i in 0..n {
            let phase = (i as f64) * 440.0 * std::f64::consts::TAU / 48_000.0;
            let s = (phase.sin() * f64::from(amp)).round() as i16;
            b.extend_from_slice(&s.to_le_bytes());
        }
        std::fs::write(path, b).expect("grava wav de teste");
    }

    fn wav_pico_pcm16(path: &Path) -> i32 {
        let bytes = std::fs::read(path).expect("lê wav");
        assert!(bytes.len() >= 44 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE");
        let mut pos = 12usize;
        while pos + 8 <= bytes.len() {
            let tag = &bytes[pos..pos + 4];
            let len = u32::from_le_bytes([
                bytes[pos + 4],
                bytes[pos + 5],
                bytes[pos + 6],
                bytes[pos + 7],
            ]) as usize;
            let start = pos + 8;
            let end = start.saturating_add(len).min(bytes.len());
            if tag == b"data" {
                return bytes[start..end]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&c| i32::from(i16::from_le_bytes(c)).abs())
                    .max()
                    .unwrap_or(0);
            }
            pos = end + (len & 1);
        }
        0
    }

    /// Regressão: antes, `Vegas.Render` ignorava mudanças de `Mute`/`Solo`
    /// feitas durante o script. Mutar a trilha no pedido precisa silenciar o
    /// WAV renderizado, e índices hostis ou listas gigantes nunca causam pânico.
    #[test]
    fn render_for_script_aplica_mute_e_solo_das_trilhas() {
        use neoveg_engine::model::{Event, Project, Track, TrackKind};
        use neoveg_engine::render::RenderFormat;

        let dir =
            std::env::temp_dir().join(format!("neoveg_render_track_states_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let src_wav = dir.join("tom.wav");
        grava_wav_pcm16(&src_wav, 300, 12_000);
        let imp = media::import_file(&src_wav).expect("importa wav");

        let mut p = Project::new_default();
        let mut a1 = Track::new(TrackKind::Audio, "Voz");
        a1.events.push(Event::new(
            &imp.item,
            Ticks::ZERO,
            Ticks::from_millis_i64(250),
        ));
        let a2 = Track::new(TrackKind::Audio, "Vazia");
        p.media.push(imp.item);
        p.tracks = vec![a1, a2];

        let wav_fmt = RenderFormat::ALL
            .iter()
            .position(|f| *f == RenderFormat::Wav)
            .expect("formato WAV");
        let token = 0x5EED_0001_u64 ^ u64::from(std::process::id());
        let _guard = ProbeRun::start(token);
        render_runs().insert(token, Arc::new(p));

        let out_on = dir.join("ativo.wav");
        let req_on = serde_json::json!({
            "output_file": out_on.display().to_string(),
            "start": 0,
            "length": Ticks::from_millis_i64(200).0,
            "format": wav_fmt,
            "track_states": [
                { "orig": 0, "mute": false, "solo": false },
                { "orig": 1, "mute": true, "solo": false },
                { "orig": 999, "mute": true, "solo": false }
            ]
        });
        let rep_on: serde_json::Value =
            serde_json::from_slice(&render_for_script(token, req_on.to_string().as_bytes()))
                .unwrap();
        assert_eq!(rep_on["ok"], true, "{rep_on}");
        assert!(
            wav_pico_pcm16(&out_on) > 1000,
            "trilha ativa precisa ter sinal no WAV"
        );

        let out_muted = dir.join("mudo.wav");
        let req_muted = serde_json::json!({
            "output_file": out_muted.display().to_string(),
            "start": 0,
            "length": Ticks::from_millis_i64(200).0,
            "format": wav_fmt,
            "track_states": [
                { "orig": 0, "mute": true, "solo": false },
                { "orig": 1, "mute": false, "solo": false }
            ]
        });
        let rep_muted: serde_json::Value =
            serde_json::from_slice(&render_for_script(token, req_muted.to_string().as_bytes()))
                .unwrap();
        assert_eq!(rep_muted["ok"], true, "{rep_muted}");
        assert_eq!(
            wav_pico_pcm16(&out_muted),
            0,
            "trilha mutada antes de Render precisa sair em silêncio"
        );

        // Solo na trilha vazia também silencia a trilha 0
        let out_solo = dir.join("solo_vazia.wav");
        let req_solo = serde_json::json!({
            "output_file": out_solo.display().to_string(),
            "start": 0,
            "length": Ticks::from_millis_i64(200).0,
            "format": wav_fmt,
            "track_states": [
                { "orig": 0, "mute": false, "solo": false },
                { "orig": 1, "mute": false, "solo": true }
            ]
        });
        let rep_solo: serde_json::Value =
            serde_json::from_slice(&render_for_script(token, req_solo.to_string().as_bytes()))
                .unwrap();
        assert_eq!(rep_solo["ok"], true, "{rep_solo}");
        assert_eq!(wav_pico_pcm16(&out_solo), 0);

        // Entrada hostil: lista acima de MAX_SCRIPT_ITEMS é recusada sem pânico
        let too_many: Vec<_> = (0..=MAX_SCRIPT_ITEMS)
            .map(|i| serde_json::json!({ "orig": i, "mute": false, "solo": false }))
            .collect();
        let req_bad = serde_json::json!({
            "output_file": dir.join("nao.wav").display().to_string(),
            "start": 0,
            "length": Ticks::from_millis_i64(100).0,
            "format": wav_fmt,
            "track_states": too_many
        });
        let rep_bad: serde_json::Value =
            serde_json::from_slice(&render_for_script(token, req_bad.to_string().as_bytes()))
                .unwrap();
        assert_eq!(rep_bad["ok"], false);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn canais_de_audio_e_pan_crop_validam_entradas_hostis() {
        for mode in [
            AudioChannelMode::Both,
            AudioChannelMode::LeftOnly,
            AudioChannelMode::RightOnly,
            AudioChannelMode::Combine,
            AudioChannelMode::Swap,
            AudioChannelMode::MuteLeft,
            AudioChannelMode::MuteRight,
        ] {
            let name = audio_channel_mode_name(mode);
            assert_eq!(audio_channel_mode_from_name(name).ok(), Some(mode));
        }
        assert!(audio_channel_mode_from_name("Invalido").is_err());

        let valid = vec![
            ScriptPanCropKeySnap {
                t: Ticks::from_secs_i64(2).0,
                cx: 0.4,
                cy: 0.6,
                size: 0.75,
                rot: 15.0,
                ratio: 1.0,
                flip_h: true,
                flip_v: false,
                smoothness: 50.0,
                curve: "Hold".into(),
            },
            ScriptPanCropKeySnap {
                t: 0,
                cx: 0.5,
                cy: 0.5,
                size: 1.0,
                rot: 0.0,
                ratio: 1.0,
                flip_h: false,
                flip_v: false,
                smoothness: 0.0,
                curve: "Linear".into(),
            },
        ];
        let kf = script_pan_crop(&valid).expect("Pan/Crop válido");
        assert_eq!(kf.keys.len(), 2);
        assert_eq!(kf.keys[0].t, Ticks::ZERO, "ordenado por tempo");
        assert_eq!(kf.keys[1].curve, Curve::Hold);
        assert!(kf.keys[1].value.flip_h);
        assert_eq!(pan_crop_snaps(&kf).len(), 2);

        // Entradas hostis recusadas sem pânico (§0.4)
        assert!(script_pan_crop(&[]).is_err());
        let base = ScriptPanCropKeySnap {
            t: 0,
            cx: 0.5,
            cy: 0.5,
            size: 1.0,
            rot: 0.0,
            ratio: 1.0,
            flip_h: false,
            flip_v: false,
            smoothness: 0.0,
            curve: "Smooth".into(),
        };
        for bad in [
            ScriptPanCropKeySnap {
                t: -1,
                ..base.clone()
            },
            ScriptPanCropKeySnap {
                cx: f32::NAN,
                ..base.clone()
            },
            ScriptPanCropKeySnap {
                rot: f32::INFINITY,
                ..base.clone()
            },
            ScriptPanCropKeySnap {
                size: 0.0,
                ..base.clone()
            },
            ScriptPanCropKeySnap {
                ratio: -1.0,
                ..base.clone()
            },
            ScriptPanCropKeySnap {
                curve: "Desconhecida".into(),
                ..base.clone()
            },
        ] {
            assert!(script_pan_crop(&[bad]).is_err());
        }
        let too_many: Vec<_> = (0..=MAX_SCRIPT_PARAM_KEYS).map(|_| base.clone()).collect();
        assert!(script_pan_crop(&too_many).is_err());
    }

    #[test]
    fn media_fx_e_command_markers_validam_mutacoes_e_entradas_hostis() {
        use neoveg_engine::model::{GenSpec, Project};
        let mut p = Project::new_default();
        let m = MediaItem {
            id: neoveg_engine::model::new_id(),
            name: "solido".into(),
            source: MediaSource::Generated(GenSpec::SolidColor {
                color: [0.0, 0.0, 0.0, 1.0],
            }),
            duration: Some(Ticks::from_secs_i64(5)),
            has_video: true,
            has_audio: false,
            width: 160,
            height: 90,
            fps: None,
            info: String::new(),
            proxy_path: None,
        };
        let mid = m.id;
        p.media.push(m);
        p.markers.push(Marker {
            id: neoveg_engine::model::new_id(),
            t: Ticks::from_secs_i64(1),
            label: "Normal".into(),
            kind: MarkerKind::Standard,
            ..Default::default()
        });
        p.markers.push(Marker {
            id: neoveg_engine::model::new_id(),
            t: Ticks::from_secs_i64(2),
            label: "Legenda 1".into(),
            kind: MarkerKind::Command,
            command_type: "CEA608CC1".into(),
            command_arg: "Olá".into(),
        });
        let reg_id = p.markers[0].id;
        let cmd_id = p.markers[1].id;

        let mut session = EditorSession::new(p);
        let mut host = HeadlessHost;
        let mut msgs = Vec::new();

        // 1) Aplica efeito Timecode na mídia e adiciona novo CommandMarker preservando os existentes
        let out = ScriptOutputPayload {
            ok: true,
            protocol: SCRIPT_OUTPUT_PROTOCOL,
            markers: vec![ScriptMarkerOut {
                orig: 0,
                ..Default::default()
            }],
            command_markers: Some(vec![
                ScriptCommandMarkerOut {
                    orig: 1,
                    ..Default::default()
                },
                ScriptCommandMarkerOut {
                    orig: -1,
                    ticks: Some(Ticks::from_secs_i64(4).0),
                    command_type: Some("CEA608CC1".into()),
                    parameter: Some(String::new()),
                    comment: Some(String::new()),
                },
            ]),
            media_effects: vec![ScriptMediaFxOut {
                media_id: mid,
                effects: vec![ScriptFxOut {
                    id: 0,
                    unique_id: "Timecode".into(),
                    ..Default::default()
                }],
            }],
            ..Default::default()
        };
        apply_script_output(out, Vec::new(), &mut session, &mut host, &mut msgs).unwrap();
        assert_eq!(session.project.media_fx(mid).len(), 1);
        assert_eq!(session.project.media_fx(mid)[0].kind, FxKind::Timecode);
        assert_eq!(session.project.markers.len(), 3);
        assert_eq!(session.project.markers[0].id, reg_id);
        assert_eq!(session.project.markers[1].id, cmd_id);
        assert_eq!(session.project.markers[2].kind, MarkerKind::Command);
        assert_eq!(session.project.markers[2].command_type, "CEA608CC1");
        assert!(session.project.markers[2].command_arg.is_empty());

        // 2) Payload sem command_markers (None) preserva marcadores de comando existentes
        let out_keep = ScriptOutputPayload {
            ok: true,
            protocol: SCRIPT_OUTPUT_PROTOCOL,
            markers: vec![ScriptMarkerOut {
                orig: 0,
                label: Some("Renomeado".into()),
                ..Default::default()
            }],
            command_markers: None,
            ..Default::default()
        };
        apply_script_output(out_keep, Vec::new(), &mut session, &mut host, &mut msgs).unwrap();
        assert_eq!(session.project.markers.len(), 3);
        assert_eq!(session.project.markers[0].label, "Renomeado");
        assert_eq!(session.project.markers[1].id, cmd_id);

        // 3) Entradas hostis recusadas atomicamente (§0.4)
        let undo_before = session.undo.len();
        // 3a) Mídia desconhecida em media_effects
        let bad_media = ScriptOutputPayload {
            ok: true,
            protocol: SCRIPT_OUTPUT_PROTOCOL,
            markers: vec![ScriptMarkerOut {
                orig: 0,
                ..Default::default()
            }],
            media_effects: vec![ScriptMediaFxOut {
                media_id: 999_999,
                effects: vec![],
            }],
            ..Default::default()
        };
        assert!(
            apply_script_output(bad_media, Vec::new(), &mut session, &mut host, &mut msgs).is_err()
        );

        // 3b) Índice de CommandMarker passado em Project.Markers
        let bad_cross = ScriptOutputPayload {
            ok: true,
            protocol: SCRIPT_OUTPUT_PROTOCOL,
            markers: vec![ScriptMarkerOut {
                orig: 1,
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(
            apply_script_output(bad_cross, Vec::new(), &mut session, &mut host, &mut msgs).is_err()
        );

        // 3c) Mídia repetida em media_effects
        let bad_dup = ScriptOutputPayload {
            ok: true,
            protocol: SCRIPT_OUTPUT_PROTOCOL,
            markers: vec![ScriptMarkerOut {
                orig: 0,
                ..Default::default()
            }],
            media_effects: vec![
                ScriptMediaFxOut {
                    media_id: mid,
                    effects: vec![],
                },
                ScriptMediaFxOut {
                    media_id: mid,
                    effects: vec![],
                },
            ],
            ..Default::default()
        };
        assert!(
            apply_script_output(bad_dup, Vec::new(), &mut session, &mut host, &mut msgs).is_err()
        );
        assert_eq!(session.undo.len(), undo_before, "falhas não criam Undo");
        assert_eq!(
            session.project.media_fx(mid).len(),
            1,
            "efeito intacto após erro"
        );
    }
}
