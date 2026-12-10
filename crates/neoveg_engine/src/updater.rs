//! Verificação e download seguro de atualizações oficiais do Neoveg a partir
//! das GitHub Releases (`LARPFX-ori/neoveg`).
//!
//! Toda resposta da rede é tratada como entrada hostil (`AGENTS.md` §0.4):
//! - Apenas HTTPS estrito (`--proto =https`) restrito ao repositório oficial;
//! - Limites rígidos de tamanho e tempo para JSON, `SHA256SUMS.txt` e instalador;
//! - Verificação criptográfica obrigatória de SHA-256 antes de executar o instalador;
//! - Zero dependências extras: usa `curl` do sistema (Windows 10+, Linux, macOS)
//!   com `CREATE_NO_WINDOW` no Windows.

use neoveg_common::error::NeovegError;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Endpoint oficial da última release publicada no GitHub.
pub const RELEASES_API_URL: &str = "https://api.github.com/repos/LARPFX-ori/neoveg/releases/latest";
/// Página pública de releases do Neoveg.
pub const RELEASES_PAGE_URL: &str = "https://github.com/LARPFX-ori/neoveg/releases";
const ALLOWED_DOWNLOAD_PREFIX: &str = "https://github.com/LARPFX-ori/neoveg/releases/download/";
const ALLOWED_RELEASE_PAGE_PREFIX: &str = "https://github.com/LARPFX-ori/neoveg/releases/";

const MAX_RELEASE_JSON_BYTES: u64 = 512 * 1024;
const MAX_CHECKSUMS_BYTES: u64 = 64 * 1024;
const MAX_INSTALLER_BYTES: u64 = 512 * 1024 * 1024;
const MAX_RELEASE_NOTES_CHARS: usize = 4000;

/// Versão atual compilada no binário.
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Informações validadas sobre uma nova versão disponível do Neoveg.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateInfo {
    /// Versão normalizada sem prefixo `v` (ex.: `"0.7.0"`).
    pub version: String,
    /// Tag original da release (ex.: `"v0.7.0"`).
    pub tag_name: String,
    /// Título da release (ex.: `"Neoveg 0.7.0"`).
    pub title: String,
    /// Notas da release saneadas.
    pub notes: String,
    /// Página HTTPS oficial da release no GitHub.
    pub html_url: String,
    /// Nome do instalador compatível com esta plataforma (se publicado).
    pub installer_name: Option<String>,
    /// URL HTTPS direta do instalador (se publicado).
    pub installer_url: Option<String>,
    /// URL HTTPS de `SHA256SUMS.txt` da release (obrigatória para atualização direta).
    pub checksums_url: Option<String>,
}

impl UpdateInfo {
    /// Indica se é possível baixar, conferir SHA-256 e executar o instalador automaticamente.
    pub fn can_auto_install(&self) -> bool {
        self.installer_name.is_some()
            && self.installer_url.is_some()
            && self.checksums_url.is_some()
    }
}

/// Resultado de uma verificação de atualização.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateCheckResult {
    /// O aplicativo já está na versão mais recente (ou mais nova).
    UpToDate { current: String, latest: String },
    /// Existe uma versão mais recente disponível.
    Available(Box<UpdateInfo>),
}

/// Faz o parsing de uma versão semântica `MAJOR.MINOR.PATCH` (aceitando prefixo `v`/`V`
/// e ignorando sufixo `-pre`/`+build`).
pub fn parse_semver(raw: &str) -> Option<(u32, u32, u32)> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let core = stripped.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// Retorna `true` se `candidate` representa uma versão estritamente mais nova que `current`.
pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (parse_semver(current), parse_semver(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

fn is_allowed_download_url(url: &str) -> bool {
    url.starts_with(ALLOWED_DOWNLOAD_PREFIX)
        && !url.contains("..")
        && !url.contains(char::is_whitespace)
        && !url.contains('\0')
}

fn is_allowed_release_page(url: &str) -> bool {
    (url == RELEASES_PAGE_URL || url.starts_with(ALLOWED_RELEASE_PAGE_PREFIX))
        && !url.contains("..")
        && !url.contains(char::is_whitespace)
        && !url.contains('\0')
}

fn sanitize_text(raw: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch == '\r' {
            continue;
        }
        if ch.is_control() && ch != '\n' {
            continue;
        }
        out.push(ch);
        if out.chars().count() >= max_chars {
            break;
        }
    }
    out.trim().to_string()
}

fn expected_installer_name(version: &str, target_os: &str, target_arch: &str) -> Option<String> {
    match (target_os, target_arch) {
        ("windows", "x86_64") => Some(format!("Neoveg-Setup-{version}.exe")),
        ("linux", "x86_64") => Some(format!("Neoveg-Setup-{version}-linux-x86_64")),
        _ => None,
    }
}

#[derive(Deserialize)]
struct GhAsset {
    #[serde(default)]
    name: String,
    #[serde(default)]
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

#[derive(Deserialize)]
struct GhRelease {
    #[serde(default)]
    tag_name: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

/// Analisa o JSON retornado por `/releases/latest` do GitHub com validação estrita (§0.4).
pub fn parse_github_release(
    json: &str,
    current_version: &str,
    target_os: &str,
    target_arch: &str,
) -> Result<UpdateCheckResult, NeovegError> {
    if json.len() as u64 > MAX_RELEASE_JSON_BYTES {
        return Err(NeovegError::InvalidInput(
            "resposta da release excede o limite permitido".into(),
        ));
    }
    let rel: GhRelease = serde_json::from_str(json)
        .map_err(|e| NeovegError::InvalidInput(format!("JSON de release inválido: {e}")))?;

    if rel.draft || rel.prerelease {
        return Ok(UpdateCheckResult::UpToDate {
            current: current_version.to_string(),
            latest: current_version.to_string(),
        });
    }

    let Some((maj, min, pat)) = parse_semver(&rel.tag_name) else {
        return Err(NeovegError::InvalidInput(
            "versão da release inválida".into(),
        ));
    };
    let normalized = format!("{maj}.{min}.{pat}");

    if !is_newer_version(current_version, &normalized) {
        return Ok(UpdateCheckResult::UpToDate {
            current: current_version.to_string(),
            latest: normalized,
        });
    }

    let html_url = if is_allowed_release_page(&rel.html_url) {
        rel.html_url
    } else {
        RELEASES_PAGE_URL.to_string()
    };

    let wanted_installer = expected_installer_name(&normalized, target_os, target_arch);
    let mut installer_name = None;
    let mut installer_url = None;
    let mut checksums_url = None;

    for asset in rel.assets.into_iter().take(64) {
        if asset.name == "SHA256SUMS.txt"
            && is_allowed_download_url(&asset.browser_download_url)
            && asset.size <= MAX_CHECKSUMS_BYTES
        {
            checksums_url = Some(asset.browser_download_url);
        } else if wanted_installer.as_deref() == Some(asset.name.as_str())
            && is_allowed_download_url(&asset.browser_download_url)
            && asset.size > 0
            && asset.size <= MAX_INSTALLER_BYTES
        {
            installer_name = Some(asset.name);
            installer_url = Some(asset.browser_download_url);
        }
    }

    let title_clean = sanitize_text(&rel.name, 120);
    let title = if title_clean.is_empty() {
        format!("Neoveg {normalized}")
    } else {
        title_clean
    };
    let notes = sanitize_text(&rel.body, MAX_RELEASE_NOTES_CHARS);

    Ok(UpdateCheckResult::Available(Box::new(UpdateInfo {
        version: normalized,
        tag_name: sanitize_text(&rel.tag_name, 32),
        title,
        notes,
        html_url,
        installer_name,
        installer_url,
        checksums_url,
    })))
}

/// Faz o parsing do arquivo `SHA256SUMS.txt` (linhas `<64-hex>  <arquivo>` ou `<64-hex> *<arquivo>`).
pub fn parse_sha256sums(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for line in text.lines().take(256) {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((hash_raw, rest)) = trimmed.split_once(char::is_whitespace) else {
            continue;
        };
        let hash = hash_raw.trim().to_ascii_lowercase();
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let file = rest.trim().trim_start_matches('*').trim();
        let basename = Path::new(file)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        if !basename.is_empty() && !basename.contains("..") && !basename.contains('\0') {
            out.insert(basename.to_string(), hash);
        }
    }
    out
}

fn new_curl_command() -> std::process::Command {
    #[allow(unused_mut)]
    let mut cmd = std::process::Command::new(if cfg!(windows) { "curl.exe" } else { "curl" });
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn fetch_https_bytes(
    url: &str,
    max_bytes: u64,
    max_secs: u32,
    accept_github_json: bool,
) -> Result<Vec<u8>, NeovegError> {
    if url != RELEASES_API_URL && !is_allowed_download_url(url) {
        return Err(NeovegError::InvalidInput(
            "endereço fora das releases oficiais do Neoveg".into(),
        ));
    }
    let mut cmd = new_curl_command();
    cmd.args([
        "--fail",
        "--silent",
        "--show-error",
        "--location",
        "--proto",
        "=https",
        "--connect-timeout",
        "8",
        "--max-time",
        &max_secs.to_string(),
        "--max-filesize",
        &max_bytes.to_string(),
        "--user-agent",
        &format!("Neoveg/{CURRENT_VERSION}"),
    ]);
    if accept_github_json {
        cmd.args(["-H", "Accept: application/vnd.github+json"]);
    }
    cmd.arg(url);

    let out = cmd
        .output()
        .map_err(|e| NeovegError::Io(format!("não foi possível executar o curl: {e}")))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let err: String = err.trim().chars().take(300).collect();
        return Err(NeovegError::Io(format!(
            "falha ao consultar atualização: {err}"
        )));
    }
    if out.stdout.len() as u64 > max_bytes {
        return Err(NeovegError::InvalidInput(
            "resposta maior que o limite permitido".into(),
        ));
    }
    Ok(out.stdout)
}

/// Consulta a release mais recente publicada em `LARPFX-ori/neoveg`.
pub fn check_for_updates(current_version: &str) -> Result<UpdateCheckResult, NeovegError> {
    let bytes = fetch_https_bytes(RELEASES_API_URL, MAX_RELEASE_JSON_BYTES, 15, true)?;
    let text = String::from_utf8(bytes)
        .map_err(|_| NeovegError::InvalidInput("resposta da release não é UTF-8".into()))?;
    parse_github_release(
        &text,
        current_version,
        std::env::consts::OS,
        std::env::consts::ARCH,
    )
}

/// Calcula o SHA-256 hexadecimal de um arquivo em streaming (blocos de 64 KiB).
pub fn sha256_file_hex(path: &Path) -> Result<String, NeovegError> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        if let Some(chunk) = buf.get(..n) {
            hasher.update(chunk);
        }
    }
    let digest = hasher.finalize();
    let mut s = String::with_capacity(64);
    for b in digest {
        s.push_str(&format!("{b:02x}"));
    }
    Ok(s)
}

/// Baixa o instalador da release para a pasta temporária, confere obrigatoriamente
/// o SHA-256 em `SHA256SUMS.txt` e devolve o caminho pronto para execução.
pub fn download_and_verify_installer(info: &UpdateInfo) -> Result<PathBuf, NeovegError> {
    let name = info.installer_name.as_deref().ok_or_else(|| {
        NeovegError::InvalidInput("instalador indisponível para esta plataforma".into())
    })?;
    let url = info
        .installer_url
        .as_deref()
        .ok_or_else(|| NeovegError::InvalidInput("endereço do instalador indisponível".into()))?;
    let sums_url = info.checksums_url.as_deref().ok_or_else(|| {
        NeovegError::InvalidInput("SHA256SUMS.txt indisponível nesta release".into())
    })?;
    if !is_allowed_download_url(url) || !is_allowed_download_url(sums_url) {
        return Err(NeovegError::InvalidInput(
            "endereço de download fora das releases oficiais".into(),
        ));
    }
    if name.contains('/') || name.contains('\\') || name.contains("..") || name.contains('\0') {
        return Err(NeovegError::InvalidInput(
            "nome de arquivo do instalador inválido".into(),
        ));
    }

    let sums_bytes = fetch_https_bytes(sums_url, MAX_CHECKSUMS_BYTES, 20, false)?;
    let sums_text = String::from_utf8(sums_bytes)
        .map_err(|_| NeovegError::InvalidInput("SHA256SUMS.txt inválido".into()))?;
    let sums = parse_sha256sums(&sums_text);
    let expected_hash = sums.get(name).ok_or_else(|| {
        NeovegError::InvalidInput(format!(
            "hash SHA-256 ausente para {name} em SHA256SUMS.txt"
        ))
    })?;

    let dir = std::env::temp_dir().join("neoveg_updates");
    std::fs::create_dir_all(&dir)?;
    let dest = dir.join(name);
    let tmp = dir.join(format!("{name}.part"));
    let _ = std::fs::remove_file(&tmp);

    let mut cmd = new_curl_command();
    cmd.args([
        "--fail",
        "--silent",
        "--show-error",
        "--location",
        "--proto",
        "=https",
        "--connect-timeout",
        "15",
        "--max-time",
        "300",
        "--max-filesize",
        &MAX_INSTALLER_BYTES.to_string(),
        "--user-agent",
        &format!("Neoveg/{CURRENT_VERSION}"),
        "--output",
    ]);
    cmd.arg(&tmp);
    cmd.arg(url);

    let out = cmd
        .output()
        .map_err(|e| NeovegError::Io(format!("não foi possível executar o curl: {e}")))?;
    if !out.status.success() {
        let _ = std::fs::remove_file(&tmp);
        let err = String::from_utf8_lossy(&out.stderr);
        let err: String = err.trim().chars().take(300).collect();
        return Err(NeovegError::Io(format!(
            "download do instalador falhou: {err}"
        )));
    }

    let meta_len = std::fs::metadata(&tmp).map(|m| m.len()).unwrap_or(0);
    if meta_len == 0 || meta_len > MAX_INSTALLER_BYTES {
        let _ = std::fs::remove_file(&tmp);
        return Err(NeovegError::InvalidInput(
            "tamanho do instalador fora do limite permitido".into(),
        ));
    }

    let actual_hash = sha256_file_hex(&tmp)?;
    if actual_hash != *expected_hash {
        let _ = std::fs::remove_file(&tmp);
        return Err(NeovegError::InvalidInput(
            "verificação SHA-256 do instalador falhou; arquivo descartado".into(),
        ));
    }

    let _ = std::fs::remove_file(&dest);
    std::fs::rename(&tmp, &dest)?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&dest)?.permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&dest, perms)?;
    }

    Ok(dest)
}

/// Inicia o instalador já validado em processo independente.
pub fn launch_installer(path: &Path) -> Result<(), NeovegError> {
    if !path.is_file() {
        return Err(NeovegError::Io("instalador não encontrado no disco".into()));
    }
    std::process::Command::new(path)
        .spawn()
        .map_err(|e| NeovegError::Io(format!("não foi possível iniciar o instalador: {e}")))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_semver_e_comparacao_funcionam_com_prefixo_e_entradas_hostis() {
        assert_eq!(parse_semver("0.6.0"), Some((0, 6, 0)));
        assert_eq!(parse_semver("v0.7.1"), Some((0, 7, 1)));
        assert_eq!(parse_semver("V1.2.3-beta.1+build"), Some((1, 2, 3)));
        assert_eq!(parse_semver("1.4"), Some((1, 4, 0)));
        assert_eq!(parse_semver(""), None);
        assert_eq!(parse_semver("abc"), None);
        assert_eq!(parse_semver("1.2.3.4"), None);
        assert_eq!(parse_semver("999999999999.0.0"), None);

        assert!(is_newer_version("0.6.0", "0.7.0"));
        assert!(is_newer_version("0.6.0", "v0.6.1"));
        assert!(is_newer_version("0.6.0", "1.0.0"));
        assert!(!is_newer_version("0.6.0", "0.6.0"));
        assert!(!is_newer_version("0.6.0", "0.5.9"));
        assert!(!is_newer_version("0.6.0", "invalida"));
    }

    #[test]
    fn parse_github_release_detecta_atualizacao_e_seleciona_instalador_por_so() {
        let json = r#"{
            "tag_name": "v0.7.0",
            "name": "Neoveg 0.7.0",
            "body": "Correções de fontes e atualizador automático.",
            "html_url": "https://github.com/LARPFX-ori/neoveg/releases/tag/v0.7.0",
            "draft": false,
            "prerelease": false,
            "assets": [
                {
                    "name": "Neoveg-Setup-0.7.0.exe",
                    "browser_download_url": "https://github.com/LARPFX-ori/neoveg/releases/download/v0.7.0/Neoveg-Setup-0.7.0.exe",
                    "size": 45000000
                },
                {
                    "name": "Neoveg-Setup-0.7.0-linux-x86_64",
                    "browser_download_url": "https://github.com/LARPFX-ori/neoveg/releases/download/v0.7.0/Neoveg-Setup-0.7.0-linux-x86_64",
                    "size": 42000000
                },
                {
                    "name": "SHA256SUMS.txt",
                    "browser_download_url": "https://github.com/LARPFX-ori/neoveg/releases/download/v0.7.0/SHA256SUMS.txt",
                    "size": 512
                }
            ]
        }"#;

        let win = parse_github_release(json, "0.6.0", "windows", "x86_64").expect("win");
        let UpdateCheckResult::Available(info) = win else {
            panic!("esperava atualização disponível no Windows");
        };
        assert_eq!(info.version, "0.7.0");
        assert_eq!(
            info.installer_name.as_deref(),
            Some("Neoveg-Setup-0.7.0.exe")
        );
        assert!(info.can_auto_install());

        let lin = parse_github_release(json, "0.6.0", "linux", "x86_64").expect("linux");
        let UpdateCheckResult::Available(lin_info) = lin else {
            panic!("esperava atualização disponível no Linux");
        };
        assert_eq!(
            lin_info.installer_name.as_deref(),
            Some("Neoveg-Setup-0.7.0-linux-x86_64")
        );
        assert!(lin_info.can_auto_install());

        let same = parse_github_release(json, "0.7.0", "windows", "x86_64").expect("same");
        assert!(matches!(same, UpdateCheckResult::UpToDate { .. }));
    }

    #[test]
    fn parse_github_release_rejeita_urls_externas_draft_e_json_hostil() {
        // URL externa sequestrada não é aceita para download automático
        let hijack = r#"{
            "tag_name": "v0.8.0",
            "html_url": "https://evil.example/fake",
            "assets": [
                {
                    "name": "Neoveg-Setup-0.8.0.exe",
                    "browser_download_url": "https://evil.example/Neoveg-Setup-0.8.0.exe",
                    "size": 1000
                },
                {
                    "name": "SHA256SUMS.txt",
                    "browser_download_url": "http://github.com/LARPFX-ori/neoveg/releases/download/v0.8.0/SHA256SUMS.txt",
                    "size": 100
                }
            ]
        }"#;
        let res = parse_github_release(hijack, "0.6.0", "windows", "x86_64").expect("ok");
        let UpdateCheckResult::Available(info) = res else {
            panic!("esperava Available sem auto-install");
        };
        assert_eq!(info.html_url, RELEASES_PAGE_URL);
        assert!(!info.can_auto_install());

        // Draft/prerelease são ignorados
        let pre = r#"{"tag_name":"v9.0.0","prerelease":true}"#;
        assert!(matches!(
            parse_github_release(pre, "0.6.0", "windows", "x86_64").expect("pre"),
            UpdateCheckResult::UpToDate { .. }
        ));

        // JSON corrompido nunca entra em pânico
        assert!(parse_github_release("{lixo", "0.6.0", "windows", "x86_64").is_err());
        assert!(parse_github_release("", "0.6.0", "windows", "x86_64").is_err());
    }

    #[test]
    fn parse_sha256sums_valida_formato_e_descarta_linhas_invalidas() {
        let raw = "\
# comentario
0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  Neoveg-Setup-0.7.0.exe
ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef0123456789 *dist/Neoveg-Setup-0.7.0-linux-x86_64
curto  invalido.exe
zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz  nao_hex.exe
";
        let map = parse_sha256sums(raw);
        assert_eq!(map.len(), 2);
        assert_eq!(
            map.get("Neoveg-Setup-0.7.0.exe").map(String::as_str),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
        assert_eq!(
            map.get("Neoveg-Setup-0.7.0-linux-x86_64")
                .map(String::as_str),
            Some("abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789")
        );
    }
}
