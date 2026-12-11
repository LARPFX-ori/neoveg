//! Neoveg - editor de vídeo não-linear em Rust puro com semântica VEGAS Pro.
//!
//! Uso na linha de comando:
//!   neoveg [--open] [projeto.neoveg | mídia]  abre a interface gráfica
//!   neoveg --render projeto.neoveg saida.ext  renderiza sem interface (MP4, MOV, 3GP, WMV, AVI, GIF, Y4M, sequências PNG/JPG/TIF/TGA/BMP/WebP/DPX/EXR/PNM/QOI ou áudio WAV/BWF/RF64/W64/AIFF/AU/CAF/QOA/M4A/WMA/MP3)
//!   neoveg --run-script script.cs             tenta executar um script C# (.NET Host)
//!   neoveg --command <id> [projeto [saida]]   executa comando da Tabela Única headless
//!   neoveg --list-commands [--json]           lista todos os comandos e atalhos
//!   neoveg --inspect projeto.neoveg [--json]  inspeciona metadados e resumo do projeto
//!   neoveg --mcp [--mcp-project p] [--mcp-allow ação]...  servidor MCP JSON-RPC 2.0 sobre stdio

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod mcp;

use neoveg_common::{set_active_language, tr, tr_args, Language};
use neoveg_engine::{media, model, prefs, recovery, render, util};
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;

/// `println!` que não entra em pânico quando o stdout é um pipe fechado
/// (`neoveg --list-commands | head`, issue #222).
macro_rules! out {
    ($($arg:tt)*) => {
        stdout_line(format_args!($($arg)*))
    };
}

/// Escreve uma linha no stdout. Pipe fechado pelo leitor não é erro: o
/// processo encerra com código 0, como as ferramentas de linha de comando
/// fazem. Outra falha de escrita (ex.: disco cheio num redirecionamento)
/// encerra com código 1 e avisa no stderr.
fn stdout_line(args: std::fmt::Arguments<'_>) {
    use std::io::Write;
    let mut stdout = std::io::stdout().lock();
    let res = writeln!(stdout, "{args}").and_then(|()| stdout.flush());
    match res {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => std::process::exit(0),
        Err(e) => {
            let _ = writeln!(
                std::io::stderr(),
                "Neoveg: falha ao escrever no stdout: {e}"
            );
            std::process::exit(1);
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Cli {
    Help,
    ListCommands,
    Inspect(PathBuf),
    Mcp {
        proj: Option<PathBuf>,
        allow: Vec<String>,
    },
    Gui(Option<PathBuf>),
    Render {
        proj: PathBuf,
        out: PathBuf,
        /// Modo da taxa de vídeo (`constante:KBPS`, `variavel:MEDIA:MAX`, `qualidade:N`).
        rate: Option<String>,
    },
    Encode {
        src: PathBuf,
        out: PathBuf,
        preset_id: Option<String>,
    },
    RunScript(PathBuf),
    RunCommand {
        id: String,
        proj: Option<PathBuf>,
        out: Option<PathBuf>,
    },
    ProbeIntegrations,
    CrashDialog(PathBuf),
}

/// `--nologo` (ou `/NOLOGO`, como no VEGAS Pro): abre a interface sem a tela
/// de abertura, sem mudar a preferência.
fn is_nologo(arg: &str) -> bool {
    arg.eq_ignore_ascii_case("--nologo") || arg.eq_ignore_ascii_case("/nologo")
}

/// Linha extra da ajuda: o modo da taxa de vídeo no `--render`, saída `--json` e servidor `--mcp`.
const HELP_RENDER_RATE: &str = "  neoveg --render projeto.neoveg saida.mp4 <taxa>  taxa de vídeo: constante:KBPS, variavel:MEDIA:MAX (kbps) ou qualidade:1-100";
const HELP_AUTOMATION: &str = "  neoveg [--json] --inspect projeto.neoveg         inspeciona resumo do projeto (texto ou JSON)\n  neoveg --mcp [--mcp-project p] [--mcp-allow a]   servidor MCP JSON-RPC sobre stdio (somente leitura por padrão)";

fn help_text(lang: Language) -> String {
    format!(
        "{}\n{}\n{}",
        tr(lang, HELP),
        tr(lang, HELP_RENDER_RATE),
        HELP_AUTOMATION
    )
}

/// Modo, taxa média (kbps), taxa máxima (kbps) e qualidade de `constante:KBPS`,
/// `variavel:MEDIA:MAX` ou `qualidade:N` (aceita também os nomes em inglês).
fn parse_rate_spec(spec: &str) -> Result<(render::RateControl, u32, u32, u8), String> {
    let parts: Vec<&str> = spec.split(':').map(str::trim).collect();
    let num = |s: &str| s.parse::<u32>().ok().filter(|v| *v > 0);
    match parts.as_slice() {
        [m, k] if matches!(*m, "constante" | "constant" | "cbr") => {
            let k = num(k).ok_or("taxa constante inválida")?;
            Ok((render::RateControl::Constant, k.clamp(300, 200_000), 0, 0))
        }
        [m, a, x] if matches!(*m, "variavel" | "variable" | "vbr") => {
            let a = num(a).ok_or("taxa média inválida")?.clamp(300, 200_000);
            let x = num(x).ok_or("taxa máxima inválida")?.clamp(a, 400_000);
            Ok((render::RateControl::Variable, a, x, 0))
        }
        [m, q] if matches!(*m, "qualidade" | "quality") => {
            let q = num(q).ok_or("qualidade inválida")?.clamp(1, 100);
            Ok((render::RateControl::Quality, 4_000, 0, q as u8))
        }
        _ => Err(format!(
            "taxa desconhecida '{spec}'; use constante:KBPS, variavel:MEDIA:MAX ou qualidade:N"
        )),
    }
}

#[allow(dead_code)]
fn parse_args(args: &[String]) -> Result<Cli, String> {
    parse_args_in(args, Language::PtBr).map(|(_, cli)| cli)
}

#[allow(dead_code)]
fn parse_args_in(args: &[String], fallback: Language) -> Result<(Option<Language>, Cli), String> {
    parse_args_full(args, fallback).map(|(lang, _, cli)| (lang, cli))
}

fn parse_args_full(
    args: &[String],
    fallback: Language,
) -> Result<(Option<Language>, bool, Cli), String> {
    let raw: Vec<&str> = args.iter().skip(1).map(String::as_str).collect();
    if raw.len() > 32 {
        return Err(tr(fallback, "argumentos demais na linha de comando").into());
    }
    let mut lang_override: Option<Language> = None;
    let mut json_output = false;
    let mut mcp_mode = false;
    let mut mcp_project: Option<PathBuf> = None;
    let mut mcp_allow: Vec<String> = Vec::new();
    let mut filtered: Vec<&str> = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        let arg = raw[i];
        if is_nologo(arg) {
            i += 1;
            continue;
        }
        if arg == "--json" {
            json_output = true;
            i += 1;
            continue;
        }
        if arg == "--mcp" {
            mcp_mode = true;
            i += 1;
            continue;
        }
        if arg == "--mcp-project" {
            let Some(&p) = raw.get(i + 1) else {
                let l = lang_override.unwrap_or(fallback);
                return Err(tr_args(
                    l,
                    "uso inválido: {msg}\n{help}",
                    &[("msg", &"--mcp-project"), ("help", &help_text(l))],
                ));
            };
            mcp_project = Some(PathBuf::from(p));
            i += 2;
            continue;
        }
        if let Some(p) = arg.strip_prefix("--mcp-project=") {
            if p.is_empty() {
                let l = lang_override.unwrap_or(fallback);
                return Err(tr_args(
                    l,
                    "uso inválido: {msg}\n{help}",
                    &[("msg", &"--mcp-project"), ("help", &help_text(l))],
                ));
            }
            mcp_project = Some(PathBuf::from(p));
            i += 1;
            continue;
        }
        if arg == "--mcp-allow" {
            let Some(&spec) = raw.get(i + 1) else {
                let l = lang_override.unwrap_or(fallback);
                return Err(tr_args(
                    l,
                    "uso inválido: {msg}\n{help}",
                    &[("msg", &"--mcp-allow"), ("help", &help_text(l))],
                ));
            };
            mcp_allow.push(spec.to_string());
            i += 2;
            continue;
        }
        if let Some(spec) = arg.strip_prefix("--mcp-allow=") {
            mcp_allow.push(spec.to_string());
            i += 1;
            continue;
        }
        if arg == "--lang" {
            let Some(&code) = raw.get(i + 1) else {
                let l = lang_override.unwrap_or(fallback);
                return Err(tr_args(
                    l,
                    "uso inválido: {msg}\n{help}",
                    &[("msg", &"--lang"), ("help", &help_text(l))],
                ));
            };
            let Some(parsed) = Language::from_code(code) else {
                let l = lang_override.unwrap_or(fallback);
                return Err(tr_args(
                    l,
                    "idioma desconhecido '{code}'; use: pt-BR, en, es, fr, de, ja",
                    &[("code", &code)],
                ));
            };
            lang_override = Some(parsed);
            i += 2;
            continue;
        }
        if let Some(code) = arg.strip_prefix("--lang=") {
            let Some(parsed) = Language::from_code(code) else {
                let l = lang_override.unwrap_or(fallback);
                return Err(tr_args(
                    l,
                    "idioma desconhecido '{code}'; use: pt-BR, en, es, fr, de, ja",
                    &[("code", &code)],
                ));
            };
            lang_override = Some(parsed);
            i += 1;
            continue;
        }
        filtered.push(arg);
        i += 1;
    }

    let err_lang = lang_override.unwrap_or(fallback);
    if mcp_mode {
        if !filtered.is_empty() {
            let joined = filtered.join(" ");
            return Err(tr_args(
                err_lang,
                "uso inválido: {msg}\n{help}",
                &[("msg", &joined), ("help", &help_text(err_lang))],
            ));
        }
        return Ok((
            lang_override,
            true,
            Cli::Mcp {
                proj: mcp_project,
                allow: mcp_allow,
            },
        ));
    }
    if mcp_project.is_some() || !mcp_allow.is_empty() {
        return Err(tr_args(
            err_lang,
            "uso inválido: {msg}\n{help}",
            &[
                ("msg", &"--mcp-allow/--mcp-project exigem --mcp"),
                ("help", &help_text(err_lang)),
            ],
        ));
    }
    if filtered.len() > 8 {
        return Err(tr(err_lang, "argumentos demais na linha de comando").into());
    }
    let cmd = match filtered.as_slice() {
        [] => Cli::Gui(None),
        ["-h"] | ["--help"] | ["/?"] => Cli::Help,
        ["--list-commands"] => Cli::ListCommands,
        ["--inspect", p] => Cli::Inspect(PathBuf::from(p)),
        ["--probe-integrations"] => Cli::ProbeIntegrations,
        ["--crash-dialog", p] => Cli::CrashDialog(PathBuf::from(p)),
        ["--open", p] | [p] if !p.starts_with('-') => Cli::Gui(Some(PathBuf::from(p))),
        ["--render", proj, out] => Cli::Render {
            proj: PathBuf::from(proj),
            out: PathBuf::from(out),
            rate: None,
        },
        ["--render", proj, out, rate] => Cli::Render {
            proj: PathBuf::from(proj),
            out: PathBuf::from(out),
            rate: Some((*rate).to_string()),
        },
        ["--encode", src, out] => Cli::Encode {
            src: PathBuf::from(src),
            out: PathBuf::from(out),
            preset_id: None,
        },
        ["--encode", src, out, preset] => Cli::Encode {
            src: PathBuf::from(src),
            out: PathBuf::from(out),
            preset_id: Some((*preset).to_string()),
        },
        ["--run-script", s] => Cli::RunScript(PathBuf::from(s)),
        ["--command", id] => Cli::RunCommand {
            id: (*id).to_string(),
            proj: None,
            out: None,
        },
        ["--command", id, proj] => Cli::RunCommand {
            id: (*id).to_string(),
            proj: Some(PathBuf::from(proj)),
            out: None,
        },
        ["--command", id, proj, out] => Cli::RunCommand {
            id: (*id).to_string(),
            proj: Some(PathBuf::from(proj)),
            out: Some(PathBuf::from(out)),
        },
        _ => {
            let joined = filtered.join(" ");
            return Err(tr_args(
                err_lang,
                "uso inválido: {msg}\n{help}",
                &[("msg", &joined), ("help", &help_text(err_lang))],
            ));
        }
    };
    Ok((lang_override, json_output, cmd))
}

fn format_commands_json(
    shortcuts: &std::collections::HashMap<String, Option<String>>,
    lang: Language,
) -> serde_json::Value {
    let rows: Vec<serde_json::Value> = neoveg_scripting::list_commands_in(shortcuts, lang)
        .into_iter()
        .map(|(id, menu, label, sc)| {
            json!({
                "id": id,
                "menu": menu,
                "label": label,
                "shortcut": sc,
            })
        })
        .collect();
    json!({
        "ok": true,
        "language": lang.code(),
        "count": rows.len(),
        "commands": rows,
    })
}

fn render_cli(
    proj_path: &std::path::Path,
    out_path: &std::path::Path,
    rate: Option<&str>,
    lang: Language,
) -> anyhow::Result<()> {
    // erro de digitação na taxa aparece antes de abrir mídia pesada
    let rate = rate
        .map(parse_rate_spec)
        .transpose()
        .map_err(anyhow::Error::msg)?;
    let (p, fixes) = model::Project::load_file(proj_path).map_err(anyhow::Error::msg)?;
    for f in &fixes {
        util::log_warn(&format!("projeto corrigido ao renderizar: {f}"));
    }
    let media = Arc::new(media::MediaCache::default());
    for m in &p.media {
        let mut m = m.clone();
        if let Ok(imp) = media::load_entry(&mut m) {
            media.insert(m.id, imp.entry);
        }
    }
    let fmt = render::RenderFormat::from_path(out_path);
    let s = render::RenderSettings {
        format: fmt,
        path: out_path.to_path_buf(),
        width: p.settings.width,
        height: p.settings.height,
        start: model::Ticks::ZERO,
        end: p.duration(),
        ..render::RenderSettings::default()
    };
    let s = match rate {
        Some((rc, kbps, max, q)) => render::RenderSettings {
            rate_control: rc,
            video_bitrate_kbps: kbps,
            video_max_bitrate_kbps: max.max(kbps),
            video_quality: if q > 0 { q } else { s.video_quality },
            ..s
        },
        None => s,
    };
    let prog = render::RenderProgress::default();
    render::run(&p, &media, &s, &prog)?;
    let out_disp = out_path.display().to_string();
    eprintln!(
        "{}",
        tr_args(lang, "Renderizado: {path}", &[("path", &out_disp)])
    );
    Ok(())
}

fn encode_cli(
    src_path: &std::path::Path,
    out_path: &std::path::Path,
    preset_id: Option<&str>,
    lang: Language,
) -> anyhow::Result<()> {
    use neoveg_engine::encoder::presets::PresetCatalog;
    use neoveg_engine::encoder::worker::encode_item_sync;
    use neoveg_engine::encoder::{EncoderState, JobStatus};

    let cat = PresetCatalog::default();
    let mut state = EncoderState::default();
    let id = if src_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("neoveg") || e.eq_ignore_ascii_case("nvp"))
        .unwrap_or(false)
    {
        let (p, _) = model::Project::load_file(src_path).map_err(anyhow::Error::msg)?;
        state.add_project_snapshot(
            src_path.display().to_string(),
            Some(src_path.to_path_buf()),
            p,
            None,
            &cat,
        )
    } else {
        state.add_media_file(src_path.to_path_buf(), &cat)?
    };
    if let Some(pid) = preset_id {
        if state.apply_preset_or_group(id, &cat, pid, false) == 0 {
            anyhow::bail!(
                "{}",
                tr_args(
                    lang,
                    "predefinição ou grupo desconhecido: {pid}",
                    &[("pid", &pid)],
                )
            );
        }
    }
    if let Some(item) = state.items.iter_mut().find(|i| i.id == id) {
        for (idx, out) in item.outputs.iter_mut().enumerate() {
            if idx == 0 && preset_id.is_none() {
                let fmt = render::RenderFormat::from_path(out_path);
                out.format = fmt;
                out.output_path = out_path.to_path_buf();
            } else if idx == 0 {
                out.output_path = out_path.to_path_buf();
            } else {
                let dir = out_path
                    .parent()
                    .filter(|d| !d.as_os_str().is_empty())
                    .unwrap_or_else(|| std::path::Path::new("."));
                let stem = out_path
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| "saida".into());
                out.output_path = dir.join(format!("{stem}_{idx}.{}", out.format.ext()));
            }
        }
        let results = encode_item_sync(item, &state.prefs, None);
        for r in &results {
            if !matches!(r.status, JobStatus::Done | JobStatus::DoneWithWarnings) {
                let st = r.status.name_in(lang);
                let msg = r
                    .message
                    .as_deref()
                    .unwrap_or_else(|| tr(lang, "erro desconhecido"));
                anyhow::bail!(
                    "{}",
                    tr_args(
                        lang,
                        "falha no Neoveg Encoder ({status}): {msg}",
                        &[("status", &st), ("msg", &msg)],
                    )
                );
            }
            if let Some(p) = &r.final_output_path {
                let path_s = p.display().to_string();
                eprintln!(
                    "{}",
                    tr_args(lang, "Codificado: {path}", &[("path", &path_s)])
                );
            }
        }
    }
    Ok(())
}

const HELP: &str = "Uso:\n  neoveg [--lang <código>] [--nologo] [--open] [projeto.neoveg | mídia]  abre a interface gráfica\n  neoveg [--lang <código>] --render projeto.neoveg saida.ext  renderiza sem interface\n  neoveg [--lang <código>] --encode entrada saida [predefinicao]  transcodifica via Neoveg Encoder\n  neoveg [--lang <código>] --run-script script.<cs|dll>       executa script C#/.NET (ScriptPortal.Vegas) via netcorehost\n  neoveg [--lang <código>] --command <id> [projeto [saida]]   executa comando da Tabela Única sem interface\n  neoveg [--lang <código>] --list-commands                    lista os comandos e atalhos disponíveis\n  neoveg [--lang <código>] --probe-integrations               lista aplicativos ArtCraft/Blender e portas RPC em JSON";

/// Imprime o resultado de uma sondagem em JSON e devolve o código de saída.
fn print_probe<T: serde::Serialize>(res: Result<T, String>) -> i32 {
    match res.and_then(|list| serde_json::to_string(&list).map_err(|e| e.to_string())) {
        Ok(json) => {
            out!("{json}");
            0
        }
        Err(e) => {
            eprintln!("{e}");
            3
        }
    }
}

/// Modo host de plug-ins (`neoveg --plugin-host probe-ofx <binário>`): roda
/// num subprocesso descartável, carrega o binário de terceiros e responde em
/// JSON no stdout. Fica antes de preferências e logs para não tocar no estado
/// do usuário.
fn plugin_host_mode(args: &[String]) -> Option<i32> {
    use neoveg_engine::plugin_host as ph;
    let rest: Vec<&str> = args.iter().skip(1).map(String::as_str).collect();
    match rest.as_slice() {
        ["--plugin-host", "probe-ofx", bin] => Some(print_probe(ph::probe_ofx_in_process(
            std::path::Path::new(bin),
        ))),
        ["--plugin-host", "serve-ofx", bin, id] => {
            Some(ph::serve_ofx(std::path::Path::new(bin), id))
        }
        ["--plugin-host", "probe-vst3", bin] => Some(print_probe(ph::probe_vst3_in_process(
            std::path::Path::new(bin),
        ))),
        ["--plugin-host", "serve-vst3", bin, class_id, sr] => {
            Some(ph::serve_vst3(std::path::Path::new(bin), class_id, sr))
        }
        ["--plugin-host", "edit-vst3", bin, class_id, sr] => Some(ph::serve_vst3_editor(
            std::path::Path::new(bin),
            class_id,
            sr,
        )),
        ["--plugin-host", ..] => {
            eprintln!("modo de host de plug-ins desconhecido");
            Some(2)
        }
        _ => None,
    }
}

fn main() -> anyhow::Result<()> {
    let raw_args: Vec<String> = std::env::args().collect();
    if let Some(code) = plugin_host_mode(&raw_args) {
        std::process::exit(code);
    }
    recovery::install_panic_hook();
    let boot_prefs = prefs::Preferences::load_or_default();
    media::set_hardware_accel(
        boot_prefs.file_io.hardware_accel_decode,
        boot_prefs.file_io.hardware_accel_encode,
    );
    neoveg_engine::engine::gpu::set_gpu_compositing_enabled(boot_prefs.file_io.gpu_compositing);
    let _ = rayon::ThreadPoolBuilder::new()
        .num_threads(boot_prefs.effective_worker_threads())
        .build_global();
    util::log_info(&format!(
        "Neoveg iniciado (workers={})",
        boot_prefs.effective_worker_threads()
    ));

    let args: Vec<String> = std::env::args().collect();
    let env_lang = std::env::var("NEOVEG_LANG")
        .ok()
        .and_then(|v| Language::from_code(&v));
    let fallback_lang = env_lang.unwrap_or_else(|| boot_prefs.lang());
    let (cli_lang, json_out, cli_cmd) = match parse_args_full(&args, fallback_lang) {
        Ok(parsed) => parsed,
        Err(msg) => {
            if args.iter().skip(1).any(|a| a == "--json") {
                let payload = json!({ "ok": false, "error": msg });
                out!("{payload}");
            } else {
                eprintln!("{msg}");
            }
            std::process::exit(1);
        }
    };
    let explicit_lang = cli_lang.or(env_lang);
    let effective_lang = explicit_lang.unwrap_or_else(|| boot_prefs.lang());
    set_active_language(effective_lang);

    let open = match cli_cmd {
        Cli::Help => {
            if json_out {
                out!(
                    "{}",
                    json!({
                        "ok": true,
                        "language": effective_lang.code(),
                        "help": help_text(effective_lang),
                    })
                );
            } else {
                out!("{}", help_text(effective_lang));
            }
            return Ok(());
        }
        Cli::ListCommands => {
            if json_out {
                out!(
                    "{}",
                    format_commands_json(&boot_prefs.shortcuts, effective_lang)
                );
            } else {
                for (id, menu, label, sc) in
                    neoveg_scripting::list_commands_in(&boot_prefs.shortcuts, effective_lang)
                {
                    out!(
                        "{:<28} {:<36} {} ({})",
                        id,
                        menu,
                        label,
                        sc.unwrap_or_else(|| "-".into())
                    );
                }
            }
            return Ok(());
        }
        Cli::Inspect(proj_path) => match model::Project::load_file(&proj_path) {
            Ok((p, fixes)) => {
                if json_out {
                    out!(
                        "{}",
                        mcp::project_summary_json(&p, Some(&proj_path), &fixes)
                    );
                } else {
                    out!(
                            "{}: {}x{} @ {:.3} fps, {} Hz, trilhas={}, midia={}, marcadores={}, regioes={}",
                            proj_path.display(),
                            p.settings.width,
                            p.settings.height,
                            p.settings.fps.as_f64(),
                            p.settings.sample_rate,
                            p.tracks.len(),
                            p.media.len(),
                            p.markers.len(),
                            p.regions.len()
                        );
                }
                return Ok(());
            }
            Err(e) => {
                if json_out {
                    out!(
                        "{}",
                        json!({ "ok": false, "path": proj_path.display().to_string(), "error": e })
                    );
                } else {
                    eprintln!("Neoveg: {e}");
                }
                std::process::exit(1);
            }
        },
        Cli::Mcp { proj, allow } => {
            if let Err(e) = mcp::run_mcp_stdio(proj.as_deref(), &allow, effective_lang, &boot_prefs)
            {
                eprintln!("Neoveg MCP: {e}");
                std::process::exit(1);
            }
            return Ok(());
        }
        Cli::Render { proj, out, rate } => {
            if let Err(e) = render_cli(&proj, &out, rate.as_deref(), effective_lang) {
                let err_s = format!("{e:#}");
                if json_out {
                    out!(
                        "{}",
                        json!({
                            "ok": false,
                            "project": proj.display().to_string(),
                            "output": out.display().to_string(),
                            "error": err_s,
                        })
                    );
                } else {
                    eprintln!(
                        "{}",
                        tr_args(
                            effective_lang,
                            "erro ao renderizar: {err}",
                            &[("err", &err_s)]
                        )
                    );
                }
                std::process::exit(1);
            }
            if json_out {
                out!(
                    "{}",
                    json!({
                        "ok": true,
                        "project": proj.display().to_string(),
                        "output": out.display().to_string(),
                    })
                );
            }
            return Ok(());
        }
        Cli::Encode {
            src,
            out,
            preset_id,
        } => {
            if let Err(e) = encode_cli(&src, &out, preset_id.as_deref(), effective_lang) {
                let err_s = format!("{e:#}");
                if json_out {
                    out!(
                        "{}",
                        json!({
                            "ok": false,
                            "source": src.display().to_string(),
                            "output": out.display().to_string(),
                            "preset": preset_id,
                            "error": err_s,
                        })
                    );
                } else {
                    eprintln!(
                        "{}",
                        tr_args(
                            effective_lang,
                            "erro no Neoveg Encoder: {err}",
                            &[("err", &err_s)],
                        )
                    );
                }
                std::process::exit(1);
            }
            if json_out {
                out!(
                    "{}",
                    json!({
                        "ok": true,
                        "source": src.display().to_string(),
                        "output": out.display().to_string(),
                        "preset": preset_id,
                    })
                );
            }
            return Ok(());
        }
        Cli::RunScript(s) => {
            let mut ctx = neoveg_scripting::ScriptContext::new_in(
                model::Project::new_default(),
                effective_lang,
            );
            if let Err(e) = neoveg_scripting::run_cs_script(&s, &mut ctx) {
                if json_out {
                    out!(
                        "{}",
                        json!({
                            "ok": false,
                            "script": s.display().to_string(),
                            "error": e.to_string(),
                        })
                    );
                } else {
                    eprintln!("Neoveg: {e}");
                }
                std::process::exit(2);
            }
            if json_out {
                out!(
                    "{}",
                    json!({
                        "ok": true,
                        "script": s.display().to_string(),
                        "messages": ctx.messages,
                        "tracks": ctx.session.project.tracks.len(),
                        "markers": ctx.session.project.markers.len(),
                        "buses": ctx.session.project.audio_buses.len(),
                    })
                );
                return Ok(());
            }
            for msg in &ctx.messages {
                out!("{msg}");
            }
            let path_s = s.display().to_string();
            let trk_n = ctx.session.project.tracks.len().to_string();
            let mrk_n = ctx.session.project.markers.len().to_string();
            let bus_n = ctx.session.project.audio_buses.len().to_string();
            out!(
                "{}",
                tr_args(
                    effective_lang,
                    "Script executado ({path}): trilhas={tracks}, marcadores={markers}, barramentos={buses}",
                    &[
                        ("path", &path_s),
                        ("tracks", &trk_n),
                        ("markers", &mrk_n),
                        ("buses", &bus_n),
                    ]
                )
            );
            return Ok(());
        }
        Cli::RunCommand { id, proj, out } => {
            match neoveg_scripting::run_command_headless_in(
                &id,
                proj.as_deref(),
                out.as_deref(),
                effective_lang,
            ) {
                Ok(msg) => {
                    if json_out {
                        out!(
                            "{}",
                            json!({
                                "ok": true,
                                "command": id,
                                "project": proj.as_ref().map(|p| p.display().to_string()),
                                "output": out.as_ref().map(|p| p.display().to_string()),
                                "message": msg,
                            })
                        );
                    } else {
                        out!("{msg}");
                    }
                    return Ok(());
                }
                Err(e) => {
                    if json_out {
                        out!(
                            "{}",
                            json!({
                                "ok": false,
                                "command": id,
                                "error": e,
                            })
                        );
                    } else {
                        eprintln!("Neoveg: {e}");
                    }
                    std::process::exit(1);
                }
            }
        }
        Cli::ProbeIntegrations => {
            let p = prefs::Preferences::load_or_default();
            let rep = neoveg_engine::integrations::discovery::discover_all(&p.external_apps, true);
            std::process::exit(print_probe(Ok(rep)));
        }
        Cli::CrashDialog(payload_path) => {
            // Mostra a janela de erro em processo separado sem criar marcador
            // de sessão nem acionar novo diálogo de erro em cascata.
            if let Err(e) = neoveg_ui::run_crash_dialog(&payload_path, explicit_lang) {
                eprintln!("Neoveg: falha ao abrir janela de relatório de erro: {e}");
                std::process::exit(1);
            }
            return Ok(());
        }
        Cli::Gui(p) => p,
    };

    // marcador de sessão: só no modo de interface (CLI, scripts e hosts de
    // plug-in não criam); detecta sessões anteriores que não fecharam
    // normalmente e mostra o relatório na janela
    let crash_reports = neoveg_engine::session_marker::begin(env!("CARGO_PKG_VERSION"));
    let no_logo = args.iter().skip(1).any(|a| is_nologo(a));
    let result = neoveg_ui::run_gui_in(open, crash_reports, explicit_lang, no_logo);
    // saída normal da janela (ou erro recuperável antes de abrir); um pânico na
    // thread principal não chega aqui
    neoveg_engine::session_marker::end();
    if let Err(e) = result {
        let msg = match e {
            eframe::Error::AppCreation(inner) => inner.to_string(),
            other => other.to_string(),
        };
        eprintln!("Neoveg: {msg}");
        neoveg_ui::show_startup_error_dialog("Neoveg", &msg);
        std::process::exit(1);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nologo_e_aceito_como_no_vegas_e_nao_atrapalha_o_resto() {
        let a = |s: &[&str]| s.iter().map(|x| (*x).to_string()).collect::<Vec<_>>();
        for flag in ["--nologo", "/NOLOGO", "/nologo", "--NoLogo"] {
            assert!(is_nologo(flag), "{flag}");
            assert_eq!(parse_args(&a(&["neoveg", flag])), Ok(Cli::Gui(None)));
            assert_eq!(
                parse_args(&a(&["neoveg", flag, "x.neoveg"])),
                Ok(Cli::Gui(Some(PathBuf::from("x.neoveg"))))
            );
        }
        assert!(!is_nologo("--logo"));
        assert!(!is_nologo("nologo.neoveg"));
    }

    fn a(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| (*x).to_string()).collect()
    }

    /// Os três modos de taxa do Renderizar como pela linha de comando, com
    /// limites e entrada inválida virando erro (sem pânico).
    #[test]
    fn taxa_do_render_pela_linha_de_comando() {
        use render::RateControl as R;
        assert_eq!(
            parse_rate_spec("constante:8000"),
            Ok((R::Constant, 8000, 0, 0))
        );
        assert_eq!(
            parse_rate_spec("variavel:6000:12000"),
            Ok((R::Variable, 6000, 12000, 0))
        );
        // máxima abaixo da média sobe para a média
        assert_eq!(
            parse_rate_spec("vbr:6000:100"),
            Ok((R::Variable, 6000, 6000, 0))
        );
        assert_eq!(
            parse_rate_spec("quality:250"),
            Ok((R::Quality, 4000, 0, 100))
        );
        for bad in [
            "",
            "qualidade",
            "qualidade:x",
            "constante:0",
            "variavel:5",
            "outra:1",
            ":::",
        ] {
            assert!(parse_rate_spec(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn argumentos_hostis_nao_entram_em_panico() {
        assert_eq!(parse_args(&a(&["neoveg"])), Ok(Cli::Gui(None)));
        assert_eq!(
            parse_args(&a(&["neoveg", "--open", "x.neoveg"])),
            Ok(Cli::Gui(Some(PathBuf::from("x.neoveg"))))
        );
        assert_eq!(
            parse_args(&a(&["neoveg", "--render", "a", "b"])),
            Ok(Cli::Render {
                proj: PathBuf::from("a"),
                out: PathBuf::from("b"),
                rate: None,
            })
        );
        assert_eq!(
            parse_args(&a(&["neoveg", "--render", "a", "b.mp4", "qualidade:60"])),
            Ok(Cli::Render {
                proj: PathBuf::from("a"),
                out: PathBuf::from("b.mp4"),
                rate: Some("qualidade:60".into()),
            })
        );
        assert_eq!(
            parse_args(&a(&["neoveg", "--encode", "in.mp4", "out.avi"])),
            Ok(Cli::Encode {
                src: PathBuf::from("in.mp4"),
                out: PathBuf::from("out.avi"),
                preset_id: None,
            })
        );
        assert_eq!(
            parse_args(&a(&[
                "neoveg",
                "--encode",
                "a.neoveg",
                "b.mp4",
                "sys.web_1080p_hq"
            ])),
            Ok(Cli::Encode {
                src: PathBuf::from("a.neoveg"),
                out: PathBuf::from("b.mp4"),
                preset_id: Some("sys.web_1080p_hq".into()),
            })
        );
        assert_eq!(
            parse_args(&a(&["neoveg", "--run-script", "s.cs"])),
            Ok(Cli::RunScript(PathBuf::from("s.cs")))
        );
        assert_eq!(
            parse_args(&a(&["neoveg", "--command", "insert.marker"])),
            Ok(Cli::RunCommand {
                id: "insert.marker".into(),
                proj: None,
                out: None,
            })
        );
        assert_eq!(
            parse_args(&a(&["neoveg", "--list-commands"])),
            Ok(Cli::ListCommands)
        );
        assert_eq!(
            parse_args(&a(&["neoveg", "--probe-integrations"])),
            Ok(Cli::ProbeIntegrations)
        );
        assert_eq!(
            parse_args(&a(&["neoveg", "--crash-dialog", "logs/ultimo_crash.json"])),
            Ok(Cli::CrashDialog(PathBuf::from("logs/ultimo_crash.json")))
        );
        assert!(parse_args(&a(&["neoveg", "--render"])).is_err());
        assert!(parse_args(&a(&["neoveg", "--xyz", "1", "2", "3", "4"])).is_err());
    }

    #[test]
    fn cli_lang_flag_parses_all_supported_languages_and_rejects_invalid() {
        assert_eq!(
            parse_args_in(&a(&["neoveg", "--lang", "en"]), Language::PtBr),
            Ok((Some(Language::En), Cli::Gui(None)))
        );
        assert_eq!(
            parse_args_in(
                &a(&["neoveg", "--lang=ja", "--list-commands"]),
                Language::PtBr
            ),
            Ok((Some(Language::Ja), Cli::ListCommands))
        );
        assert_eq!(
            parse_args_in(
                &a(&["neoveg", "--lang", "de", "--render", "a.neoveg", "out.avi"]),
                Language::PtBr
            ),
            Ok((
                Some(Language::De),
                Cli::Render {
                    proj: PathBuf::from("a.neoveg"),
                    out: PathBuf::from("out.avi"),
                    rate: None,
                }
            ))
        );
        let bad = parse_args_in(&a(&["neoveg", "--lang", "xx"]), Language::PtBr);
        assert!(bad.is_err());
        let missing = parse_args_in(&a(&["neoveg", "--lang"]), Language::En);
        assert!(missing.is_err());

        for (lang, expected) in [
            (Language::PtBr, "Uso:"),
            (Language::En, "Usage:"),
            (Language::Es, "renderiza sin interfaz"),
            (Language::Fr, "Utilisation :"),
            (Language::De, "Verwendung:"),
            (Language::Ja, "使い方:"),
        ] {
            let h = help_text(lang);
            assert!(
                h.contains(expected),
                "HELP de {lang:?} deveria conter '{expected}', obteve: {h}"
            );
            let cmds = neoveg_scripting::list_commands_in(&Default::default(), lang);
            assert!(!cmds.is_empty());
        }
    }

    #[test]
    fn cli_json_inspect_e_flags_mcp_funcionam_e_rejeitam_uso_invalido() {
        assert_eq!(
            parse_args_full(&a(&["neoveg", "--json", "--list-commands"]), Language::PtBr),
            Ok((None, true, Cli::ListCommands))
        );
        assert_eq!(
            parse_args_full(
                &a(&["neoveg", "--inspect", "demo.neoveg", "--json"]),
                Language::PtBr
            ),
            Ok((None, true, Cli::Inspect(PathBuf::from("demo.neoveg"))))
        );
        assert_eq!(
            parse_args_full(
                &a(&[
                    "neoveg",
                    "--mcp",
                    "--mcp-project",
                    "p.neoveg",
                    "--mcp-allow",
                    "command:insert.marker",
                    "--mcp-allow=save_project",
                ]),
                Language::PtBr
            ),
            Ok((
                None,
                true,
                Cli::Mcp {
                    proj: Some(PathBuf::from("p.neoveg")),
                    allow: vec!["command:insert.marker".into(), "save_project".into()],
                }
            ))
        );
        assert!(parse_args_full(
            &a(&["neoveg", "--mcp-allow", "save_project"]),
            Language::PtBr
        )
        .is_err());
        assert!(
            parse_args_full(&a(&["neoveg", "--mcp", "--list-commands"]), Language::PtBr).is_err()
        );

        let cmds_json = format_commands_json(&Default::default(), Language::En);
        assert_eq!(cmds_json["ok"], true);
        assert_eq!(cmds_json["language"], "en");
        assert!(cmds_json["count"].as_u64().unwrap_or(0) > 10);
    }
}
