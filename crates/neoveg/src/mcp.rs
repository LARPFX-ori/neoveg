//! Servidor MCP (Model Context Protocol) JSON-RPC 2.0 sobre `stdin`/`stdout`
//! com política explícita de permissão por ação (`--mcp`, `--mcp-allow <ação>`).
//!
//! Por segurança (AGENTS.md §0 e §3.3):
//! - Apenas operações de leitura são permitidas por padrão (`list_commands`,
//!   `get_project_info`, `list_tracks`, `list_markers`, `list_media`).
//! - Toda operação com efeito colateral (`open_project`, `save_project`,
//!   `run_command`, `render_project`) é **negada por padrão** e exige
//!   `--mcp-allow <ação>` (ou `--mcp-allow command:<id>` para liberar apenas um
//!   comando específico da Tabela Única de Comandos).
//! - Cada mensagem JSON-RPC tem tamanho máximo limitado (`MAX_MCP_LINE_BYTES`).

use neoveg_common::{Language, TICKS_PER_MS};
use neoveg_engine::commands::{run_command, CommandOutcome, HeadlessHost};
use neoveg_engine::{media, model, prefs, render, session::EditorSession};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Versão do protocolo Model Context Protocol suportada.
pub const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

/// Limite máximo de bytes por linha JSON-RPC recebida (1 MiB, AGENTS.md §0.4).
pub const MAX_MCP_LINE_BYTES: usize = 1024 * 1024;

/// Ações de leitura habilitadas por padrão no servidor MCP.
pub const READ_ONLY_ACTIONS: &[&str] = &[
    "list_commands",
    "get_project_info",
    "list_tracks",
    "list_markers",
    "list_media",
];

/// Política explícita de permissões por ação para o servidor MCP.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct McpPermissions {
    /// Ações mutantes liberadas explicitamente (ex.: `open_project`, `save_project`,
    /// `run_command`, `render_project`).
    pub allowed_actions: BTreeSet<String>,
    /// IDs individuais da Tabela Única liberados via `--mcp-allow command:<id>`.
    pub allowed_commands: BTreeSet<String>,
}

impl McpPermissions {
    /// Constrói a política a partir de tokens passados em `--mcp-allow <spec>`.
    /// Rejeita tokens vazios, longos demais ou contendo byte NUL.
    pub fn from_allow_specs(specs: &[String]) -> Result<Self, String> {
        let mut perms = Self::default();
        for raw in specs {
            for part in raw.split(',') {
                let tok = part.trim();
                if tok.is_empty() {
                    continue;
                }
                if tok.len() > 128 || tok.contains('\0') {
                    return Err(format!("permissão MCP inválida: {tok:?}"));
                }
                if let Some(cmd_id) = tok.strip_prefix("command:") {
                    let cmd_id = cmd_id.trim();
                    if cmd_id.is_empty() {
                        return Err("permissão 'command:' exige um ID de comando".into());
                    }
                    perms.allowed_commands.insert(cmd_id.to_string());
                } else {
                    match tok {
                        "open_project" | "save_project" | "run_command" | "render_project" => {
                            perms.allowed_actions.insert(tok.to_string());
                        }
                        other => {
                            return Err(format!(
                                "ação MCP desconhecida '{other}'; use open_project, save_project, run_command, render_project ou command:<id>"
                            ));
                        }
                    }
                }
            }
        }
        Ok(perms)
    }

    /// Verifica se uma ação genérica (`open_project`, `save_project`, `render_project` ou leitura)
    /// está autorizada.
    pub fn can_perform(&self, action: &str) -> bool {
        READ_ONLY_ACTIONS.contains(&action) || self.allowed_actions.contains(action)
    }

    /// Verifica se o comando `command_id` da Tabela Única está autorizado.
    pub fn can_run_command(&self, command_id: &str) -> bool {
        self.allowed_actions.contains("run_command") || self.allowed_commands.contains(command_id)
    }

    /// Lista resumida de permissões para auditoria no handshake `initialize`.
    pub fn summary_json(&self) -> Value {
        json!({
            "read_only": READ_ONLY_ACTIONS,
            "allowed_actions": self.allowed_actions.iter().collect::<Vec<_>>(),
            "allowed_commands": self.allowed_commands.iter().collect::<Vec<_>>(),
        })
    }
}

/// Estado em memória de uma sessão do servidor MCP.
pub struct McpServer {
    pub session: EditorSession,
    pub project_path: Option<PathBuf>,
    pub permissions: McpPermissions,
    pub lang: Language,
    shortcuts: std::collections::HashMap<String, Option<String>>,
}

impl McpServer {
    pub fn new(
        project: model::Project,
        project_path: Option<PathBuf>,
        permissions: McpPermissions,
        lang: Language,
        shortcuts: std::collections::HashMap<String, Option<String>>,
    ) -> Self {
        Self {
            session: EditorSession::new_in(project, lang),
            project_path,
            permissions,
            lang,
            shortcuts,
        }
    }

    /// Executa o laço JSON-RPC 2.0 lendo linhas de `reader` e escrevendo respostas em `writer`.
    pub fn serve_io<R: BufRead, W: Write>(
        &mut self,
        mut reader: R,
        mut writer: W,
    ) -> std::io::Result<()> {
        let mut buf = Vec::new();
        loop {
            buf.clear();
            let n = read_bounded_line(&mut reader, &mut buf, MAX_MCP_LINE_BYTES)?;
            if n == 0 {
                break;
            }
            if buf.len() > MAX_MCP_LINE_BYTES {
                let err = jsonrpc_error(
                    Value::Null,
                    -32600,
                    format!("mensagem JSON-RPC excede o limite de {MAX_MCP_LINE_BYTES} bytes"),
                );
                writeln!(writer, "{err}")?;
                writer.flush()?;
                continue;
            }
            let Ok(line) = std::str::from_utf8(&buf) else {
                let err = jsonrpc_error(Value::Null, -32700, "UTF-8 inválido na mensagem JSON-RPC");
                writeln!(writer, "{err}")?;
                writer.flush()?;
                continue;
            };
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(reply) = self.handle_raw_line(trimmed) {
                writeln!(writer, "{reply}")?;
                writer.flush()?;
            }
        }
        Ok(())
    }

    /// Processa uma única linha JSON-RPC 2.0 e retorna `Some(resposta)` (ou `None` para notificações).
    pub fn handle_raw_line(&mut self, raw: &str) -> Option<Value> {
        if raw.len() > MAX_MCP_LINE_BYTES {
            return Some(jsonrpc_error(
                Value::Null,
                -32600,
                format!("mensagem JSON-RPC excede o limite de {MAX_MCP_LINE_BYTES} bytes"),
            ));
        }
        if raw.contains('\0') {
            return Some(jsonrpc_error(
                Value::Null,
                -32700,
                "byte NUL não permitido na mensagem JSON-RPC",
            ));
        }
        let parsed: Value = match serde_json::from_str(raw) {
            Ok(v) => v,
            Err(e) => {
                return Some(jsonrpc_error(
                    Value::Null,
                    -32700,
                    format!("JSON inválido: {e}"),
                ));
            }
        };
        self.handle_value(&parsed)
    }

    /// Processa um objeto JSON-RPC 2.0 já analisado.
    pub fn handle_value(&mut self, req: &Value) -> Option<Value> {
        let Some(obj) = req.as_object() else {
            return Some(jsonrpc_error(
                Value::Null,
                -32600,
                "requisição JSON-RPC deve ser um objeto",
            ));
        };
        let id = obj.get("id").cloned();
        let is_notification = id.is_none();
        let reply_id = id.unwrap_or(Value::Null);

        let Some(method) = obj.get("method").and_then(Value::as_str) else {
            if is_notification {
                return None;
            }
            return Some(jsonrpc_error(
                reply_id,
                -32600,
                "campo 'method' ausente ou inválido",
            ));
        };
        let params = obj.get("params").cloned().unwrap_or(Value::Null);

        match method {
            "notifications/initialized" | "notifications/cancelled" => None,
            "initialize" => Some(jsonrpc_ok(
                reply_id,
                json!({
                    "protocolVersion": MCP_PROTOCOL_VERSION,
                    "capabilities": {
                        "tools": {
                            "listChanged": false
                        }
                    },
                    "serverInfo": {
                        "name": "neoveg",
                        "version": env!("CARGO_PKG_VERSION")
                    },
                    "permissions": self.permissions.summary_json(),
                }),
            )),
            "ping" => Some(jsonrpc_ok(reply_id, json!({}))),
            "tools/list" => Some(jsonrpc_ok(
                reply_id,
                json!({ "tools": self.tools_schema() }),
            )),
            "tools/call" => {
                let res = self.handle_tool_call(&params);
                if is_notification {
                    None
                } else {
                    Some(match res {
                        Ok(payload) => jsonrpc_ok(reply_id, payload),
                        Err((code, msg)) => jsonrpc_error(reply_id, code, msg),
                    })
                }
            }
            other => {
                if is_notification {
                    None
                } else {
                    Some(jsonrpc_error(
                        reply_id,
                        -32601,
                        format!("método JSON-RPC não suportado: '{other}'"),
                    ))
                }
            }
        }
    }

    fn tools_schema(&self) -> Value {
        json!([
            {
                "name": "list_commands",
                "description": "Lista comandos registrados na Tabela Única de Comandos do Neoveg (somente leitura).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "filter": { "type": "string", "description": "Substring opcional para filtrar por ID ou rótulo." }
                    }
                }
            },
            {
                "name": "get_project_info",
                "description": "Retorna metadados e resumo do projeto aberto na sessão (somente leitura).",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "list_tracks",
                "description": "Lista as trilhas da timeline e a quantidade de eventos em cada uma (somente leitura).",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "list_markers",
                "description": "Lista marcadores e regiões da timeline (somente leitura).",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "list_media",
                "description": "Lista itens de mídia do projeto atual (somente leitura).",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "open_project",
                "description": "Carrega um arquivo .neoveg na sessão (requer --mcp-allow open_project).",
                "inputSchema": {
                    "type": "object",
                    "required": ["path"],
                    "properties": {
                        "path": { "type": "string" }
                    }
                }
            },
            {
                "name": "save_project",
                "description": "Salva o projeto atual da sessão em disco (requer --mcp-allow save_project).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Caminho de destino (opcional se um projeto já foi aberto)." }
                    }
                }
            },
            {
                "name": "run_command",
                "description": "Executa um comando da Tabela Única de Comandos (requer --mcp-allow run_command ou --mcp-allow command:<id>).",
                "inputSchema": {
                    "type": "object",
                    "required": ["id"],
                    "properties": {
                        "id": { "type": "string", "description": "ID canônico do comando (ex.: insert.marker)." }
                    }
                }
            },
            {
                "name": "render_project",
                "description": "Renderiza o projeto atual para o arquivo de saída informado (requer --mcp-allow render_project).",
                "inputSchema": {
                    "type": "object",
                    "required": ["output_path"],
                    "properties": {
                        "output_path": { "type": "string" }
                    }
                }
            }
        ])
    }

    fn handle_tool_call(&mut self, params: &Value) -> Result<Value, (i32, String)> {
        let Some(obj) = params.as_object() else {
            return Err((-32602, "params de tools/call deve ser um objeto".into()));
        };
        let Some(name) = obj.get("name").and_then(Value::as_str) else {
            return Err((-32602, "campo 'name' obrigatório em tools/call".into()));
        };
        let args = obj
            .get("arguments")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();

        match name {
            "list_commands" => {
                let filter = args
                    .get("filter")
                    .and_then(Value::as_str)
                    .map(str::to_lowercase);
                let mut rows = Vec::new();
                for (id, menu, label, sc) in
                    neoveg_scripting::list_commands_in(&self.shortcuts, self.lang)
                {
                    if let Some(ref flt) = filter {
                        let hay = format!("{id} {menu} {label}").to_lowercase();
                        if !hay.contains(flt) {
                            continue;
                        }
                    }
                    rows.push(json!({
                        "id": id,
                        "menu": menu,
                        "label": label,
                        "shortcut": sc,
                    }));
                }
                Ok(tool_ok(json!({
                    "count": rows.len(),
                    "language": self.lang.code(),
                    "commands": rows,
                })))
            }
            "get_project_info" => {
                let p = &self.session.project;
                Ok(tool_ok(project_summary_json(
                    p,
                    self.project_path.as_deref(),
                    &[],
                )))
            }
            "list_tracks" => {
                let tracks: Vec<Value> = self
                    .session
                    .project
                    .tracks
                    .iter()
                    .enumerate()
                    .map(|(index, t)| {
                        json!({
                            "index": index,
                            "id": t.id,
                            "name": t.name,
                            "kind": format!("{:?}", t.kind),
                            "mute": t.mute,
                            "solo": t.solo,
                            "locked": t.locked,
                            "events": t.events.len(),
                        })
                    })
                    .collect();
                Ok(tool_ok(json!({ "count": tracks.len(), "tracks": tracks })))
            }
            "list_markers" => {
                let markers: Vec<Value> = self
                    .session
                    .project
                    .markers
                    .iter()
                    .map(|m| {
                        json!({
                            "id": m.id,
                            "time_ms": m.t.0 / TICKS_PER_MS,
                            "label": m.label,
                            "kind": format!("{:?}", m.kind),
                        })
                    })
                    .collect();
                let regions: Vec<Value> = self
                    .session
                    .project
                    .regions
                    .iter()
                    .map(|r| {
                        json!({
                            "id": r.id,
                            "start_ms": r.start.0 / TICKS_PER_MS,
                            "end_ms": r.end.0 / TICKS_PER_MS,
                            "label": r.label,
                        })
                    })
                    .collect();
                Ok(tool_ok(json!({
                    "markers": markers,
                    "regions": regions,
                })))
            }
            "list_media" => {
                let items: Vec<Value> = self
                    .session
                    .project
                    .media
                    .iter()
                    .map(|m| {
                        json!({
                            "id": m.id,
                            "name": m.name,
                            "has_video": m.has_video,
                            "has_audio": m.has_audio,
                            "width": m.width,
                            "height": m.height,
                            "duration_ms": m.duration.map(|d| d.0 / TICKS_PER_MS),
                        })
                    })
                    .collect();
                Ok(tool_ok(json!({ "count": items.len(), "media": items })))
            }
            "open_project" => {
                if !self.permissions.can_perform("open_project") {
                    return Ok(tool_denied("open_project", "--mcp-allow open_project"));
                }
                let Some(path_s) = args.get("path").and_then(Value::as_str) else {
                    return Err((-32602, "argumento 'path' obrigatório".into()));
                };
                if path_s.is_empty() || path_s.contains('\0') {
                    return Ok(tool_err("caminho de projeto inválido"));
                }
                let pbuf = PathBuf::from(path_s);
                match model::Project::load_file(&pbuf) {
                    Ok((proj, fixes)) => {
                        let summary = project_summary_json(&proj, Some(&pbuf), &fixes);
                        self.session = EditorSession::new_in(proj, self.lang);
                        self.project_path = Some(pbuf);
                        Ok(tool_ok(summary))
                    }
                    Err(e) => Ok(tool_err(&e)),
                }
            }
            "save_project" => {
                if !self.permissions.can_perform("save_project") {
                    return Ok(tool_denied("save_project", "--mcp-allow save_project"));
                }
                let target = match args.get("path").and_then(Value::as_str) {
                    Some(s) if !s.trim().is_empty() && !s.contains('\0') => PathBuf::from(s),
                    Some(_) => return Ok(tool_err("caminho de destino inválido")),
                    None => match &self.project_path {
                        Some(p) => p.clone(),
                        None => {
                            return Ok(tool_err(
                                "nenhum projeto aberto; informe o argumento 'path'",
                            ));
                        }
                    },
                };
                match self.session.project.save_file(&target) {
                    Ok(()) => {
                        self.project_path = Some(target.clone());
                        Ok(tool_ok(json!({
                            "saved": true,
                            "path": target.display().to_string(),
                        })))
                    }
                    Err(e) => Ok(tool_err(&e)),
                }
            }
            "run_command" => {
                let Some(cmd_id) = args.get("id").and_then(Value::as_str) else {
                    return Err((-32602, "argumento 'id' obrigatório".into()));
                };
                if cmd_id.is_empty() || cmd_id.contains('\0') {
                    return Ok(tool_err("ID de comando inválido"));
                }
                if !self.permissions.can_run_command(cmd_id) {
                    return Ok(tool_denied(
                        &format!("run_command({cmd_id})"),
                        &format!("--mcp-allow command:{cmd_id} ou --mcp-allow run_command"),
                    ));
                }
                let mut host = HeadlessHost;
                match run_command(cmd_id, &mut self.session, &mut host) {
                    Ok(outcome) => {
                        let kind = match outcome {
                            CommandOutcome::Executed => "executed",
                            CommandOutcome::UiDispatched(_) => "ui_dispatched",
                        };
                        Ok(tool_ok(json!({
                            "command": cmd_id,
                            "outcome": kind,
                            "tracks": self.session.project.tracks.len(),
                            "markers": self.session.project.markers.len(),
                            "regions": self.session.project.regions.len(),
                        })))
                    }
                    Err(e) => Ok(tool_err(&e)),
                }
            }
            "render_project" => {
                if !self.permissions.can_perform("render_project") {
                    return Ok(tool_denied("render_project", "--mcp-allow render_project"));
                }
                let Some(out_s) = args.get("output_path").and_then(Value::as_str) else {
                    return Err((-32602, "argumento 'output_path' obrigatório".into()));
                };
                if out_s.is_empty() || out_s.contains('\0') {
                    return Ok(tool_err("caminho de saída inválido"));
                }
                let out_path = PathBuf::from(out_s);
                let p = &self.session.project;
                let cache = Arc::new(media::MediaCache::default());
                for m in &p.media {
                    let mut mc = m.clone();
                    if let Ok(imp) = media::load_entry(&mut mc) {
                        cache.insert(mc.id, imp.entry);
                    }
                }
                let fmt = render::RenderFormat::from_path(&out_path);
                let settings = render::RenderSettings {
                    format: fmt,
                    path: out_path.clone(),
                    width: p.settings.width,
                    height: p.settings.height,
                    start: model::Ticks::ZERO,
                    end: p.duration(),
                    ..render::RenderSettings::default()
                };
                let prog = render::RenderProgress::default();
                match render::run(p, &cache, &settings, &prog) {
                    Ok(()) => Ok(tool_ok(json!({
                        "rendered": true,
                        "output_path": out_path.display().to_string(),
                    }))),
                    Err(e) => Ok(tool_err(&e.to_string())),
                }
            }
            other => Err((-32602, format!("ferramenta MCP desconhecida: '{other}'"))),
        }
    }
}

/// Constrói o resumo JSON padronizado de um projeto (reutilizado por `--inspect --json` e MCP).
pub fn project_summary_json(p: &model::Project, path: Option<&Path>, fixes: &[String]) -> Value {
    let event_count: usize = p.tracks.iter().map(|t| t.events.len()).sum();
    json!({
        "ok": true,
        "path": path.map(|x| x.display().to_string()),
        "width": p.settings.width,
        "height": p.settings.height,
        "fps": {
            "num": p.settings.fps.num,
            "den": p.settings.fps.den,
            "value": p.settings.fps.as_f64(),
        },
        "sample_rate": p.settings.sample_rate,
        "duration_ms": p.duration().0 / TICKS_PER_MS,
        "tracks": p.tracks.len(),
        "events": event_count,
        "media": p.media.len(),
        "markers": p.markers.len(),
        "regions": p.regions.len(),
        "audio_buses": p.audio_buses.len(),
        "fixes": fixes,
    })
}

/// Ponto de entrada para executar o servidor MCP sobre `stdin`/`stdout`.
pub fn run_mcp_stdio(
    initial_project: Option<&Path>,
    allow_specs: &[String],
    lang: Language,
    boot_prefs: &prefs::Preferences,
) -> Result<(), String> {
    let permissions = McpPermissions::from_allow_specs(allow_specs)?;
    let (project, project_path) = match initial_project {
        Some(p) => {
            let (proj, _) = model::Project::load_file(p)?;
            (proj, Some(p.to_path_buf()))
        }
        None => (model::Project::new_default(), None),
    };
    let mut server = McpServer::new(
        project,
        project_path,
        permissions,
        lang,
        boot_prefs.shortcuts.clone(),
    );
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    server
        .serve_io(stdin.lock(), stdout.lock())
        .map_err(|e| format!("erro de E/S no servidor MCP: {e}"))
}

fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    limit: usize,
) -> std::io::Result<usize> {
    let mut total = 0usize;
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            return Ok(total);
        }
        if let Some(pos) = available.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            let room = limit.saturating_add(1).saturating_sub(buf.len());
            if room > 0 {
                let copy_n = take.min(room);
                buf.extend_from_slice(&available[..copy_n]);
            }
            reader.consume(take);
            total = total.saturating_add(take);
            return Ok(total);
        }
        let len = available.len();
        let room = limit.saturating_add(1).saturating_sub(buf.len());
        if room > 0 {
            let copy_n = len.min(room);
            buf.extend_from_slice(&available[..copy_n]);
        }
        reader.consume(len);
        total = total.saturating_add(len);
    }
}

fn jsonrpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

fn jsonrpc_error(id: Value, code: i32, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message.into(),
        }
    })
}

fn tool_ok(payload: Value) -> Value {
    let text = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".into());
    json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": payload,
        "isError": false,
    })
}

fn tool_err(message: &str) -> Value {
    let payload = json!({ "ok": false, "error": message });
    let text = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".into());
    json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": payload,
        "isError": true,
    })
}

fn tool_denied(action: &str, hint: &str) -> Value {
    let msg =
        format!("permissão negada para a ação '{action}'; habilite explicitamente com {hint}");
    let payload = json!({
        "ok": false,
        "error": msg,
        "code": "PERMISSION_DENIED",
        "action": action,
    });
    let text = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".into());
    json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": payload,
        "isError": true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn test_server(allow: &[&str]) -> McpServer {
        let specs: Vec<String> = allow.iter().map(|s| (*s).to_string()).collect();
        let perms = McpPermissions::from_allow_specs(&specs).expect("permissões válidas");
        McpServer::new(
            model::Project::new_default(),
            None,
            perms,
            Language::PtBr,
            Default::default(),
        )
    }

    #[test]
    fn mcp_handshake_leitura_e_negacao_por_padrao() {
        let mut srv = test_server(&[]);

        // initialize
        let init = srv
            .handle_raw_line(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#)
            .expect("resposta initialize");
        assert_eq!(init["result"]["protocolVersion"], MCP_PROTOCOL_VERSION);
        assert_eq!(init["result"]["serverInfo"]["name"], "neoveg");

        // notificação não gera resposta
        assert!(srv
            .handle_raw_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
            .is_none());

        // tools/list lista todas as 9 ferramentas
        let list = srv
            .handle_raw_line(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#)
            .expect("resposta tools/list");
        assert_eq!(list["result"]["tools"].as_array().map(Vec::len), Some(9));

        // leitura funciona por padrão
        let info = srv
            .handle_raw_line(
                r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"get_project_info","arguments":{}}}"#,
            )
            .expect("resposta get_project_info");
        assert_eq!(info["result"]["isError"], false);
        assert_eq!(info["result"]["structuredContent"]["ok"], true);

        // mutação é negada por padrão e não altera o projeto
        let before_markers = srv.session.project.markers.len();
        let denied = srv
            .handle_raw_line(
                r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"run_command","arguments":{"id":"insert.marker"}}}"#,
            )
            .expect("resposta run_command");
        assert_eq!(denied["result"]["isError"], true);
        assert_eq!(
            denied["result"]["structuredContent"]["code"],
            "PERMISSION_DENIED"
        );
        assert_eq!(srv.session.project.markers.len(), before_markers);
    }

    #[test]
    fn mcp_permissao_granular_por_comando_e_escrita_controlada() {
        let mut srv = test_server(&["command:insert.marker"]);
        let before = srv.session.project.markers.len();

        // Comando permitido executa pela Tabela Única
        let ok = srv
            .handle_raw_line(
                r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"run_command","arguments":{"id":"insert.marker"}}}"#,
            )
            .expect("resposta insert.marker");
        assert_eq!(ok["result"]["isError"], false);
        assert_eq!(srv.session.project.markers.len(), before + 1);

        // Outro comando continua bloqueado
        let blocked = srv
            .handle_raw_line(
                r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"run_command","arguments":{"id":"insert.video_track"}}}"#,
            )
            .expect("resposta insert.video_track");
        assert_eq!(blocked["result"]["isError"], true);
        assert_eq!(
            blocked["result"]["structuredContent"]["code"],
            "PERMISSION_DENIED"
        );

        // save_project também continua bloqueado
        let save_blocked = srv
            .handle_raw_line(
                r#"{"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"save_project","arguments":{"path":"x.neoveg"}}}"#,
            )
            .expect("resposta save_project");
        assert_eq!(save_blocked["result"]["isError"], true);
    }

    #[test]
    fn mcp_entradas_hostis_e_stdio_nunca_entram_em_panico() {
        assert!(McpPermissions::from_allow_specs(&["acao_invalida".into()]).is_err());
        assert!(McpPermissions::from_allow_specs(&["command:".into()]).is_err());
        assert!(McpPermissions::from_allow_specs(&["run_command\0".into()]).is_err());

        let mut srv = test_server(&[]);
        let input = concat!(
            "{json quebrado\n",
            "123\n",
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"desconhecido\"}\n"
        );
        let mut out = Vec::new();
        srv.serve_io(Cursor::new(input.as_bytes()), &mut out)
            .expect("serve_io");
        let lines: Vec<Value> = String::from_utf8(out)
            .expect("utf8")
            .lines()
            .map(|l| serde_json::from_str(l).expect("json válido"))
            .collect();
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0]["error"]["code"], -32700);
        assert_eq!(lines[1]["error"]["code"], -32600);
        assert_eq!(lines[2]["id"], 1);
        assert_eq!(lines[3]["error"]["code"], -32601);
    }
}
