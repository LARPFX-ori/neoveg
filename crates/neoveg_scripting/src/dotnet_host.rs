//! Fronteira FFI isolada para hospedagem sob demanda do runtime .NET Core via
//! `netcorehost` (`hostfxr`) e descoberta do ambiente `.NET` instalado.
//!
//! `AGENTS.md` §0.3 / §3.6: nenhuma dependência em nuget em tempo de build, nenhum
//! carregamento no boot do Neoveg, e todo bloco `unsafe` restrito exclusivamente
//! a esta fronteira com justificativa `// SAFETY:` e retorno em `Result`.

use neoveg_common::error::NeovegError;
use netcorehost::hostfxr::{
    Hostfxr, HostfxrContext, InitializedForRuntimeConfig, ManagedFunctionWithDefaultSignature,
};
use netcorehost::pdcstring::PdCString;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, OnceLock};

const MAX_PAYLOAD_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DotnetEnv {
    pub dotnet_root: PathBuf,
    pub hostfxr_path: PathBuf,
    pub dotnet_cli: Option<PathBuf>,
    /// Compilador C# (Roslyn `csc.dll`), rodado por `dotnet_cli`.
    pub csc: Option<PathBuf>,
    pub tfm: String,
    pub framework_version: String,
    pub has_sdk: bool,
    /// Versão do runtime `Microsoft.WindowsDesktop.App` com a mesma versão
    /// principal do .NET usado (só no Windows). Com ela, os scripts
    /// compilam com WinForms (`net*-windows`) e o host a carrega.
    pub windows_desktop_version: Option<String>,
}

impl DotnetEnv {
    /// O mesmo ambiente, compilando sem o WinForms real (camada de Forms
    /// própria). Só a compilação muda: o runtime já carregado continua.
    pub fn without_winforms(&self) -> Self {
        let mut e = self.clone();
        e.windows_desktop_version = None;
        e.tfm = e.tfm.trim_end_matches("-windows").to_string();
        e
    }

    /// Scripts podem usar `System.Windows.Forms` (Windows com o runtime
    /// WindowsDesktop instalado).
    pub fn use_winforms(&self) -> bool {
        self.windows_desktop_version.is_some()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct SemVer {
    major: u32,
    minor: u32,
    patch: u32,
    is_stable: bool,
}

fn parse_semver(name: &str) -> Option<SemVer> {
    let (core, pre) = match name.split_once('-') {
        Some((c, _p)) => (c, true),
        None => (name, false),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    let patch = parts.next()?.parse::<u32>().ok()?;
    Some(SemVer {
        major,
        minor,
        patch,
        is_stable: !pre,
    })
}

fn hostfxr_lib_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "hostfxr.dll"
    } else if cfg!(target_os = "macos") {
        "libhostfxr.dylib"
    } else {
        "libhostfxr.so"
    }
}

fn dotnet_exe_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "dotnet.exe"
    } else {
        "dotnet"
    }
}

/// Versão principal do .NET dos scripts e extensões: fixa no .NET 10 (suporte
/// longo até novembro de 2028), para todo mundo rodar e compilar igual.
pub const DOTNET_MAJOR: u32 = 10;

/// .NET próprio do Neoveg: a pasta `dotnet` ao lado do executável (portátil e
/// instalado), com o runtime que o empacotamento copia.
pub fn bundled_dotnet_root() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.join("dotnet"))
}

fn highest_versioned_subdir(dir: &Path) -> Option<(String, SemVer, PathBuf)> {
    highest_versioned_subdir_where(dir, |_| true)
}

/// A versão mais alta numa pasta de versões, entre as que `keep` aceita.
fn highest_versioned_subdir_where(
    dir: &Path,
    keep: impl Fn(&SemVer) -> bool,
) -> Option<(String, SemVer, PathBuf)> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut best: Option<(String, SemVer, PathBuf)> = None;
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let Some(name) = p.file_name().and_then(OsStr::to_str) else {
            continue;
        };
        let Some(ver) = parse_semver(name) else {
            continue;
        };
        if !keep(&ver) {
            continue;
        }
        let better = match &best {
            None => true,
            Some((_, cur, _)) => ver > *cur,
        };
        if better {
            best = Some((name.to_string(), ver, p));
        }
    }
    best
}

fn find_highest_hostfxr(root: &Path) -> Option<(String, SemVer, PathBuf)> {
    let fxr_dir = root.join("host").join("fxr");
    let entries = std::fs::read_dir(fxr_dir).ok()?;
    let lib = hostfxr_lib_name();
    let mut best: Option<(String, SemVer, PathBuf)> = None;
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let Some(name) = p.file_name().and_then(OsStr::to_str) else {
            continue;
        };
        let Some(ver) = parse_semver(name) else {
            continue;
        };
        let candidate = p.join(lib);
        if !candidate.is_file() {
            continue;
        }
        let better = match &best {
            None => true,
            Some((_, cur, _)) => ver > *cur,
        };
        if better {
            best = Some((name.to_string(), ver, candidate));
        }
    }
    best
}

fn candidate_dotnet_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    // o .NET que vem com o Neoveg vem antes do instalado no sistema
    if let Some(b) = bundled_dotnet_root() {
        roots.push(b);
    }
    for var in [
        "DOTNET_ROOT",
        "DOTNET_ROOT_X64",
        "DOTNET_ROOT_ARM64",
        "DOTNET_ROOT(x86)",
    ] {
        if let Some(val) = std::env::var_os(var) {
            if !val.is_empty() {
                roots.push(PathBuf::from(val));
            }
        }
    }
    if cfg!(target_os = "windows") {
        if let Some(pf) = std::env::var_os("ProgramFiles") {
            roots.push(PathBuf::from(pf).join("dotnet"));
        }
        roots.push(PathBuf::from(r"C:\Program Files\dotnet"));
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            roots.push(PathBuf::from(local).join("Microsoft").join("dotnet"));
        }
        if let Some(home) = std::env::var_os("USERPROFILE") {
            roots.push(PathBuf::from(home).join(".dotnet"));
        }
    } else if cfg!(target_os = "macos") {
        roots.push(PathBuf::from("/usr/local/share/dotnet"));
        roots.push(PathBuf::from("/usr/local/share/dotnet/x64"));
        if let Some(home) = std::env::var_os("HOME") {
            roots.push(PathBuf::from(home).join(".dotnet"));
        }
    } else {
        for p in [
            "/usr/share/dotnet",
            "/usr/lib/dotnet",
            "/usr/lib64/dotnet",
            "/opt/dotnet",
        ] {
            roots.push(PathBuf::from(p));
        }
        if let Some(home) = std::env::var_os("HOME") {
            roots.push(PathBuf::from(home).join(".dotnet"));
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        let exe = dotnet_exe_name();
        for dir in std::env::split_paths(&path_var) {
            let cand = dir.join(exe);
            if cand.is_file() {
                if let Ok(canon) = std::fs::canonicalize(&cand) {
                    if let Some(parent) = canon.parent() {
                        roots.push(parent.to_path_buf());
                    }
                }
                roots.push(dir);
            }
        }
    }
    roots
}

/// Compilador C# de uma instalação: o `dotnet` (executor) e o `csc.dll` do
/// Roslyn. O Neoveg traz o dele em `dotnet/roslyn`; num SDK (.NET 10 ou mais
/// novo) fica em `sdk/<versão>/Roslyn/bincore`.
fn compiler_in(root: &Path) -> Option<(PathBuf, PathBuf)> {
    let cli = root.join(dotnet_exe_name());
    if !cli.is_file() {
        return None;
    }
    let own = root.join("roslyn").join("csc.dll");
    if own.is_file() {
        return Some((cli, own));
    }
    let (_, _, sdk) =
        highest_versioned_subdir_where(&root.join("sdk"), |v| v.major >= DOTNET_MAJOR)?;
    let csc = sdk.join("Roslyn").join("bincore").join("csc.dll");
    csc.is_file().then_some((cli, csc))
}

/// Descobre uma instalação válida do runtime `.NET Core` (`hostfxr`) sem iniciar o host.
pub fn find_dotnet_env() -> Result<DotnetEnv, NeovegError> {
    let mut seen = std::collections::HashSet::new();
    for root in candidate_dotnet_roots() {
        if !seen.insert(root.clone()) || !root.is_dir() {
            continue;
        }
        let Some((_, _, hostfxr_path)) = find_highest_hostfxr(&root) else {
            continue;
        };
        // só o .NET 10 (DOTNET_MAJOR); outra versão nesta pasta não serve
        let shared_dir = root.join("shared").join("Microsoft.NETCore.App");
        let Some((framework_version, ver, _)) =
            highest_versioned_subdir_where(&shared_dir, |v| v.major == DOTNET_MAJOR)
        else {
            continue;
        };
        // Compilador C# (Roslyn `csc.dll`): prefere o embutido na mesma pasta
        // `dotnet/roslyn`, ou cai no SDK .NET 10+ de outra instalação.
        let (dotnet_cli, csc, has_sdk) = match compiler_in(&root).or_else(|| {
            candidate_dotnet_roots()
                .into_iter()
                .filter(|r| *r != root)
                .find_map(|r| compiler_in(&r))
        }) {
            Some((cli, csc_path)) => (Some(cli), Some(csc_path), true),
            None => (None, None, false),
        };
        // WinForms só existe no Windows; o runtime WindowsDesktop precisa ter a
        // mesma versão principal do .NET escolhido
        let windows_desktop_version = if cfg!(windows) {
            highest_versioned_subdir(&root.join("shared").join("Microsoft.WindowsDesktop.App"))
                .filter(|(_, sv, _)| sv.major == ver.major)
                .map(|(name, _, _)| name)
        } else {
            None
        };
        let tfm = if windows_desktop_version.is_some() {
            format!("net{}.0-windows", ver.major)
        } else {
            format!("net{}.0", ver.major)
        };
        return Ok(DotnetEnv {
            dotnet_root: root,
            hostfxr_path,
            dotnet_cli,
            csc,
            tfm,
            framework_version,
            has_sdk,
            windows_desktop_version,
        });
    }
    Err(NeovegError::Unsupported(
        "runtime .NET 10 não encontrado: falta a pasta dotnet do Neoveg e não há .NET 10 instalado; reinstale o Neoveg, instale o .NET 10 ou use '--command <id>'".into(),
    ))
}

struct HostJob {
    env: DotnetEnv,
    assembly_path: PathBuf,
    type_name: String,
    method_name: String,
    payload_utf8: Vec<u8>,
    reply: mpsc::SyncSender<Result<i32, NeovegError>>,
}

static HOST_THREAD: OnceLock<Result<mpsc::Sender<HostJob>, String>> = OnceLock::new();

fn os_to_pdc(s: &OsStr) -> Result<PdCString, NeovegError> {
    PdCString::from_os_str(s)
        .map_err(|e| NeovegError::InvalidInput(format!("caminho contém byte NUL inválido: {e}")))
}

fn str_to_pdc(s: &str) -> Result<PdCString, NeovegError> {
    os_to_pdc(OsStr::new(s))
}

fn ensure_host_runtime_config(env: &DotnetEnv) -> Result<PathBuf, NeovegError> {
    let dir = std::env::temp_dir().join(format!("neoveg_hostfxr_{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| {
        NeovegError::Io(format!(
            "não foi possível preparar diretório do host .NET: {e}"
        ))
    })?;
    let rc_path = dir.join("NeovegHost.runtimeconfig.json");
    let rc_json = serde_json::json!({
        "runtimeOptions": {
            "tfm": env.tfm,
            // fixo no .NET 10: só correções (10.0.x), nunca outra versão principal
            "rollForward": "LatestPatch",
            // o WindowsDesktop inclui o Microsoft.NETCore.App
            "framework": match &env.windows_desktop_version {
                Some(v) => serde_json::json!({
                    "name": "Microsoft.WindowsDesktop.App",
                    "version": v
                }),
                None => serde_json::json!({
                    "name": "Microsoft.NETCore.App",
                    "version": env.framework_version
                }),
            }
        }
    });
    let text = serde_json::to_string_pretty(&rc_json)
        .map_err(|e| NeovegError::Json(format!("erro ao gerar runtimeconfig.json: {e}")))?;
    std::fs::write(&rc_path, text)
        .map_err(|e| NeovegError::Io(format!("erro ao gravar runtimeconfig.json: {e}")))?;
    Ok(rc_path)
}

#[allow(unsafe_code)]
fn call_component_entry(
    func: &ManagedFunctionWithDefaultSignature,
    payload: &[u8],
) -> Result<i32, NeovegError> {
    let len_i32 = i32::try_from(payload.len()).map_err(|_| {
        NeovegError::InvalidInput("payload excede o limite de 32 bits do entrypoint .NET".into())
    })?;
    let ptr = if payload.is_empty() {
        std::ptr::null()
    } else {
        payload.as_ptr().cast()
    };
    neoveg_common::util::catch_isolated(|| {
        // SAFETY: `func` é um ponteiro de função gerenciada carregado via
        // `Hostfxr` com assinatura padrão `ComponentEntryPoint(IntPtr args,
        // int sizeBytes) -> int` (`unsafe extern "system" fn(*const c_void, i32)
        // -> i32`); `ptr` aponta para `payload` válido e imutável durante toda
        // a chamada síncrona (ou nulo se `len_i32 == 0`).
        unsafe { func(ptr, len_i32) }
    })
    .map_err(|_| {
        NeovegError::Internal("falha inesperada (unwind) ao executar assembly .NET".into())
    })
}

/// Assinatura das funções chamadas pela ponte C# ([`media_probe_entry`],
/// [`ui_request_entry`]), igual ao `MediaProbeFn`/`HostFn` da ponte.
type MediaProbeFn = extern "C" fn(u64, *const u8, i32, *mut u8, i32) -> i32;

/// Ida e volta pela fronteira FFI com a ponte C#: lê `in_len` bytes de
/// `in_ptr` (no máximo `max_in`), chama `f` e grava a resposta em `out_ptr`.
/// Devolve o tamanho gravado; se não couber, o tamanho pedido negativo; em
/// argumentos inválidos ou falha interna, `i32::MIN`. Nunca deixa um pânico
/// atravessar a fronteira (§0.6).
#[allow(unsafe_code)]
fn ffi_round_trip(
    in_ptr: *const u8,
    in_len: i32,
    out_ptr: *mut u8,
    out_cap: i32,
    max_in: usize,
    f: impl FnOnce(&[u8]) -> Vec<u8>,
) -> i32 {
    neoveg_common::util::catch_isolated(|| {
        let (Ok(len), Ok(cap)) = (usize::try_from(in_len), usize::try_from(out_cap)) else {
            return i32::MIN;
        };
        if in_ptr.is_null() || out_ptr.is_null() || len > max_in || cap == 0 {
            return i32::MIN;
        }
        // SAFETY: a ponte C# (`Project.ImportMedia`, `NeovegHostCalls.Ui`)
        // passa em `in_ptr` um bloco de `in_len` bytes alocado com
        // `Marshal.AllocHGlobal` e só o libera depois que esta chamada
        // síncrona retorna; o tamanho foi validado acima e o ponteiro não é nulo.
        let input = unsafe { std::slice::from_raw_parts(in_ptr, len) };
        let reply = f(input);
        let Ok(n) = i32::try_from(reply.len()) else {
            return i32::MIN;
        };
        if reply.len() > cap {
            return -n;
        }
        // SAFETY: `out_ptr` é um bloco de `out_cap` bytes gravável, alocado
        // pela ponte C# e vivo durante a chamada; `reply.len() <= cap` foi
        // verificado acima, e os dois blocos não se sobrepõem (`reply` é um
        // `Vec` novo do Rust).
        unsafe { std::ptr::copy_nonoverlapping(reply.as_ptr(), out_ptr, reply.len()) };
        n
    })
    .unwrap_or(i32::MIN)
}

/// Ponto de entrada que a ponte C# chama para importar mídia durante o
/// script (`MediaPool.AddMedia`).
extern "C" fn media_probe_entry(
    token: u64,
    path_ptr: *const u8,
    path_len: i32,
    out_ptr: *mut u8,
    out_cap: i32,
) -> i32 {
    ffi_round_trip(
        path_ptr,
        path_len,
        out_ptr,
        out_cap,
        crate::vegas_cs::MAX_PROBE_PATH_BYTES,
        |path| crate::vegas_cs::probe_media_for_script(token, path),
    )
}

/// Ponto de entrada que a camada de Forms própria chama para mostrar uma
/// janela (`MessageBox`, `Form.ShowDialog`, diálogos de arquivo). Bloqueia
/// até a interface responder.
extern "C" fn ui_request_entry(
    token: u64,
    req_ptr: *const u8,
    req_len: i32,
    out_ptr: *mut u8,
    out_cap: i32,
) -> i32 {
    ffi_round_trip(
        req_ptr,
        req_len,
        out_ptr,
        out_cap,
        crate::script_ui::MAX_UI_REQUEST_BYTES,
        |req| crate::vegas_cs::ui_request_for_script(token, req),
    )
}

/// Endereço de [`ui_request_entry`], passado à ponte C# no snapshot.
pub fn ui_request_fn_addr() -> u64 {
    let f: MediaProbeFn = ui_request_entry;
    f as usize as u64
}

/// Ponto de entrada que a ponte C# chama para renderizar durante o script
/// (`Vegas.Render`). Bloqueia até o arquivo ficar pronto.
extern "C" fn render_entry(
    token: u64,
    req_ptr: *const u8,
    req_len: i32,
    out_ptr: *mut u8,
    out_cap: i32,
) -> i32 {
    ffi_round_trip(
        req_ptr,
        req_len,
        out_ptr,
        out_cap,
        crate::vegas_cs::MAX_RENDER_REQUEST_BYTES,
        |req| crate::vegas_cs::render_for_script(token, req),
    )
}

/// Endereço de [`render_entry`], passado à ponte C# no snapshot.
pub fn render_fn_addr() -> u64 {
    let f: MediaProbeFn = render_entry;
    f as usize as u64
}

/// Endereço de [`media_probe_entry`], passado à ponte C# no snapshot.
pub fn media_probe_fn_addr() -> u64 {
    let f: MediaProbeFn = media_probe_entry;
    f as usize as u64
}

fn execute_on_host_thread(
    state: &mut Option<HostfxrContext<InitializedForRuntimeConfig>>,
    job: &HostJob,
) -> Result<i32, NeovegError> {
    if state.is_none() {
        let hostfxr = Hostfxr::load_from_path(&job.env.hostfxr_path).map_err(|e| {
            NeovegError::Unsupported(format!(
                "falha ao carregar hostfxr em '{}': {e}",
                job.env.hostfxr_path.display()
            ))
        })?;
        let rc_path = ensure_host_runtime_config(&job.env)?;
        let rc_pd = os_to_pdc(rc_path.as_os_str())?;
        let root_pd = os_to_pdc(job.env.dotnet_root.as_os_str())?;
        let ctx = hostfxr
            .initialize_for_runtime_config_with_dotnet_root(&rc_pd, &root_pd)
            .map_err(|e| {
                NeovegError::Internal(format!("falha ao inicializar runtime .NET (hostfxr): {e}"))
            })?;
        *state = Some(ctx);
    }
    let Some(ctx) = state.as_ref() else {
        return Err(NeovegError::Internal(
            "contexto hostfxr não inicializado".into(),
        ));
    };
    let asm_pd = os_to_pdc(job.assembly_path.as_os_str())?;
    let type_pd = str_to_pdc(&job.type_name)?;
    let method_pd = str_to_pdc(&job.method_name)?;
    let loader = ctx.get_delegate_loader_for_assembly(asm_pd).map_err(|e| {
        NeovegError::Internal(format!(
            "falha ao preparar delegate loader para '{}': {e}",
            job.assembly_path.display()
        ))
    })?;
    let func = loader
        .get_function_with_default_signature(&type_pd, &method_pd)
        .map_err(|e| {
            NeovegError::InvalidInput(format!(
                "falha ao resolver método '{}.{}' em '{}': {e}",
                job.type_name,
                job.method_name,
                job.assembly_path.display()
            ))
        })?;
    call_component_entry(&func, &job.payload_utf8)
}

fn host_sender() -> Result<&'static mpsc::Sender<HostJob>, NeovegError> {
    let res = HOST_THREAD.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<HostJob>();
        std::thread::Builder::new()
            .name("neoveg-dotnet-host".into())
            .spawn(move || {
                let mut runtime_ctx: Option<HostfxrContext<InitializedForRuntimeConfig>> = None;
                while let Ok(job) = rx.recv() {
                    let res = match neoveg_common::util::catch_isolated(|| {
                        execute_on_host_thread(&mut runtime_ctx, &job)
                    }) {
                        Ok(r) => r,
                        Err(p) => Err(NeovegError::Internal(format!(
                            "falha interna isolada no host .NET: {}",
                            neoveg_common::util::panic_message(p.as_ref())
                        ))),
                    };
                    let _ = job.reply.send(res);
                }
            })
            .map(|_| tx)
            .map_err(|e| format!("falha ao iniciar thread do host .NET: {e}"))
    });
    res.as_ref().map_err(|e| NeovegError::Internal(e.clone()))
}

/// Carrega o runtime `.NET` sob demanda via `hostfxr` e invoca o ponto de entrada
/// padrão `ComponentEntryPoint(IntPtr args, int sizeBytes) -> int` de `assembly_path`.
pub fn invoke_component(
    env: &DotnetEnv,
    assembly_path: &Path,
    type_name: &str,
    method_name: &str,
    payload_utf8: &[u8],
) -> Result<i32, NeovegError> {
    if payload_utf8.len() > MAX_PAYLOAD_BYTES {
        return Err(NeovegError::InvalidInput(format!(
            "payload para .NET Host excede o limite de {} MiB",
            MAX_PAYLOAD_BYTES / (1024 * 1024)
        )));
    }
    if !assembly_path.is_file() {
        return Err(NeovegError::Io(format!(
            "assembly .NET não encontrado: '{}'",
            assembly_path.display()
        )));
    }
    let sender = host_sender()?;
    let (reply_tx, reply_rx) = mpsc::sync_channel(1);
    sender
        .send(HostJob {
            env: env.clone(),
            assembly_path: assembly_path.to_path_buf(),
            type_name: type_name.to_string(),
            method_name: method_name.to_string(),
            payload_utf8: payload_utf8.to_vec(),
            reply: reply_tx,
        })
        .map_err(|_| NeovegError::Internal("thread dedicada do host .NET foi encerrada".into()))?;
    reply_rx
        .recv()
        .map_err(|_| NeovegError::Internal("sem resposta da thread do host .NET".into()))?
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Com o .NET 9, 10 e 11 instalados, scripts e extensões usam o 10 mais
    /// novo (versão fixa); sem o 10, nenhum.
    #[test]
    fn escolhe_o_dotnet_10_mais_novo() {
        let dir = std::env::temp_dir().join(format!("neoveg_dn10_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for v in ["9.0.3", "10.0.1", "10.0.15", "11.0.0", "lixo"] {
            std::fs::create_dir_all(dir.join(v)).unwrap();
        }
        let pick = highest_versioned_subdir_where(&dir, |v| v.major == DOTNET_MAJOR);
        assert_eq!(pick.map(|(n, _, _)| n).as_deref(), Some("10.0.15"));
        std::fs::remove_dir_all(dir.join("10.0.1")).unwrap();
        std::fs::remove_dir_all(dir.join("10.0.15")).unwrap();
        assert!(highest_versioned_subdir_where(&dir, |v| v.major == DOTNET_MAJOR).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// O compilador Roslyn embutido (`dotnet/roslyn/csc.dll`) tem precedência
    /// sobre o SDK instalado; sem ele, cai para o `csc.dll` do SDK .NET 10+.
    #[test]
    fn escolhe_compilador_proprio_antes_do_sdk() {
        let dir = std::env::temp_dir().join(format!("neoveg_csc_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let sdk_csc = dir
            .join("sdk")
            .join("10.0.401")
            .join("Roslyn")
            .join("bincore")
            .join("csc.dll");
        let own_csc = dir.join("roslyn").join("csc.dll");
        std::fs::create_dir_all(sdk_csc.parent().unwrap()).unwrap();
        std::fs::create_dir_all(own_csc.parent().unwrap()).unwrap();
        std::fs::write(dir.join(dotnet_exe_name()), b"exe").unwrap();
        std::fs::write(&sdk_csc, b"sdk").unwrap();
        std::fs::write(&own_csc, b"own").unwrap();

        let (cli, csc) = compiler_in(&dir).expect("deve achar compilador próprio");
        assert_eq!(cli, dir.join(dotnet_exe_name()));
        assert_eq!(csc, own_csc);

        std::fs::remove_file(&own_csc).unwrap();
        let (_, csc2) = compiler_in(&dir).expect("deve cair para o csc do SDK");
        assert_eq!(csc2, sdk_csc);

        std::fs::remove_file(&sdk_csc).unwrap();
        assert!(compiler_in(&dir).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
