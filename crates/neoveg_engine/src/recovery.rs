//! Recuperação automática do projeto principal e das abas de projetos
//! `.neoveg` aninhados abertos em caso de pânico ou queda (AGENTS.md §0.7).

use crate::model::Project;
use crate::util;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

type Snapshot = Arc<Project>;

static LAST_SNAPSHOT: Mutex<Option<Snapshot>> = Mutex::new(None);
static LAST_NESTED_SNAPSHOTS: Mutex<Vec<(PathBuf, Snapshot)>> = Mutex::new(Vec::new());

/// Limite máximo de abas aninhadas salvas na recuperação automática (§0.4).
pub const MAX_NESTED_RECOVERY_TABS: usize = 7;
/// Limite de leitura do arquivo de recuperação de aninhados (64 MiB, §0.4).
const MAX_NESTED_RECOVERY_BYTES: u64 = 64 * 1024 * 1024;
/// Limite de entradas examinadas na pasta `autosave/` (§0.5).
const MAX_RECOVERY_SCAN: usize = 128;

/// Grava `bytes` em `path` com `File::create`, `write_all` e `sync_all`, fechando o
/// descritor antes de retornar para permitir renomeação atômica segura no Windows e Unix.
pub(crate) fn write_file_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let res = (|| -> std::io::Result<()> {
        let mut file = std::fs::File::create(path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(path);
    }
    res
}

/// Uma aba de projeto `.neoveg` aninhado preservada pela recuperação automática.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NestedRecoveryTab {
    pub path: PathBuf,
    pub project: Project,
}

/// Guarda o último estado do projeto principal para o hook de pânico salvar (§0.7).
pub fn remember_snapshot(p: Snapshot) {
    *util::lock(&LAST_SNAPSHOT) = Some(p);
}

/// Guarda os últimos estados das abas de projetos aninhados modificados (§0.7).
pub fn remember_nested_snapshots(tabs: Vec<(PathBuf, Snapshot)>) {
    let mut g = util::lock(&LAST_NESTED_SNAPSHOTS);
    *g = tabs.into_iter().take(MAX_NESTED_RECOVERY_TABS).collect();
}

/// Pasta onde ficam os arquivos de recuperação automática (`autosave/`).
pub fn autosave_dir() -> PathBuf {
    util::base_dir().join("autosave")
}

/// Caminho do arquivo de recuperação principal de um processo específico (`recuperacao.<pid>.neoveg`).
pub fn recovery_path_for_pid(dir: &Path, pid: u32) -> PathBuf {
    dir.join(format!("recuperacao.{pid}.neoveg"))
}

/// Caminho do arquivo de recuperação principal da instância atual (`recuperacao.<pid>.neoveg`).
pub fn recovery_path() -> PathBuf {
    recovery_path_for_pid(&autosave_dir(), std::process::id())
}

/// Caminho do arquivo de recuperação de abas aninhadas de um processo específico.
pub fn nested_recovery_path_for_pid(dir: &Path, pid: u32) -> PathBuf {
    dir.join(format!("recuperacao_aninhados.{pid}.json"))
}

/// Caminho do arquivo de recuperação de abas aninhadas da instância atual.
pub fn nested_recovery_path() -> PathBuf {
    nested_recovery_path_for_pid(&autosave_dir(), std::process::id())
}

/// Caminho legado de recuperação principal anterior ao isolamento por PID (`recuperacao.neoveg`).
pub fn legacy_recovery_neoveg_path_in(dir: &Path) -> PathBuf {
    dir.join("recuperacao.neoveg")
}

/// Caminho legado `.nvp` em `dir`.
pub fn legacy_recovery_path_in(dir: &Path) -> PathBuf {
    dir.join("recuperacao.nvp")
}

/// Caminho legado `.nvp` na pasta padrão de autosave.
pub fn legacy_recovery_path() -> PathBuf {
    legacy_recovery_path_in(&autosave_dir())
}

/// Caminho legado de recuperação de aninhados em `dir`.
pub fn legacy_nested_recovery_path_in(dir: &Path) -> PathBuf {
    dir.join("recuperacao_aninhados.json")
}

/// Caminho legado de recuperação de aninhados na pasta padrão.
pub fn legacy_nested_recovery_path() -> PathBuf {
    legacy_nested_recovery_path_in(&autosave_dir())
}

/// Extrai o PID de um arquivo `recuperacao.<pid>.neoveg`.
pub fn parse_recovery_pid(path: &Path) -> Option<u32> {
    let name = path.file_name()?.to_str()?;
    let pid_str = name.strip_prefix("recuperacao.")?.strip_suffix(".neoveg")?;
    if pid_str.is_empty() || !pid_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    pid_str.parse::<u32>().ok()
}

/// Extrai o PID de um arquivo `recuperacao_aninhados.<pid>.json`.
pub fn parse_nested_recovery_pid(path: &Path) -> Option<u32> {
    let name = path.file_name()?.to_str()?;
    let pid_str = name
        .strip_prefix("recuperacao_aninhados.")?
        .strip_suffix(".json")?;
    if pid_str.is_empty() || !pid_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    pid_str.parse::<u32>().ok()
}

/// Verdadeiro se `path` aponta para um arquivo de recuperação automática dentro de `autosave/`.
pub fn is_recovery_file(path: &Path) -> bool {
    let dir = autosave_dir();
    if path.parent() != Some(dir.as_path()) {
        return false;
    }
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    if name == "recuperacao.neoveg"
        || name == "recuperacao.nvp"
        || parse_recovery_pid(path).is_some()
    {
        return true;
    }
    // Também reconhece cópias históricas `recuperacao.<pid>.hist<idx>.neoveg`.
    if let Some(mid) = name
        .strip_prefix("recuperacao.")
        .and_then(|s| s.strip_suffix(".neoveg"))
    {
        if let Some((pid_part, hist_part)) = mid.split_once(".hist") {
            return !pid_part.is_empty()
                && pid_part.bytes().all(|b| b.is_ascii_digit())
                && !hist_part.is_empty()
                && hist_part.bytes().all(|b| b.is_ascii_digit());
        }
    }
    false
}

fn file_mtime_nanos(path: &Path) -> u128 {
    std::fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

/// Lista todos os arquivos de recuperação principal encontrados em `autosave_dir`
/// cujos processos não possuem marcador de sessão travado em `sessions_dir`
/// (e que não pertencem a `own_pid`), ordenados do mais recente ao mais antigo.
///
/// Reconhece arquivos por PID (`recuperacao.<pid>.neoveg`) mesmo quando outra
/// instância do Neoveg está aberta; arquivos legados sem PID (`recuperacao.neoveg`
/// e `recuperacao.nvp`) só são retornados quando nenhuma outra instância está ativa.
pub fn find_existing_recoveries_in(
    autosave_dir: &Path,
    sessions_dir: &Path,
    own_pid: Option<u32>,
) -> Vec<PathBuf> {
    let active_pids = neoveg_common::session_marker::active_session_pids_in(sessions_dir);
    let other_live = active_pids.iter().any(|&p| Some(p) != own_pid);

    let Ok(entries) = std::fs::read_dir(autosave_dir) else {
        return Vec::new();
    };
    let mut found: Vec<(u128, u8, PathBuf)> = Vec::new();
    for entry in entries.flatten().take(MAX_RECOVERY_SCAN) {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if let Some(pid) = parse_recovery_pid(&path) {
            if Some(pid) == own_pid || active_pids.contains(&pid) {
                continue;
            }
            found.push((file_mtime_nanos(&path), 2, path));
        } else if !other_live && name == "recuperacao.neoveg" {
            found.push((file_mtime_nanos(&path), 1, path));
        } else if !other_live && name == "recuperacao.nvp" {
            found.push((file_mtime_nanos(&path), 0, path));
        }
    }
    found.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| b.2.cmp(&a.2))
    });
    found.into_iter().map(|(_, _, p)| p).collect()
}

/// Retorna o arquivo de recuperação principal elegível mais recente em `autosave_dir`.
pub fn find_existing_recovery_in(
    autosave_dir: &Path,
    sessions_dir: &Path,
    own_pid: Option<u32>,
) -> Option<PathBuf> {
    find_existing_recoveries_in(autosave_dir, sessions_dir, own_pid)
        .into_iter()
        .next()
}

/// Lista todos os arquivos de recuperação principal disponíveis de sessões encerradas.
pub fn find_existing_recoveries() -> Vec<PathBuf> {
    find_existing_recoveries_in(
        &autosave_dir(),
        &neoveg_common::session_marker::sessions_dir(),
        Some(std::process::id()),
    )
}

/// Retorna o caminho do arquivo de recuperação elegível mais recente
/// (`recuperacao.<pid>.neoveg` cujo marcador não esteja travado, ou legado).
pub fn find_existing_recovery() -> Option<PathBuf> {
    find_existing_recoveries().into_iter().next()
}

/// Lista os arquivos de recuperação de abas aninhadas elegíveis em `autosave_dir`.
pub fn find_existing_nested_recoveries_in(
    autosave_dir: &Path,
    sessions_dir: &Path,
    own_pid: Option<u32>,
) -> Vec<PathBuf> {
    let active_pids = neoveg_common::session_marker::active_session_pids_in(sessions_dir);
    let other_live = active_pids.iter().any(|&p| Some(p) != own_pid);

    let Ok(entries) = std::fs::read_dir(autosave_dir) else {
        return Vec::new();
    };
    let mut found: Vec<(u128, u8, PathBuf)> = Vec::new();
    for entry in entries.flatten().take(MAX_RECOVERY_SCAN) {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if let Some(pid) = parse_nested_recovery_pid(&path) {
            if Some(pid) == own_pid || active_pids.contains(&pid) {
                continue;
            }
            found.push((file_mtime_nanos(&path), 1, path));
        } else if !other_live && name == "recuperacao_aninhados.json" {
            found.push((file_mtime_nanos(&path), 0, path));
        }
    }
    found.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| b.2.cmp(&a.2))
    });
    found.into_iter().map(|(_, _, p)| p).collect()
}

/// Lista os arquivos de recuperação de abas aninhadas elegíveis na pasta padrão.
pub fn find_existing_nested_recoveries() -> Vec<PathBuf> {
    find_existing_nested_recoveries_in(
        &autosave_dir(),
        &neoveg_common::session_marker::sessions_dir(),
        Some(std::process::id()),
    )
}

/// Retorna o arquivo de recuperação de abas aninhadas elegível mais recente.
pub fn find_existing_nested_recovery() -> Option<PathBuf> {
    find_existing_nested_recoveries().into_iter().next()
}

/// Verdadeiro se houver algum arquivo de recuperação (principal ou de abas aninhadas)
/// de uma sessão anterior não travada pronto para oferta ao usuário.
pub fn has_pending_recovery() -> bool {
    find_existing_recovery().is_some() || find_existing_nested_recovery().is_some()
}

/// Retorna o caminho de uma cópia histórica do salvamento automático de `pid` no índice `idx`.
pub fn recovery_history_path_for_pid(dir: &Path, pid: u32, idx: usize) -> PathBuf {
    if idx == 0 {
        recovery_path_for_pid(dir, pid)
    } else {
        dir.join(format!("recuperacao.{pid}.hist{idx}.neoveg"))
    }
}

/// Retorna o caminho de uma cópia histórica do salvamento automático no índice `idx`.
pub fn recovery_history_path(idx: usize) -> PathBuf {
    recovery_history_path_for_pid(&autosave_dir(), std::process::id(), idx)
}

/// Rotaciona os arquivos de recuperação de `pid` preservando até `copies` instâncias.
pub fn rotate_recovery_files_for_pid(dir: &Path, pid: u32, copies: usize) {
    if copies <= 1 {
        return;
    }
    let max_idx = copies.saturating_sub(1);
    let oldest = recovery_history_path_for_pid(dir, pid, max_idx);
    if oldest.exists() {
        let _ = std::fs::remove_file(&oldest);
    }
    for i in (1..=max_idx).rev() {
        let prev = recovery_history_path_for_pid(dir, pid, i - 1);
        let curr = recovery_history_path_for_pid(dir, pid, i);
        if prev.exists() {
            let _ = std::fs::rename(&prev, &curr)
                .or_else(|_| std::fs::copy(&prev, &curr).and_then(|_| std::fs::remove_file(&prev)));
        }
    }
}

/// Rotaciona os arquivos de recuperação da instância atual preservando até `copies` instâncias.
pub fn rotate_recovery_files(copies: usize) {
    rotate_recovery_files_for_pid(&autosave_dir(), std::process::id(), copies);
}

/// Grava o projeto no arquivo de recuperação com histórico padrão (3 cópias).
pub fn write_recovery(p: &Project) -> Result<(), String> {
    write_recovery_with_history(p, 3)
}

/// Grava o projeto no arquivo de recuperação de `pid` em `dir` mantendo histórico rotativo.
pub fn write_recovery_with_history_for_pid(
    dir: &Path,
    pid: u32,
    p: &Project,
    history_copies: usize,
) -> Result<(), String> {
    let path = recovery_path_for_pid(dir, pid);
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let json = serde_json::to_string(p).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("tmp");
    write_file_synced(&tmp, json.as_bytes()).map_err(|e| e.to_string())?;
    if path.exists() && history_copies > 1 {
        rotate_recovery_files_for_pid(dir, pid, history_copies);
    }
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

/// Grava o projeto no arquivo de recuperação mantendo histórico rotativo.
pub fn write_recovery_with_history(p: &Project, history_copies: usize) -> Result<(), String> {
    write_recovery_with_history_for_pid(&autosave_dir(), std::process::id(), p, history_copies)
}

/// Grava as abas de projetos `.neoveg` aninhados modificados de `pid` em `dir`.
/// Se a lista estiver vazia, remove o arquivo auxiliar anterior daquela instância.
pub fn write_nested_recovery_for_pid(
    dir: &Path,
    pid: u32,
    tabs: &[(PathBuf, Project)],
) -> Result<(), String> {
    let path = nested_recovery_path_for_pid(dir, pid);
    if tabs.is_empty() {
        let _ = std::fs::remove_file(&path);
        return Ok(());
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let payload: Vec<NestedRecoveryTab> = tabs
        .iter()
        .take(MAX_NESTED_RECOVERY_TABS)
        .map(|(p, proj)| NestedRecoveryTab {
            path: p.clone(),
            project: proj.clone(),
        })
        .collect();
    let json = serde_json::to_string(&payload).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("tmp");
    write_file_synced(&tmp, json.as_bytes()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

/// Grava as abas de projetos `.neoveg` aninhados modificados na pasta `autosave/`.
/// Se a lista estiver vazia, remove o arquivo auxiliar anterior.
pub fn write_nested_recovery(tabs: &[(PathBuf, Project)]) -> Result<(), String> {
    write_nested_recovery_for_pid(&autosave_dir(), std::process::id(), tabs)
}

/// Lê as abas de projetos aninhados preservadas na recuperação (tratando entrada
/// como hostil: limite de bytes e de abas; erro ou corrupção retorna lista vazia).
pub fn read_nested_recovery() -> Vec<NestedRecoveryTab> {
    let mut out = Vec::new();
    for path in find_existing_nested_recoveries() {
        for tab in read_nested_recovery_from(&path) {
            if out.len() >= MAX_NESTED_RECOVERY_TABS {
                return out;
            }
            out.push(tab);
        }
    }
    out
}

pub fn read_nested_recovery_from(path: &std::path::Path) -> Vec<NestedRecoveryTab> {
    let Ok(f) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let mut bytes = Vec::new();
    if f.take(MAX_NESTED_RECOVERY_BYTES + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || (bytes.len() as u64) > MAX_NESTED_RECOVERY_BYTES
    {
        return Vec::new();
    }
    let Ok(mut tabs) = serde_json::from_slice::<Vec<NestedRecoveryTab>>(&bytes) else {
        return Vec::new();
    };
    tabs.truncate(MAX_NESTED_RECOVERY_TABS);
    for t in &mut tabs {
        t.project.sanitize();
    }
    tabs
}

/// Remove exclusivamente os arquivos de recuperação pertencentes ao processo `pid` em `dir`.
pub fn clear_recovery_for_pid(dir: &Path, pid: u32) {
    for idx in 0..10 {
        let _ = std::fs::remove_file(recovery_history_path_for_pid(dir, pid, idx));
    }
    let _ = std::fs::remove_file(nested_recovery_path_for_pid(dir, pid));
}

/// Remove exclusivamente os arquivos de recuperação da instância atual (`recuperacao.<pid>.neoveg`).
pub fn clear_recovery() {
    clear_recovery_for_pid(&autosave_dir(), std::process::id());
}

/// Remove um arquivo de recuperação já restaurado ou descartado e suas cópias históricas.
pub fn remove_recovery_file(path: &Path) {
    let _ = std::fs::remove_file(path);
    if let (Some(pid), Some(dir)) = (parse_recovery_pid(path), path.parent()) {
        for idx in 1..10 {
            let _ = std::fs::remove_file(recovery_history_path_for_pid(dir, pid, idx));
        }
    }
}

/// Descarta todos os arquivos de recuperação de sessões encerradas em `autosave_dir`,
/// sem tocar nos arquivos da instância atual nem nos de outras instâncias ativas.
pub fn discard_stale_recoveries_in(autosave_dir: &Path, sessions_dir: &Path, own_pid: Option<u32>) {
    for path in find_existing_recoveries_in(autosave_dir, sessions_dir, own_pid) {
        remove_recovery_file(&path);
    }
    for path in find_existing_nested_recoveries_in(autosave_dir, sessions_dir, own_pid) {
        let _ = std::fs::remove_file(path);
    }
}

/// Descarta todos os arquivos de recuperação pendentes de sessões encerradas na pasta padrão.
pub fn discard_stale_recoveries() {
    discard_stale_recoveries_in(
        &autosave_dir(),
        &neoveg_common::session_marker::sessions_dir(),
        Some(std::process::id()),
    );
}

// ---------------------------------------------------------------------------
// Salvamento Avançado — Live Save & Backups Automáticos (VEGAS Pro 21/2026)
// ---------------------------------------------------------------------------

/// Entrada de backup avançado listada no diálogo *Restaurar backup...*.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupEntry {
    pub path: PathBuf,
    pub file_name: String,
    pub project_tag: String,
    pub kind: &'static str,
    pub modified_secs: u64,
    pub size_bytes: u64,
}

fn sanitize_backup_tag(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(48)
        .collect();
    let trimmed = cleaned.trim_matches('_');
    if trimmed.is_empty() {
        "sem_titulo".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Tag normalizada usada nos nomes dos arquivos de backup do projeto.
pub fn backup_project_tag(project_path: Option<&std::path::Path>) -> String {
    let raw = project_path
        .and_then(|p| p.file_stem())
        .and_then(|s| s.to_str())
        .unwrap_or("sem_titulo");
    sanitize_backup_tag(raw)
}

/// Resolve a pasta onde os backups avançados são gravados.
pub fn advanced_backup_dir(
    prefs: &neoveg_common::AdvancedSavePrefs,
    project_path: Option<&std::path::Path>,
) -> PathBuf {
    match prefs.location {
        neoveg_common::BackupLocation::TempFolder => util::base_dir().join("backups"),
        neoveg_common::BackupLocation::ProjectFolder => project_path
            .and_then(|p| p.parent())
            .filter(|d| !d.as_os_str().is_empty())
            .map(|d| d.join("neoveg_backups"))
            .unwrap_or_else(|| util::base_dir().join("backups")),
        neoveg_common::BackupLocation::CustomFolder => {
            let trimmed = prefs.custom_folder.trim();
            if trimmed.is_empty() {
                util::base_dir().join("backups")
            } else {
                PathBuf::from(trimmed)
            }
        }
    }
}

/// Grava um backup avançado com carimbo de data/hora (`kind` = `"auto"`, `"daily"` ou `"realtime"`),
/// podando cópias excedentes conforme `max_keep`. Cada tipo fica numa subpasta
/// própria de `dir` (`auto/`, `realtime/`...), como no VEGAS Pro.
pub fn write_advanced_backup(
    project: &Project,
    dir: &std::path::Path,
    project_path: Option<&std::path::Path>,
    kind: &str,
    max_keep: usize,
) -> Result<PathBuf, String> {
    let tag = backup_project_tag(project_path);
    let stamp = chrono::Local::now().format("%Y%m%d_%H%M%S_%3f");
    let safe_kind = sanitize_backup_tag(kind);
    let dir = &dir.join(&safe_kind);
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("Não foi possível criar pasta de backups: {e}"))?;
    let filename = format!("{tag}__{safe_kind}__{stamp}.neoveg.bak");
    let dest = dir.join(&filename);
    let tmp = dir.join(format!("{filename}.tmp"));
    let json = serde_json::to_string(project).map_err(|e| e.to_string())?;
    write_file_synced(&tmp, json.as_bytes()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &dest)
        .or_else(|_| std::fs::copy(&tmp, &dest).and_then(|_| std::fs::remove_file(&tmp)))
        .map_err(|e| e.to_string())?;

    prune_advanced_backups(dir, &tag, &safe_kind, max_keep.clamp(1, 50));
    Ok(dest)
}

fn prune_advanced_backups(dir: &std::path::Path, tag: &str, kind: &str, max_keep: usize) {
    let prefix = format!("{tag}__{kind}__");
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut matching: Vec<(u64, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            let name = p.file_name()?.to_str()?;
            if !name.starts_with(&prefix) || !name.ends_with(".neoveg.bak") {
                return None;
            }
            let mtime = e
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            Some((mtime, p))
        })
        .collect();
    if matching.len() <= max_keep {
        return;
    }
    // Mais recentes primeiro; remove o excedente ao final.
    matching.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    for (_, old) in matching.into_iter().skip(max_keep) {
        let _ = std::fs::remove_file(old);
    }
}

/// Lista backups avançados existentes em `dir` e nas subpastas de cada tipo
/// (mais recentes primeiro). Backups antigos, soltos em `dir`, também entram.
pub fn list_advanced_backups(
    dir: &std::path::Path,
    filter_project: Option<&std::path::Path>,
) -> Vec<BackupEntry> {
    let filter_tag = filter_project.map(|p| backup_project_tag(Some(p)));
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    // um nível só: a pasta e as subpastas dos tipos (§0.5)
    let entries: Vec<std::fs::DirEntry> = rd
        .flatten()
        .flat_map(|e| {
            let sub = e
                .file_type()
                .is_ok_and(|t| t.is_dir())
                .then(|| std::fs::read_dir(e.path()).ok())
                .flatten();
            std::iter::once(e).chain(sub.into_iter().flat_map(|r| r.flatten()))
        })
        .collect();
    let mut out = Vec::new();
    for ent in entries {
        let p = ent.path();
        let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if !name.ends_with(".neoveg.bak") {
            continue;
        }
        let file_name = name.to_string();
        let mut parts = file_name.split("__");
        let project_tag = parts.next().unwrap_or("sem_titulo").to_string();
        let raw_kind = parts.next().unwrap_or("auto");
        if let Some(ref want) = filter_tag {
            if &project_tag != want {
                continue;
            }
        }
        let kind = match raw_kind {
            "daily" => "Diário",
            "realtime" => "Tempo real",
            _ => "Automático",
        };
        let meta = ent.metadata().ok();
        let size_bytes = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let modified_secs = meta
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        out.push(BackupEntry {
            path: p,
            file_name,
            project_tag,
            kind,
            modified_secs,
            size_bytes,
        });
    }
    out.sort_by(|a, b| {
        b.modified_secs
            .cmp(&a.modified_secs)
            .then_with(|| b.file_name.cmp(&a.file_name))
    });
    out.truncate(200);
    out
}

/// Remove todos os arquivos `.neoveg.bak` da pasta `dir` (ou só os do projeto indicado).
pub fn clear_advanced_backups(
    dir: &std::path::Path,
    only_project: Option<&std::path::Path>,
) -> usize {
    let list = list_advanced_backups(dir, only_project);
    let mut removed = 0usize;
    for b in list {
        if std::fs::remove_file(&b.path).is_ok() {
            removed += 1;
        }
    }
    removed
}

fn save_snapshot_on_panic() -> Option<String> {
    let guard = LAST_SNAPSHOT.try_lock().ok()?;
    let p = guard.as_ref()?;
    let main_msg = match write_recovery(p) {
        Ok(()) => format!(
            "projeto salvo para recuperação em autosave/recuperacao.{}.neoveg",
            std::process::id()
        ),
        Err(e) => format!("falha ao salvar recuperação: {e}"),
    };
    if let Ok(nested) = LAST_NESTED_SNAPSHOTS.try_lock() {
        if !nested.is_empty() {
            let list: Vec<(PathBuf, Project)> = nested
                .iter()
                .map(|(path, proj)| (path.clone(), (**proj).clone()))
                .collect();
            let _ = write_nested_recovery(&list);
        }
    }
    Some(main_msg)
}

/// Instala o hook de pânico com persistência automática do snapshot do projeto.
pub fn install_panic_hook() {
    util::set_recovery_callback(save_snapshot_on_panic);
    util::install_panic_hook();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recuperacao_de_aninhados_roundtrip_e_entrada_corrompida() {
        let dir = std::env::temp_dir().join(format!("neoveg_rec_nested_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("nested_rec.json");
        let mut p = Project::new_default();
        p.active_sequence_name = Some("Editado em aba".into());
        let payload = vec![NestedRecoveryTab {
            path: dir.join("sub.neoveg"),
            project: p,
        }];
        std::fs::write(&file, serde_json::to_string(&payload).unwrap()).unwrap();
        let back = read_nested_recovery_from(&file);
        assert_eq!(back.len(), 1);
        assert_eq!(
            back[0].project.active_sequence_name.as_deref(),
            Some("Editado em aba")
        );

        // Arquivo corrompido nunca entra em pânico
        std::fs::write(&file, b"{corrompido!!!").unwrap();
        assert!(read_nested_recovery_from(&file).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_avancado_grava_lista_poda_e_limpa() {
        let dir = std::env::temp_dir().join(format!(
            "neoveg_adv_bak_{}_{}",
            std::process::id(),
            crate::model::new_id()
        ));
        let proj_path = dir.join("cena_01.neoveg");
        let p = Project::new_default();
        for _ in 0..4 {
            let _ = write_advanced_backup(&p, &dir, Some(&proj_path), "auto", 2).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let list = list_advanced_backups(&dir, Some(&proj_path));
        assert_eq!(list.len(), 2);
        assert!(
            list.iter()
                .all(|b| b.path.parent() == Some(dir.join("auto").as_path())),
            "cada tipo na sua subpasta"
        );
        // backup antigo, solto na pasta, continua aparecendo
        let legado = dir.join("cena_01__auto__20260101_000000_000.neoveg.bak");
        std::fs::write(&legado, b"{}").unwrap();
        assert_eq!(list_advanced_backups(&dir, Some(&proj_path)).len(), 3);
        std::fs::remove_file(&legado).unwrap();
        let removed = clear_advanced_backups(&dir, Some(&proj_path));
        assert_eq!(removed, 2);
        assert!(list_advanced_backups(&dir, Some(&proj_path)).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn limpar_instancia_b_nao_apaga_recuperacao_da_instancia_a() {
        let base = std::env::temp_dir().join(format!(
            "neoveg_rec_pid_iso_{}_{}",
            std::process::id(),
            crate::model::new_id()
        ));
        let autosave = base.join("autosave");
        let pid_a = 31001u32;
        let pid_b = 31002u32;
        let p = Project::new_default();

        // Instância A grava duas versões (gera principal + hist1) e aninhados
        write_recovery_with_history_for_pid(&autosave, pid_a, &p, 3).unwrap();
        write_recovery_with_history_for_pid(&autosave, pid_a, &p, 3).unwrap();
        write_nested_recovery_for_pid(&autosave, pid_a, &[(base.join("sub_a.neoveg"), p.clone())])
            .unwrap();

        // Instância B grava e depois limpa (como ao salvar ou encerrar normalmente)
        write_recovery_with_history_for_pid(&autosave, pid_b, &p, 3).unwrap();
        write_nested_recovery_for_pid(&autosave, pid_b, &[(base.join("sub_b.neoveg"), p.clone())])
            .unwrap();
        clear_recovery_for_pid(&autosave, pid_b);

        // Arquivos de B sumiram
        assert!(!recovery_path_for_pid(&autosave, pid_b).exists());
        assert!(!nested_recovery_path_for_pid(&autosave, pid_b).exists());

        // Arquivos de A (principal, histórico e aninhados) permanecem intactos
        assert!(recovery_path_for_pid(&autosave, pid_a).exists());
        assert!(recovery_history_path_for_pid(&autosave, pid_a, 1).exists());
        assert!(nested_recovery_path_for_pid(&autosave, pid_a).exists());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn find_existing_recovery_ignora_pid_travado_e_encontra_pid_morto_com_outra_instancia_ativa() {
        let base = std::env::temp_dir().join(format!(
            "neoveg_rec_pid_lock_{}_{}",
            std::process::id(),
            crate::model::new_id()
        ));
        let autosave = base.join("autosave");
        let sessions = base.join("sessoes");
        let pid_live = 32001u32;
        let pid_crashed = 32002u32;
        let pid_current = 32003u32;
        let p = Project::new_default();

        // Instância viva mantém marcador travado e tem arquivo de recuperação
        let live_marker =
            neoveg_common::session_marker::create_marker_for_pid(&sessions, pid_live, "0.5.0")
                .expect("marcador vivo");
        write_recovery_with_history_for_pid(&autosave, pid_live, &p, 3).unwrap();
        write_nested_recovery_for_pid(
            &autosave,
            pid_live,
            &[(base.join("live_sub.neoveg"), p.clone())],
        )
        .unwrap();

        // Instância atual também tem seu próprio autosave
        write_recovery_with_history_for_pid(&autosave, pid_current, &p, 3).unwrap();

        // Enquanto só há a instância viva + instância atual, nada deve ser oferecido
        assert!(find_existing_recovery_in(&autosave, &sessions, Some(pid_current)).is_none());
        assert!(
            find_existing_nested_recoveries_in(&autosave, &sessions, Some(pid_current)).is_empty()
        );

        // Instância que caiu: marcador foi solto (não travado) e deixou recuperação em disco
        let crashed_marker =
            neoveg_common::session_marker::create_marker_for_pid(&sessions, pid_crashed, "0.5.0")
                .expect("marcador caído");
        drop(crashed_marker);
        write_recovery_with_history_for_pid(&autosave, pid_crashed, &p, 3).unwrap();
        write_nested_recovery_for_pid(
            &autosave,
            pid_crashed,
            &[(base.join("crashed_sub.neoveg"), p.clone())],
        )
        .unwrap();

        // Mesmo com `pid_live` ativo, a recuperação de `pid_crashed` é encontrada e a de `pid_live` ignorada
        let found = find_existing_recoveries_in(&autosave, &sessions, Some(pid_current));
        assert_eq!(found, vec![recovery_path_for_pid(&autosave, pid_crashed)]);
        assert_eq!(
            find_existing_recovery_in(&autosave, &sessions, Some(pid_current)),
            Some(recovery_path_for_pid(&autosave, pid_crashed))
        );
        let found_nested =
            find_existing_nested_recoveries_in(&autosave, &sessions, Some(pid_current));
        assert_eq!(
            found_nested,
            vec![nested_recovery_path_for_pid(&autosave, pid_crashed)]
        );

        // Descartar recuperações antigas remove só `pid_crashed` e preserva `pid_live` e `pid_current`
        discard_stale_recoveries_in(&autosave, &sessions, Some(pid_current));
        assert!(!recovery_path_for_pid(&autosave, pid_crashed).exists());
        assert!(!nested_recovery_path_for_pid(&autosave, pid_crashed).exists());
        assert!(recovery_path_for_pid(&autosave, pid_live).exists());
        assert!(nested_recovery_path_for_pid(&autosave, pid_live).exists());
        assert!(recovery_path_for_pid(&autosave, pid_current).exists());

        drop(live_marker);
        let _ = std::fs::remove_dir_all(&base);
    }
}
