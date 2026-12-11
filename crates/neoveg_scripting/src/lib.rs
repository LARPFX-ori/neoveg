//! Ponte `.NET Host` (`ScriptPortal.Vegas`) para scripts C# (`.cs`),
//! extensões e automação CLI/headless do Neoveg (AGENTS.md §3.2 / §3.3).

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

mod dotnet_host;
#[forbid(unsafe_code)]
mod script_ui;
#[forbid(unsafe_code)]
mod vegas_cs;
#[forbid(unsafe_code)]
mod winforms_shim;

pub use dotnet_host::{find_dotnet_env, DotnetEnv};
/// Caracteres de um campo de texto dos formulários de script.
pub use script_ui::MAX_TEXT_CHARS as MAX_FORM_TEXT_CHARS;
pub use script_ui::{
    ControlKind, ControlSpec, ControlValue, FileDialogMode, FileDialogSpec, FormSpec,
    MessageButtons, ScriptUi, ScriptUiReply, ScriptUiRequest,
};
pub use vegas_cs::ScriptRunOptions;
pub use vegas_cs::{
    build_source_extension, find_extension_files, find_source_extensions, load_extensions,
    notify_extensions, run_extension_command, set_host_window, sync_extensions, ExtensionCommand,
    ExtensionEvent, ExtensionLoad, ExtensionSync, MAX_EXTENSION_EVENTS,
};

use neoveg_common::error::NeovegError;
use neoveg_engine::commands::{
    resolved_shortcut, run_command, CommandOutcome, HeadlessHost, COMMANDS,
};
use neoveg_engine::model::Project;
use neoveg_engine::session::EditorSession;
use std::collections::HashMap;
use std::path::Path;

/// Limite seguro ao inspecionar um arquivo `.cs` de entrada (§0.4).
const MAX_SCRIPT_BYTES: u64 = 4 * 1024 * 1024;
/// Limite seguro ao carregar um assembly `.dll` compilado (§0.4).
const MAX_DLL_BYTES: u64 = 64 * 1024 * 1024;

/// Contexto de automação compatível com o modelo de objeto `ScriptPortal.Vegas`.
pub struct ScriptContext {
    pub session: EditorSession,
    pub host: HeadlessHost,
    pub messages: Vec<String>,
}

impl ScriptContext {
    #[forbid(unsafe_code)]
    pub fn new(project: Project) -> Self {
        Self::new_in(project, neoveg_common::Language::PtBr)
    }

    #[forbid(unsafe_code)]
    pub fn new_in(project: Project, lang: neoveg_common::Language) -> Self {
        Self {
            session: EditorSession::new_in(project, lang),
            host: HeadlessHost,
            messages: Vec::new(),
        }
    }

    /// Executa qualquer ação registrada na Tabela Única de Comandos pelo `id`.
    #[forbid(unsafe_code)]
    pub fn execute(&mut self, command_id: &str) -> Result<CommandOutcome, String> {
        run_command(command_id, &mut self.session, &mut self.host)
    }
}

/// Roda um comando de extensão (`CustomCommand`) na sessão, com as opções da
/// execução; devolve as mensagens (`Vegas.ShowMessage`). As mudanças entram como
/// um passo de desfazer.
#[forbid(unsafe_code)]
pub fn run_extension_command_on_session_with(
    command_id: &str,
    session: &mut EditorSession,
    options: &ScriptRunOptions,
) -> Result<Vec<String>, NeovegError> {
    let mut host = HeadlessHost;
    let mut messages = Vec::new();
    vegas_cs::run_extension_command(command_id, session, &mut host, &mut messages, options)?;
    Ok(messages)
}

/// Executa um script C# (`.cs`) ou assembly pré-compilado (`.dll`) do modelo
/// `ScriptPortal.Vegas` carregando o runtime `.NET Core` sob demanda via `netcorehost`,
/// retornando eventuais mensagens emitidas pelo script via `Vegas.ShowMessage(...)`.
#[forbid(unsafe_code)]
pub fn run_cs_script_on_session(
    script_path: &Path,
    session: &mut EditorSession,
) -> Result<Vec<String>, NeovegError> {
    run_cs_script_on_session_with(script_path, session, &ScriptRunOptions::default())
}

/// Como [`run_cs_script_on_session`], com as opções da execução (quem
/// mostra as janelas da camada de Forms própria).
#[forbid(unsafe_code)]
pub fn run_cs_script_on_session_with(
    script_path: &Path,
    session: &mut EditorSession,
    options: &ScriptRunOptions,
) -> Result<Vec<String>, NeovegError> {
    let mut host = HeadlessHost;
    let mut messages = Vec::new();
    let meta = std::fs::metadata(script_path).map_err(|e| {
        NeovegError::Io(format!(
            "não foi possível abrir o script {}: {e}",
            script_path.display()
        ))
    })?;
    if !meta.is_file() {
        return Err(NeovegError::InvalidInput(format!(
            "caminho '{}' não é um arquivo de script válido",
            script_path.display()
        )));
    }
    let is_dll = script_path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("dll"));
    if is_dll {
        if meta.len() > MAX_DLL_BYTES {
            return Err(NeovegError::InvalidInput(format!(
                "assembly '{}' excede o limite de {} MiB",
                script_path.display(),
                MAX_DLL_BYTES / (1024 * 1024)
            )));
        }
        vegas_cs::run_cs_script_impl(
            script_path,
            None,
            session,
            &mut host,
            &mut messages,
            options,
        )?;
        return Ok(messages);
    }

    if meta.len() > MAX_SCRIPT_BYTES {
        return Err(NeovegError::InvalidInput(format!(
            "script '{}' excede o limite de {} MiB",
            script_path.display(),
            MAX_SCRIPT_BYTES / (1024 * 1024)
        )));
    }
    let source = std::fs::read_to_string(script_path).map_err(|e| {
        NeovegError::Io(format!(
            "erro ao ler o script {}: {e}",
            script_path.display()
        ))
    })?;
    if source.contains('\0') {
        return Err(NeovegError::InvalidInput(format!(
            "script '{}' contém byte nulo inválido",
            script_path.display()
        )));
    }

    vegas_cs::run_cs_script_impl(
        script_path,
        Some(&source),
        session,
        &mut host,
        &mut messages,
        options,
    )?;
    Ok(messages)
}

/// Executa um script C# (`.cs`) ou assembly pré-compilado (`.dll`) no `ScriptContext`.
#[forbid(unsafe_code)]
pub fn run_cs_script(script_path: &Path, ctx: &mut ScriptContext) -> Result<(), NeovegError> {
    let msgs = run_cs_script_on_session(script_path, &mut ctx.session)?;
    ctx.messages.extend(msgs);
    Ok(())
}

/// Executa um comando da Tabela Única via automação headless/CLI.
#[forbid(unsafe_code)]
pub fn run_command_headless(
    command_id: &str,
    project_path: Option<&Path>,
    save_path: Option<&Path>,
) -> Result<String, String> {
    run_command_headless_in(
        command_id,
        project_path,
        save_path,
        neoveg_common::Language::PtBr,
    )
}

/// Versão localizada de [`run_command_headless`].
#[forbid(unsafe_code)]
pub fn run_command_headless_in(
    command_id: &str,
    project_path: Option<&Path>,
    save_path: Option<&Path>,
    lang: neoveg_common::Language,
) -> Result<String, String> {
    let project = match project_path {
        Some(p) => Project::load_file(p)?.0,
        None => Project::new_default(),
    };
    let mut ctx = ScriptContext::new_in(project, lang);
    ctx.session.path = project_path.map(Path::to_path_buf);
    let outcome = ctx.execute(command_id)?;
    if let Some(out) = save_path {
        ctx.session.project.save_file(out)?;
    }
    Ok(format!(
        "Comando '{command_id}' executado ({outcome:?}). Trilhas: {}, mídia: {}, marcadores: {}.",
        ctx.session.project.tracks.len(),
        ctx.session.project.media.len(),
        ctx.session.project.markers.len(),
    ))
}

/// Lista todos os comandos disponíveis na Tabela Única no idioma solicitado.
#[forbid(unsafe_code)]
pub fn list_commands_in(
    overrides: &HashMap<String, Option<String>>,
    lang: neoveg_common::Language,
) -> Vec<(&'static str, String, &'static str, Option<String>)> {
    COMMANDS
        .iter()
        .map(|c| {
            (
                c.id,
                c.menu_path_in(lang),
                c.label_in(lang),
                resolved_shortcut(c, overrides).map(|s| s.format_in(lang)),
            )
        })
        .collect()
}

/// Lista todos os comandos disponíveis na Tabela Única (para CLI/documentação).
#[forbid(unsafe_code)]
pub fn list_commands(
    overrides: &HashMap<String, Option<String>>,
) -> Vec<(&'static str, &'static str, &'static str, Option<String>)> {
    COMMANDS
        .iter()
        .map(|c| {
            (
                c.id,
                c.menu_path,
                c.label,
                resolved_shortcut(c, overrides).map(|s| s.format()),
            )
        })
        .collect()
}

#[forbid(unsafe_code)]
#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_cs_path(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("neoveg_script_{tag}_{}.cs", std::process::id()))
    }

    #[test]
    fn script_inexistente_retorna_erro_sem_panico() {
        let p = temp_cs_path("inexistente");
        let _ = std::fs::remove_file(&p);
        let mut ctx = ScriptContext::new(Project::new_default());
        let err = run_cs_script(&p, &mut ctx).unwrap_err();
        assert!(matches!(err, NeovegError::Io(_)));
    }

    #[test]
    fn script_nulo_rejeitado_sem_panico() {
        let p = temp_cs_path("nulo");
        std::fs::write(&p, b"using ScriptPortal.Vegas;\0public class EntryPoint {}").unwrap();
        let mut ctx = ScriptContext::new(Project::new_default());
        let err = run_cs_script(&p, &mut ctx).unwrap_err();
        let _ = std::fs::remove_file(&p);
        assert!(matches!(err, NeovegError::InvalidInput(_)));
    }

    #[test]
    fn script_cs_sintaxe_invalida_retorna_erro_sem_panico() {
        let p = temp_cs_path("sintaxe_quebrada");
        std::fs::write(
            &p,
            "using ScriptPortal.Vegas;\npublic class EntryPoint { invalid C# syntax ??? }\n",
        )
        .unwrap();
        let mut ctx = ScriptContext::new(Project::new_default());
        let err = run_cs_script(&p, &mut ctx).unwrap_err();
        let _ = std::fs::remove_file(&p);
        assert!(
            matches!(
                err,
                NeovegError::InvalidInput(_) | NeovegError::Unsupported(_)
            ),
            "erro inesperado: {err:?}"
        );
    }

    #[test]
    fn script_cs_excecao_hostil_retorna_erro_sem_panico() {
        let Ok(env) = find_dotnet_env() else {
            return;
        };
        if !env.has_sdk {
            return;
        }
        let p = temp_cs_path("excecao_hostil");
        std::fs::write(
            &p,
            r#"using System;
using ScriptPortal.Vegas;

public class EntryPoint
{
    public void FromVegas(Vegas vegas)
    {
        throw new InvalidOperationException("entrada hostil simulada");
    }
}
"#,
        )
        .unwrap();
        let mut ctx = ScriptContext::new(Project::new_default());
        let err = run_cs_script(&p, &mut ctx).unwrap_err();
        let _ = std::fs::remove_file(&p);
        assert!(
            matches!(err, NeovegError::InvalidInput(ref msg) if msg.contains("InvalidOperationException")),
            "esperava InvalidOperationException controlada, obtive: {err:?}"
        );
    }

    #[test]
    fn script_cs_executa_via_netcorehost_e_aplica_mutacoes() {
        let Ok(env) = find_dotnet_env() else {
            return;
        };
        if !env.has_sdk {
            return;
        }
        let p = temp_cs_path("valido");
        std::fs::write(
            &p,
            r#"using ScriptPortal.Vegas;

public class EntryPoint
{
    public void FromVegas(Vegas vegas)
    {
        vegas.AddVideoTrack("Cor");
        vegas.AddAudioBus("FX Verb");
        vegas.AddMarker(1.5, "Intro");
        vegas.Transport.CursorPosition = Timecode.FromSeconds(2.0);
        vegas.RunCommand("insert.marker");
        vegas.ShowMessage("OK-Bridge");
    }
}
"#,
        )
        .unwrap();
        let mut ctx = ScriptContext::new(Project::new_default());
        let base_tracks = ctx.session.project.tracks.len();
        run_cs_script(&p, &mut ctx).unwrap();
        let _ = std::fs::remove_file(&p);

        assert_eq!(ctx.session.project.tracks.len(), base_tracks + 1);
        assert_eq!(ctx.session.project.tracks.last().unwrap().name, "Cor");
        assert!(ctx
            .session
            .project
            .audio_buses
            .iter()
            .any(|b| b.name == "FX Verb"));
        assert!(ctx
            .session
            .project
            .markers
            .iter()
            .any(|m| m.label == "Intro"));
        assert_eq!(ctx.session.project.markers.len(), 2);
        assert!(ctx.session.cursor > neoveg_engine::time::Ticks::ZERO);
        assert_eq!(ctx.messages, vec!["OK-Bridge".to_string()]);

        // Todo o script é agrupado em um único passo atômico de Desfazer.
        ctx.execute("edit.undo").unwrap();
        assert_eq!(ctx.session.project.tracks.len(), base_tracks);
        assert_eq!(ctx.session.project.markers.len(), 0);
        assert!(!ctx
            .session
            .project
            .audio_buses
            .iter()
            .any(|b| b.name == "FX Verb"));

        ctx.execute("edit.redo").unwrap();
        assert_eq!(ctx.session.project.tracks.len(), base_tracks + 1);
        assert_eq!(ctx.session.project.markers.len(), 2);
    }

    #[test]
    fn script_cs_falha_em_comando_faz_rollback_atomico() {
        let Ok(env) = find_dotnet_env() else {
            return;
        };
        if !env.has_sdk {
            return;
        }
        let p = temp_cs_path("rollback");
        std::fs::write(
            &p,
            r#"using ScriptPortal.Vegas;

public class EntryPoint
{
    public void FromVegas(Vegas vegas)
    {
        vegas.AddVideoTrack("NaoDevePermanecer");
        vegas.AddMarker(3.0, "Orfao");
        vegas.RunCommand("comando.inexistente");
    }
}
"#,
        )
        .unwrap();
        let mut ctx = ScriptContext::new(Project::new_default());
        let base_tracks = ctx.session.project.tracks.len();
        let err = run_cs_script(&p, &mut ctx).unwrap_err();
        let _ = std::fs::remove_file(&p);

        assert!(matches!(err, NeovegError::InvalidInput(_)), "erro: {err:?}");
        assert_eq!(ctx.session.project.tracks.len(), base_tracks);
        assert!(ctx.session.project.markers.is_empty());
        assert!(!ctx.session.can_undo());
        assert!(!ctx.session.dirty);
    }

    #[test]
    fn script_cs_exceder_limite_26_barramentos_falha_atomicamente() {
        let Ok(env) = find_dotnet_env() else {
            return;
        };
        if !env.has_sdk {
            return;
        }
        let p = temp_cs_path("bus_limit");
        std::fs::write(
            &p,
            r#"using ScriptPortal.Vegas;

public class EntryPoint
{
    public void FromVegas(Vegas vegas)
    {
        for (int i = 0; i < 27; i++)
        {
            vegas.AddAudioBus($"Extra {i}");
        }
    }
}
"#,
        )
        .unwrap();
        let mut ctx = ScriptContext::new(Project::new_default());
        let orig_buses = ctx.session.project.audio_buses.len();
        let err = run_cs_script(&p, &mut ctx).unwrap_err();
        let _ = std::fs::remove_file(&p);

        assert!(
            matches!(err, NeovegError::InvalidInput(ref msg) if msg.contains("26")),
            "esperava erro de limite de 26 barramentos, obtive: {err:?}"
        );
        assert_eq!(ctx.session.project.audio_buses.len(), orig_buses);
    }

    #[test]
    fn script_dll_hostil_rejeitado_sem_panico() {
        let dir = std::env::temp_dir().join(format!("neoveg_bad_dll_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let p_text = dir.join("lixo.dll");
        std::fs::write(&p_text, b"isto nao e uma dll valida").unwrap();
        let mut ctx = ScriptContext::new(Project::new_default());
        assert!(matches!(
            run_cs_script(&p_text, &mut ctx).unwrap_err(),
            NeovegError::InvalidInput(_)
        ));

        let p_mz = dir.join("truncada.dll");
        let mut mz_buf = vec![0u8; 256];
        mz_buf[0] = b'M';
        mz_buf[1] = b'Z';
        mz_buf[60..64].copy_from_slice(&0x80u32.to_le_bytes());
        mz_buf[0x80..0x84].copy_from_slice(b"PE\0\0");
        std::fs::write(&p_mz, &mz_buf).unwrap();
        assert!(matches!(
            run_cs_script(&p_mz, &mut ctx).unwrap_err(),
            NeovegError::InvalidInput(_)
        ));

        // Cabeçalho PE32 + diretório CLR válidos em tamanho, porém metadados CLR nulos/corrompidos.
        let Ok(env) = find_dotnet_env() else {
            let _ = std::fs::remove_dir_all(&dir);
            return;
        };
        if !env.has_sdk {
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        let p_corrupt_clr = dir.join("corrompida_clr.dll");
        let mut fake_clr = vec![0u8; 1024];
        fake_clr[0] = b'M';
        fake_clr[1] = b'Z';
        fake_clr[60..64].copy_from_slice(&0x80u32.to_le_bytes());
        let pe = 0x80usize;
        fake_clr[pe..pe + 4].copy_from_slice(b"PE\0\0");
        fake_clr[pe + 20..pe + 22].copy_from_slice(&224u16.to_le_bytes());
        fake_clr[pe + 24..pe + 26].copy_from_slice(&0x010bu16.to_le_bytes());
        fake_clr[pe + 24 + 92..pe + 24 + 96].copy_from_slice(&16u32.to_le_bytes());
        fake_clr[pe + 24 + 208..pe + 24 + 212].copy_from_slice(&0x2000u32.to_le_bytes());
        fake_clr[pe + 24 + 212..pe + 24 + 216].copy_from_slice(&72u32.to_le_bytes());
        std::fs::write(&p_corrupt_clr, &fake_clr).unwrap();

        let err_corrupt = run_cs_script(&p_corrupt_clr, &mut ctx).unwrap_err();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            matches!(
                err_corrupt,
                NeovegError::InvalidInput(_) | NeovegError::Internal(_)
            ),
            "esperava falha controlada para CLR corrompida, obtive: {err_corrupt:?}"
        );
    }

    #[test]
    fn script_cs_do_vegas_13_com_sony_vegas_executa() {
        let Ok(env) = find_dotnet_env() else {
            return;
        };
        if !env.has_sdk {
            return;
        }
        let p = temp_cs_path("sony_vegas");
        std::fs::write(
            &p,
            r#"using System;
using Sony.Vegas;

public class EntryPoint
{
    public void FromVegas(Vegas vegas)
    {
        Sony.Vegas.Marker m = vegas.Project.AddMarker(1.5, "Sony.Vegas");
        vegas.ShowMessage(m == null ? "sem marcador" : "SONY-OK");
    }
}
"#,
        )
        .unwrap();
        let mut ctx = ScriptContext::new(Project::new_default());
        run_cs_script(&p, &mut ctx).unwrap();
        assert!(ctx
            .session
            .project
            .markers
            .iter()
            .any(|m| m.label == "Sony.Vegas"));
        assert_eq!(ctx.messages, vec!["SONY-OK".to_string()]);
        let _ = std::fs::remove_file(&p);
    }

    /// `csc` do .NET Framework 4 que vem no Windows.
    #[cfg(windows)]
    fn net_framework_csc() -> Option<PathBuf> {
        let windir = std::env::var_os("WINDIR")?;
        let csc = PathBuf::from(windir).join(r"Microsoft.NET\Framework64\v4.0.30319\csc.exe");
        csc.is_file().then_some(csc)
    }

    #[cfg(windows)]
    fn csc_library(csc: &Path, out: &Path, src: &Path, refs: &[&Path]) {
        let mut cmd = std::process::Command::new(csc);
        cmd.arg("/nologo")
            .arg("/target:library")
            .arg(format!("/out:{}", out.display()));
        for r in refs {
            cmd.arg(format!("/r:{}", r.display()));
        }
        let o = cmd.arg(src).output().unwrap();
        assert!(
            o.status.success(),
            "csc: {}",
            String::from_utf8_lossy(&o.stdout)
        );
    }

    /// `.dll` compilada para o .NET Framework 4 contra um `ScriptPortal.Vegas.dll`
    /// mínimo, como uma `.dll` feita para o VEGAS: roda no .NET moderno do Neoveg,
    /// com a referência levada para a API de sala limpa.
    #[cfg(windows)]
    #[test]
    fn dll_do_net_framework_48_executa_no_host() {
        let (Ok(env), Some(csc)) = (find_dotnet_env(), net_framework_csc()) else {
            return;
        };
        if !env.has_sdk {
            return;
        }
        let dir = std::env::temp_dir().join(format!("neoveg_net48_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // só as assinaturas que o script usa; o host liga a referência à API de verdade
        let stub = dir.join("stub.cs");
        std::fs::write(
            &stub,
            r#"namespace ScriptPortal.Vegas {
  public sealed class Marker {}
  public class VideoTrack {}
  public sealed class Project {
    public VideoTrack AddVideoTrack(string name) { return null; }
    public Marker AddMarker(double seconds, string label) { return null; }
  }
  public sealed class Vegas {
    public Project Project { get { return null; } }
    public void ShowMessage(string message) {}
  }
}
"#,
        )
        .unwrap();
        let api = dir.join("ScriptPortal.Vegas.dll");
        csc_library(&csc, &api, &stub, &[]);
        let script = dir.join("script.cs");
        std::fs::write(
            &script,
            r#"using ScriptPortal.Vegas;
public class EntryPoint {
  public void FromVegas(Vegas vegas) {
    vegas.Project.AddVideoTrack("ViaNet48");
    vegas.Project.AddMarker(1.5, "MarcoNet48");
    vegas.ShowMessage("NET48-" + System.Environment.Version.Major);
  }
}
"#,
        )
        .unwrap();
        let dll = dir.join("Net48Script.dll");
        csc_library(&csc, &dll, &script, &[&api]);

        let mut ctx = ScriptContext::new(Project::new_default());
        let base_tracks = ctx.session.project.tracks.len();
        run_cs_script(&dll, &mut ctx).unwrap();
        assert_eq!(ctx.session.project.tracks.len(), base_tracks + 1);
        assert_eq!(ctx.session.project.tracks.last().unwrap().name, "ViaNet48");
        assert!(ctx
            .session
            .project
            .markers
            .iter()
            .any(|m| m.label == "MarcoNet48"));
        assert_eq!(ctx.messages.len(), 1);
        assert!(ctx.messages[0].starts_with("NET48-"), "{:?}", ctx.messages);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `.dll` compilada para o VEGAS chama `Tracks Project.get_Tracks()` pelo tipo
    /// exato, e acha a própria pasta por `Assembly.Location`; depois do script o
    /// arquivo não fica preso.
    #[cfg(windows)]
    #[test]
    fn dll_do_vegas_usa_colecoes_nomeadas_e_acha_a_propria_pasta() {
        let (Ok(env), Some(csc)) = (find_dotnet_env(), net_framework_csc()) else {
            return;
        };
        if !env.has_sdk {
            return;
        }
        let dir = std::env::temp_dir().join(format!("neoveg_bincompat_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let stub = dir.join("stub.cs");
        std::fs::write(
            &stub,
            r#"namespace ScriptPortal.Vegas {
  public class Track {}
  public sealed class Marker {}
  public class BaseList<T> : System.Collections.Generic.List<T> {}
  public sealed class Tracks : BaseList<Track> {}
  public sealed class Markers : BaseList<Marker> {}
  public class VideoProperties { public int Width { get { return 0; } } }
  public sealed class ProjectVideoProperties : VideoProperties {}
  public sealed class Project {
    public Tracks Tracks { get { return null; } }
    public Markers Markers { get { return null; } }
    public ProjectVideoProperties Video { get { return null; } }
  }
  public sealed class Vegas {
    public Project Project { get { return null; } }
    public void ShowMessage(string message) {}
  }
}
"#,
        )
        .unwrap();
        let api = dir.join("ScriptPortal.Vegas.dll");
        csc_library(&csc, &api, &stub, &[]);
        let script = dir.join("script.cs");
        std::fs::write(
            &script,
            r#"using ScriptPortal.Vegas;
public class EntryPoint {
  public void FromVegas(Vegas vegas) {
    string here = System.IO.Path.GetDirectoryName(System.Reflection.Assembly.GetExecutingAssembly().Location);
    vegas.ShowMessage("T=" + vegas.Project.Tracks.Count + " M=" + vegas.Project.Markers.Count
      + " W=" + (vegas.Project.Video.Width > 0) + " D=" + System.IO.Path.GetFileName(here));
  }
}
"#,
        )
        .unwrap();
        let dll = dir.join("BinCompat.dll");
        csc_library(&csc, &dll, &script, &[&api]);

        let mut ctx = ScriptContext::new(Project::new_default());
        let tracks = ctx.session.project.tracks.len();
        run_cs_script(&dll, &mut ctx).unwrap();
        let folder = dir.file_name().unwrap().to_string_lossy().to_string();
        assert_eq!(
            ctx.messages,
            vec![format!("T={tracks} M=0 W=True D={folder}")]
        );
        // o contexto do script foi descarregado: a pasta sai inteira
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Extensão (`ICustomCommandModule`) compilada para o .NET Framework 4: carrega
    /// uma vez, registra comandos (com submenu) e cada comando roda sobre o
    /// estado atual do projeto, como um passo de desfazer.
    #[cfg(windows)]
    #[test]
    fn extensao_registra_comandos_e_roda_sobre_o_projeto_atual() {
        let (Ok(env), Some(csc)) = (find_dotnet_env(), net_framework_csc()) else {
            return;
        };
        if !env.has_sdk {
            return;
        }
        let dir = std::env::temp_dir().join(format!("neoveg_ext_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let stub = dir.join("stub.cs");
        std::fs::write(
            &stub,
            r#"namespace ScriptPortal.Vegas {
  public enum CommandCategory { File, Edit, View, Insert, Tools, Options, Help }
  public sealed class Marker {}
  public sealed class Project { public Marker AddMarker(double seconds, string label) { return null; } }
  public sealed class Vegas {
    public Project Project { get { return null; } }
    public void ShowMessage(string message) {}
  }
  public interface ICustomCommandModule {
    void InitializeModule(Vegas vegas);
    System.Collections.ICollection GetCustomCommands();
  }
  public class CustomCommand {
    public CustomCommand(CommandCategory category, string name) {}
    public string DisplayName { get { return null; } set {} }
    public bool AddChild(CustomCommand child) { return true; }
    public event System.EventHandler Invoked;
  }
}
"#,
        )
        .unwrap();
        let api = dir.join("ScriptPortal.Vegas.dll");
        csc_library(&csc, &api, &stub, &[]);
        let src = dir.join("ext.cs");
        std::fs::write(
            &src,
            r#"using ScriptPortal.Vegas;
public class MarkerExtension : ICustomCommandModule {
  private Vegas vegas;
  private int runs;
  public void InitializeModule(Vegas v) { vegas = v; }
  public System.Collections.ICollection GetCustomCommands() {
    var cmd = new CustomCommand(CommandCategory.Tools, "AddMark");
    cmd.DisplayName = "Adicionar marcador";
    cmd.Invoked += (s, e) => {
      runs++;
      vegas.Project.AddMarker(runs, "PelaExtensao" + runs);
      vegas.ShowMessage("run " + runs);
    };
    cmd.AddChild(new CustomCommand(CommandCategory.Tools, "Sub"));
    return new CustomCommand[] { cmd };
  }
}
"#,
        )
        .unwrap();
        let ext_dir = dir.join("extensions").join("MarkerExtension");
        std::fs::create_dir_all(&ext_dir).unwrap();
        let dll = ext_dir.join("MarkerExtension.dll");
        csc_library(&csc, &dll, &src, &[&api]);

        let files = find_extension_files(&[dir.join("extensions")]);
        assert_eq!(files, vec![dll.clone()]);
        let mut ctx = ScriptContext::new(Project::new_default());
        let loaded = load_extensions(&files, &ctx.session).unwrap();
        assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
        let ours: Vec<_> = loaded
            .commands
            .iter()
            .filter(|c| c.extension == "MarkerExtension")
            .collect();
        assert_eq!(ours.len(), 2);
        assert_eq!(ours[0].display_name, "Adicionar marcador");
        assert_eq!(ours[0].category, "Tools");
        assert_eq!(ours[1].parent.as_deref(), Some(ours[0].id.as_str()));
        let id = ours[0].id.clone();

        // duas execuções: a extensão guarda estado e vê o projeto atual
        let opts = ScriptRunOptions::default();
        for _ in 0..2 {
            run_extension_command(
                &id,
                &mut ctx.session,
                &mut ctx.host,
                &mut ctx.messages,
                &opts,
            )
            .unwrap();
        }
        let labels: Vec<_> = ctx
            .session
            .project
            .markers
            .iter()
            .map(|m| m.label.clone())
            .collect();
        assert_eq!(labels, vec!["PelaExtensao1", "PelaExtensao2"]);
        assert_eq!(ctx.messages, vec!["run 1".to_string(), "run 2".to_string()]);
        assert_eq!(
            ctx.session.undo.len(),
            2,
            "um passo de desfazer por comando"
        );

        // carregar de novo não duplica os comandos
        let again = load_extensions(&files, &ctx.session).unwrap();
        assert_eq!(
            again
                .commands
                .iter()
                .filter(|c| c.extension == "MarkerExtension")
                .count(),
            2
        );
        let err = run_extension_command(
            "ext.99999",
            &mut ctx.session,
            &mut ctx.host,
            &mut ctx.messages,
            &opts,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("desconhecido"), "{err}");
    }

    /// `CustomCommand` com os membros da Scripting API Summary, numa `.dll` do
    /// .NET Framework 4 (o VPFlow e o VPConsole usam): `AddChild` devolve
    /// `Boolean`, `MenuItemName` vira o rótulo do menu e um módulo sem
    /// construtor público sem parâmetros é ignorado, como no VEGAS.
    #[cfg(windows)]
    #[test]
    fn extensao_usa_os_membros_de_custom_command() {
        let (Ok(env), Some(csc)) = (find_dotnet_env(), net_framework_csc()) else {
            return;
        };
        if !env.has_sdk {
            return;
        }
        let dir = std::env::temp_dir().join(format!("neoveg_extcc_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let stub = dir.join("stub.cs");
        std::fs::write(
            &stub,
            r#"namespace ScriptPortal.Vegas {
  public enum CommandCategory { File, Edit, View, Insert, Tools, Options, Help }
  public sealed class Vegas {}
  public interface ICustomCommandModule {
    void InitializeModule(Vegas vegas);
    System.Collections.ICollection GetCustomCommands();
  }
  public class CustomCommand {
    public CustomCommand(CommandCategory category, string name) {}
    public string MenuItemName { get { return null; } set {} }
    public bool CanAddToToolbar { get { return false; } set {} }
    public bool CanAddToMenu { get { return false; } set {} }
    public string MenuSelectMessage { get { return null; } set {} }
    public uint ID { get { return 0; } }
    public CustomCommand Parent { get { return null; } }
    public bool AddChild(CustomCommand child) { return true; }
    public bool HasChildren() { return false; }
  }
}
"#,
        )
        .unwrap();
        let api = dir.join("ScriptPortal.Vegas.dll");
        csc_library(&csc, &api, &stub, &[]);
        let src = dir.join("cc.cs");
        std::fs::write(
            &src,
            r#"using ScriptPortal.Vegas;
public class CcModule : ICustomCommandModule {
  public void InitializeModule(Vegas v) {}
  public System.Collections.ICollection GetCustomCommands() {
    var root = new CustomCommand(CommandCategory.View, "CcRoot");
    root.MenuItemName = "Rotulo do menu";
    root.CanAddToToolbar = false;
    root.MenuSelectMessage = "dica";
    var child = new CustomCommand(CommandCategory.View, "CcChild");
    if (!root.AddChild(child) || root.AddChild(child) || !root.HasChildren() || child.Parent != root)
      throw new System.Exception("AddChild");
    return new CustomCommand[] { root };
  }
}
// sem construtor público sem parâmetros: o VEGAS não cria; o Neoveg também não
public class SemConstrutor : ICustomCommandModule {
  public SemConstrutor(int x) { throw new System.Exception("não devia ser criado"); }
  public void InitializeModule(Vegas v) {}
  public System.Collections.ICollection GetCustomCommands() { return null; }
}
"#,
        )
        .unwrap();
        let dll = dir.join("CcExtension.dll");
        csc_library(&csc, &dll, &src, &[&api]);
        let ctx = ScriptContext::new(Project::new_default());
        let loaded = load_extensions(&[dll], &ctx.session).unwrap();
        assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
        let ours: Vec<_> = loaded
            .commands
            .iter()
            .filter(|c| c.extension == "CcExtension")
            .collect();
        assert_eq!(ours.len(), 2);
        assert_eq!(ours[0].display_name, "Rotulo do menu");
        assert_eq!(ours[1].parent.as_deref(), Some(ours[0].id.as_str()));
    }

    /// As extensões que vêm com o Neoveg (pasta `extensions/` do repositório)
    /// compilam contra a ponte e carregam; Capítulos do YouTube e Lista de mídia
    /// para entrega geram os arquivos certos sobre um projeto de teste.
    #[test]
    fn extensoes_de_fabrica_compilam_e_funcionam() {
        use neoveg_engine::model::Marker;
        use neoveg_engine::time::Ticks;
        let Ok(env) = find_dotnet_env() else {
            return;
        };
        if !env.has_sdk {
            return;
        }
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extensions");
        let found = find_source_extensions(&repo);
        let ids: Vec<_> = found.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "capitulos-do-youtube",
                "lista-de-midia-para-entrega",
                "resumo-do-projeto"
            ]
        );
        let dlls: Vec<PathBuf> = found
            .iter()
            .map(|(id, m)| build_source_extension(id, m).unwrap_or_else(|e| panic!("{id}: {e}")))
            .collect();

        let dir = std::env::temp_dir().join(format!("neoveg_fabrica_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut p = projeto_com_takes();
        for (s, label) in [(90, "Primeiro"), (3725, "Depois de uma hora")] {
            p.markers.push(Marker {
                id: neoveg_engine::model::new_id(),
                t: Ticks::from_secs_i64(s),
                label: label.into(),
                ..Default::default()
            });
        }
        let mut ctx = ScriptContext::new(p);
        ctx.session.path = Some(dir.join("filme.neoveg"));
        let loaded = load_extensions(&dlls, &ctx.session).unwrap();
        assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
        let id_of = |name: &str| {
            loaded
                .commands
                .iter()
                .find(|c| c.name == name)
                .map(|c| c.id.clone())
                .unwrap_or_else(|| panic!("comando {name}"))
        };
        assert!(loaded.commands.iter().any(|c| c.name == "ResumoDoProjeto"));
        for name in ["CapitulosDoYoutube", "ListaDeMidiaParaEntrega"] {
            run_extension_command(
                &id_of(name),
                &mut ctx.session,
                &mut ctx.host,
                &mut ctx.messages,
                &ScriptRunOptions::default(),
            )
            .unwrap();
        }
        let caps = std::fs::read_to_string(dir.join("filme - capitulos.txt")).unwrap();
        assert_eq!(
            caps,
            "0:00 Início\n1:30 Primeiro\n1:02:05 Depois de uma hora\n"
        );
        let csv = std::fs::read_to_string(dir.join("filme - midia.csv")).unwrap();
        let lines: Vec<_> = csv.trim_start_matches('\u{feff}').lines().collect();
        assert_eq!(
            lines[0],
            "Arquivo;Caminho;Duração;Usos;Primeiro uso;Offline"
        );
        assert!(lines.len() >= 2, "{csv}");
        assert!(
            lines.iter().any(|l| l.starts_with("a.avi;a.avi;0:01:00;")),
            "{csv}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Extensões que vêm com o Neoveg: cada subpasta com `extensao.json` da
    /// pasta de extensões, com o nome da subpasta como id; o resto é ignorado.
    #[test]
    fn acha_as_extensoes_em_codigo_fonte_da_pasta() {
        let dir = std::env::temp_dir().join(format!("neoveg_extfind_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for d in ["b-ext", "a-ext", "sem-manifesto"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        std::fs::write(dir.join("a-ext").join("extensao.json"), "{}").unwrap();
        std::fs::write(dir.join("b-ext").join("extensao.json"), "{}").unwrap();
        std::fs::write(dir.join("solta.json"), "{}").unwrap();
        let found = find_source_extensions(&dir);
        assert_eq!(
            found,
            vec![
                ("a-ext".to_string(), dir.join("a-ext").join("extensao.json")),
                ("b-ext".to_string(), dir.join("b-ext").join("extensao.json")),
            ]
        );
        assert!(find_source_extensions(&dir.join("nao-existe")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Manifesto de extensão em código-fonte vem da internet (pacote da loja):
    /// caminhos para fora da pasta, formato desconhecido e arquivos que não são
    /// `.cs` são recusados antes de compilar qualquer coisa.
    #[test]
    fn manifesto_de_extensao_hostil_e_recusado() {
        let dir = std::env::temp_dir().join(format!("neoveg_extman_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("A.cs"), "class A {}").unwrap();
        std::fs::write(dir.join("sub").join("B.cs"), "class B {}").unwrap();
        let m = dir.join("extensao.json");
        let check = |json: &str| {
            std::fs::write(&m, json).unwrap();
            vegas_cs::source_extension_files(&m)
        };
        let ok = check(r#"{"formato":1,"fontes":["A.cs","sub/B.cs"]}"#).unwrap();
        assert_eq!(ok, vec![dir.join("A.cs"), dir.join("sub").join("B.cs")]);
        for bad in [
            r#"{"formato":1,"fontes":["../fora.cs"]}"#,
            r#"{"formato":1,"fontes":["sub\B.cs"]}"#,
            r#"{"formato":1,"fontes":["C:/x.cs"]}"#,
            r#"{"formato":1,"fontes":["A.txt"]}"#,
            r#"{"formato":1,"fontes":[]}"#,
            r#"{"formato":2,"fontes":["A.cs"]}"#,
            r#"{"formato":1,"fontes":["Falta.cs"]}"#,
            r#"não é json"#,
        ] {
            assert!(check(bad).is_err(), "aceitou {bad}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Extensão em código-fonte (pacote `extensao` da loja): compila contra a
    /// ponte, carrega, recebe eventos e roda comandos; a segunda vez usa o cache.
    #[test]
    fn extensao_em_codigo_fonte_compila_e_carrega() {
        let Ok(env) = find_dotnet_env() else {
            return;
        };
        if !env.has_sdk {
            return;
        }
        let dir = std::env::temp_dir().join(format!("neoveg_extsrc_t_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("Fonte.cs"),
            format!(
                r#"using ScriptPortal.Vegas;
public class FonteExt : ICustomCommandModule {{
  private Vegas vegas;
  private int opened;
  public void InitializeModule(Vegas v) {{ vegas = v; v.ProjectOpened += (s, e) => opened++; }}
  public System.Collections.ICollection GetCustomCommands() {{
    var cmd = new CustomCommand(CommandCategory.Tools, "Fonte");
    cmd.Invoked += (s, e) => vegas.Project.AddMarker(2, "Fonte" + opened);
    return new CustomCommand[] {{ cmd }};
  }}
  // muda a cada execução do teste: força compilar de novo
  private const long Run = {};
}}
"#,
                std::process::id()
            ),
        )
        .unwrap();
        let m = dir.join("extensao.json");
        std::fs::write(&m, r#"{"formato":1,"fontes":["Fonte.cs"]}"#).unwrap();
        let dll = build_source_extension("fonte-teste", &m).unwrap();
        assert!(dll.is_file());
        assert_eq!(
            build_source_extension("fonte-teste", &m).unwrap(),
            dll,
            "mesmo conteúdo: cache"
        );
        let mut ctx = ScriptContext::new(Project::new_default());
        let loaded = load_extensions(&[dll], &ctx.session).unwrap();
        assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
        let id = loaded
            .commands
            .iter()
            .find(|c| c.name == "Fonte")
            .map(|c| c.id.clone())
            .unwrap();
        let mut msgs = Vec::new();
        notify_extensions(
            &mut ctx.session,
            &mut ctx.host,
            &[ExtensionEvent::ProjectOpened],
            &mut msgs,
        )
        .unwrap();
        run_extension_command(
            &id,
            &mut ctx.session,
            &mut ctx.host,
            &mut ctx.messages,
            &ScriptRunOptions::default(),
        )
        .unwrap();
        assert!(
            ctx.session
                .project
                .markers
                .iter()
                .any(|m| m.label == "Fonte1"),
            "{:?}",
            ctx.session.project.markers
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Eventos do VEGAS (`Vegas.ProjectOpened`, `MarkersChanged`...) numa extensão
    /// compilada para o .NET Framework 4: chegam na ordem certa, com os
    /// argumentos; o que o inscrito muda entra no projeto (um passo de desfazer);
    /// um inscrito que falha vira mensagem, sem derrubar os outros.
    #[cfg(windows)]
    #[test]
    fn extensao_recebe_os_eventos_do_vegas() {
        use neoveg_engine::model::{Marker, Track, TrackKind};
        let (Ok(env), Some(csc)) = (find_dotnet_env(), net_framework_csc()) else {
            return;
        };
        if !env.has_sdk {
            return;
        }
        let dir = std::env::temp_dir().join(format!("neoveg_extev_t_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let stub = dir.join("stub.cs");
        std::fs::write(
            &stub,
            r#"namespace ScriptPortal.Vegas {
  using System;
  public enum CommandCategory { File, Edit, View, Insert, Tools, Options, Help }
  public enum RenderStatus { Complete, Canceled, Failed, Unknown }
  public sealed class Marker {}
  public sealed class Project { public Marker AddMarker(double seconds, string label) { return null; } }
  public class ProjectOpeningEventArgs : EventArgs { public String ProjectFile; }
  public delegate void ProjectOpeningEventHandler(Object sender, ProjectOpeningEventArgs args);
  public class RenderStatusEventArgs : EventArgs { public RenderStatus Status; public Int32 PercentComplete; public String FilePath; }
  public delegate void RenderStatusEventHandler(Object sender, RenderStatusEventArgs args);
  public sealed class Vegas {
    public Project Project { get { return null; } }
    public void ShowMessage(string message) {}
    public event ProjectOpeningEventHandler ProjectOpening;
    public event EventHandler ProjectOpened;
    public event EventHandler ProjectClosed;
    public event EventHandler AppActivated;
    public event EventHandler TrackCountChanged;
    public event EventHandler MarkersChanged;
    public event RenderStatusEventHandler RenderFinished;
  }
  public interface ICustomCommandModule {
    void InitializeModule(Vegas vegas);
    System.Collections.ICollection GetCustomCommands();
  }
  public class CustomCommand {
    public CustomCommand(CommandCategory category, string name) {}
    public event System.EventHandler Invoked;
  }
}
"#,
        )
        .unwrap();
        let api = dir.join("ScriptPortal.Vegas.dll");
        csc_library(&csc, &api, &stub, &[]);
        let src = dir.join("ev.cs");
        std::fs::write(
            &src,
            r#"using ScriptPortal.Vegas;
public class EventLog : ICustomCommandModule {
  private Vegas vegas;
  private readonly System.Collections.Generic.List<string> log = new System.Collections.Generic.List<string>();
  private bool reacted;
  public void InitializeModule(Vegas v) {
    vegas = v;
    v.ProjectOpening += (s, e) => log.Add("ProjectOpening:" + System.IO.Path.GetFileName(e.ProjectFile));
    v.ProjectClosed += (s, e) => log.Add("ProjectClosed");
    v.ProjectOpened += (s, e) => log.Add("ProjectOpened");
    v.TrackCountChanged += (s, e) => log.Add("TrackCountChanged");
    v.MarkersChanged += (s, e) => {
      log.Add("MarkersChanged");
      // reage uma vez mudando o projeto
      if (!reacted) { reacted = true; vegas.Project.AddMarker(30, "Reagiu"); }
    };
    v.AppActivated += (s, e) => { throw new System.InvalidOperationException("falhou de propósito"); };
    v.AppActivated += (s, e) => log.Add("AppActivated");
    v.RenderFinished += (s, e) => log.Add("RenderFinished:" + e.Status + ":" + e.PercentComplete + ":" + System.IO.Path.GetFileName(e.FilePath));
  }
  public System.Collections.ICollection GetCustomCommands() {
    var cmd = new CustomCommand(CommandCategory.Tools, "ShowLog");
    cmd.Invoked += (s, e) => vegas.ShowMessage(string.Join("|", log.ToArray()));
    return new CustomCommand[] { cmd };
  }
}
"#,
        )
        .unwrap();
        let ext_dir = dir.join("extensions");
        std::fs::create_dir_all(&ext_dir).unwrap();
        let dll = ext_dir.join("EventLog.dll");
        csc_library(&csc, &dll, &src, &[&api]);

        let mut ctx = ScriptContext::new(Project::new_default());
        let loaded = load_extensions(&[dll], &ctx.session).unwrap();
        assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
        let id = loaded
            .commands
            .iter()
            .find(|c| c.extension == "EventLog")
            .map(|c| c.id.clone())
            .unwrap();
        let mut msgs = Vec::new();

        // abrir um projeto: fechado, abrindo (com o arquivo) e aberto; sem eventos de mudança
        let r = notify_extensions(
            &mut ctx.session,
            &mut ctx.host,
            &[
                ExtensionEvent::ProjectOpening(Some(PathBuf::from("C:/x/abrindo.neoveg"))),
                ExtensionEvent::ProjectClosed,
                ExtensionEvent::ProjectOpened,
            ],
            &mut msgs,
        )
        .unwrap();
        assert_eq!(r, ExtensionSync::Idle, "sem janela e sem mudança");

        // o usuário mexe: uma trilha e um marcador novos
        ctx.session
            .project
            .tracks
            .push(Track::new(TrackKind::Audio, "Nova"));
        ctx.session.project.markers.push(Marker {
            id: neoveg_engine::model::new_id(),
            t: neoveg_engine::time::Ticks::from_secs_i64(1),
            label: "DoUsuario".into(),
            ..Default::default()
        });
        let undo_before = ctx.session.undo.len();
        let r = notify_extensions(&mut ctx.session, &mut ctx.host, &[], &mut msgs).unwrap();
        assert_eq!(r, ExtensionSync::Applied, "a reação da extensão entra");
        let labels: Vec<_> = ctx
            .session
            .project
            .markers
            .iter()
            .map(|m| m.label.clone())
            .collect();
        assert!(
            labels.contains(&"DoUsuario".to_string()) && labels.contains(&"Reagiu".to_string()),
            "{labels:?}"
        );
        assert_eq!(ctx.session.undo.len(), undo_before + 1);

        // um inscrito falha: vira mensagem e o seguinte ainda recebe
        let r = notify_extensions(
            &mut ctx.session,
            &mut ctx.host,
            &[ExtensionEvent::AppActivated],
            &mut msgs,
        )
        .unwrap();
        assert_eq!(r, ExtensionSync::Idle);
        assert!(
            msgs.iter()
                .any(|m| m.contains("AppActivated") && m.contains("falhou de propósito")),
            "{msgs:?}"
        );

        let r = notify_extensions(
            &mut ctx.session,
            &mut ctx.host,
            &[ExtensionEvent::RenderFinished {
                path: PathBuf::from("C:/x/saida.mp4"),
                canceled: false,
                error: None,
            }],
            &mut msgs,
        )
        .unwrap();
        assert_eq!(r, ExtensionSync::Idle);

        ctx.messages.clear();
        run_extension_command(
            &id,
            &mut ctx.session,
            &mut ctx.host,
            &mut ctx.messages,
            &ScriptRunOptions::default(),
        )
        .unwrap();
        // a reação da extensão não dispara MarkersChanged de novo (já é a base)
        assert_eq!(
            ctx.messages,
            vec![[
                "ProjectOpening:abrindo.neoveg",
                "ProjectClosed",
                "ProjectOpened",
                "TrackCountChanged",
                "MarkersChanged",
                "AppActivated",
                "RenderFinished:Complete:100:saida.mp4",
            ]
            .join("|")]
        );
    }

    /// Janela de extensão (`DockableControl` + `LoadDockView`): o que ela muda entra
    /// no projeto na sincronização; se o usuário também mexeu desde a última, a
    /// mudança da janela é descartada e a do usuário fica.
    #[cfg(windows)]
    #[test]
    fn janela_de_extensao_sincroniza_e_nao_atropela_o_usuario() {
        use neoveg_engine::model::Marker;
        let (Ok(env), Some(csc)) = (find_dotnet_env(), net_framework_csc()) else {
            return;
        };
        if !env.has_sdk || !env.use_winforms() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("neoveg_dock_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let stub = dir.join("stub.cs");
        std::fs::write(
            &stub,
            r#"namespace ScriptPortal.Vegas {
  public enum CommandCategory { File, Edit, View, Insert, Tools, Options, Help }
  public sealed class Marker {}
  public sealed class Project { public Marker AddMarker(double seconds, string label) { return null; } }
  public class DockableControl : System.Windows.Forms.UserControl { public DockableControl(string internalName) {} }
  public sealed class Vegas {
    public Project Project { get { return null; } }
    public void LoadDockView(DockableControl control) {}
  }
  public interface ICustomCommandModule {
    void InitializeModule(Vegas vegas);
    System.Collections.ICollection GetCustomCommands();
  }
  public class CustomCommand {
    public CustomCommand(CommandCategory category, string name) {}
    public event System.EventHandler Invoked;
  }
}
"#,
        )
        .unwrap();
        let api = dir.join("ScriptPortal.Vegas.dll");
        let forms = PathBuf::from("System.Windows.Forms.dll");
        csc_library(&csc, &api, &stub, &[&forms]);
        let src = dir.join("dock.cs");
        std::fs::write(
            &src,
            r#"using ScriptPortal.Vegas;
public class MarkerPanel : DockableControl {
  private readonly Vegas vegas;
  private int ticks;
  public MarkerPanel(Vegas v) : base("MarkerPanel") { vegas = v; }
  protected override void OnHandleCreated(System.EventArgs e) {
    base.OnHandleCreated(e);
    // a cada 300 ms a janela acrescenta um marcador, como se o usuário clicasse nela
    var t = new System.Windows.Forms.Timer { Interval = 300 };
    t.Tick += (s, a) => { ticks++; if (ticks <= 2) vegas.Project.AddMarker(10 + ticks, "PelaJanela" + ticks); else t.Stop(); };
    t.Start();
  }
}
public class DockExtension : ICustomCommandModule {
  private Vegas vegas;
  public void InitializeModule(Vegas v) { vegas = v; }
  public System.Collections.ICollection GetCustomCommands() {
    var cmd = new CustomCommand(CommandCategory.View, "OpenPanel");
    cmd.Invoked += (s, e) => vegas.LoadDockView(new MarkerPanel(vegas));
    return new CustomCommand[] { cmd };
  }
}
"#,
        )
        .unwrap();
        let ext_dir = dir.join("extensions");
        std::fs::create_dir_all(&ext_dir).unwrap();
        let dll = ext_dir.join("DockExtension.dll");
        csc_library(&csc, &dll, &src, &[&api, &forms]);

        let mut ctx = ScriptContext::new(Project::new_default());
        let loaded = load_extensions(&[dll], &ctx.session).unwrap();
        assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
        let id = loaded
            .commands
            .iter()
            .find(|c| c.extension == "DockExtension")
            .map(|c| c.id.clone())
            .unwrap();
        let opts = ScriptRunOptions::default();
        run_extension_command(
            &id,
            &mut ctx.session,
            &mut ctx.host,
            &mut ctx.messages,
            &opts,
        )
        .unwrap();

        let labels = |p: &Project| {
            p.markers
                .iter()
                .map(|m| m.label.clone())
                .collect::<Vec<_>>()
        };
        // primeira mudança da janela entra
        let mut applied = false;
        for _ in 0..40 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            if sync_extensions(&mut ctx.session, &mut ctx.host, &mut ctx.messages).unwrap()
                == ExtensionSync::Applied
            {
                applied = true;
                break;
            }
        }
        assert!(applied, "a mudança da janela não entrou");
        assert_eq!(labels(&ctx.session.project), vec!["PelaJanela1"]);
        let undo_before = ctx.session.undo.len();

        // o usuário mexe antes da próxima sincronização: a segunda mudança da
        // janela é descartada e a do usuário fica
        ctx.session.project.markers.push(Marker {
            label: "DoUsuario".into(),
            ..Default::default()
        });
        std::thread::sleep(std::time::Duration::from_millis(900));
        let out = sync_extensions(&mut ctx.session, &mut ctx.host, &mut ctx.messages).unwrap();
        assert_eq!(out, ExtensionSync::Conflict);
        assert_eq!(
            labels(&ctx.session.project),
            vec!["PelaJanela1", "DoUsuario"]
        );
        assert_eq!(
            ctx.session.undo.len(),
            undo_before,
            "conflito não cria passo de desfazer"
        );
        // depois do conflito a base é o estado atual: nada pendente
        assert_eq!(
            sync_extensions(&mut ctx.session, &mut ctx.host, &mut ctx.messages).unwrap(),
            ExtensionSync::NoChange
        );
    }

    #[cfg(windows)]
    #[test]
    fn dll_do_vegas_13_com_sony_vegas_da_erro_claro() {
        let (Ok(env), Some(csc)) = (find_dotnet_env(), net_framework_csc()) else {
            return;
        };
        if !env.has_sdk {
            return;
        }
        let dir = std::env::temp_dir().join(format!("neoveg_sony_dll_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let stub = dir.join("stub.cs");
        std::fs::write(
            &stub,
            "namespace Sony.Vegas { public sealed class Vegas { public void ShowMessage(string m) {} } }\n",
        )
        .unwrap();
        let api = dir.join("Sony.Vegas.dll");
        csc_library(&csc, &api, &stub, &[]);
        let script = dir.join("script.cs");
        std::fs::write(
            &script,
            "using Sony.Vegas;\npublic class EntryPoint { public void FromVegas(Vegas vegas) { vegas.ShowMessage(\"x\"); } }\n",
        )
        .unwrap();
        let dll = dir.join("OldScript.dll");
        csc_library(&csc, &dll, &script, &[&api]);
        // o Sony.Vegas.dll ao lado não pode ser carregado como se fosse a API
        let mut ctx = ScriptContext::new(Project::new_default());
        let err = run_cs_script(&dll, &mut ctx).unwrap_err().to_string();
        assert!(err.contains("VEGAS Pro 13"), "{err}");
        assert!(ctx.messages.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn script_dll_externa_compilada_executa_sem_neoveg_bridge() {
        let Ok(env) = find_dotnet_env() else {
            return;
        };
        if !env.has_sdk {
            return;
        }
        let cli = env
            .dotnet_cli
            .as_deref()
            .unwrap_or_else(|| Path::new("dotnet"));
        let dir = std::env::temp_dir().join(format!("neoveg_ext_dll_{}", std::process::id()));
        let src_dir = dir.join("src");
        let out_dir = dir.join("out");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::create_dir_all(&out_dir).unwrap();

        let csproj = format!(
            r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <TargetFramework>{}</TargetFramework>
    <OutputType>Library</OutputType>
    <AssemblyName>CustomUserPlugin</AssemblyName>
    <Nullable>disable</Nullable>
    <UseSharedCompilation>false</UseSharedCompilation>
  </PropertyGroup>
</Project>
"#,
            env.tfm
        );
        std::fs::write(src_dir.join("CustomUserPlugin.csproj"), csproj).unwrap();
        std::fs::write(
            src_dir.join("Plugin.cs"),
            r#"internal class EntryPoint
{
    public void FromVegas(dynamic vegas)
    {
        vegas.Project.AddVideoTrack("ViaDllExterna");
        vegas.Project.AddMarker(2.5, "MarcoDll");
        vegas.ShowMessage("DLL-OK");
    }
}
"#,
        )
        .unwrap();

        let build = std::process::Command::new(cli)
            .arg("build")
            .arg(src_dir.join("CustomUserPlugin.csproj"))
            .arg("-c")
            .arg("Release")
            .arg("--nologo")
            .arg("-nodeReuse:false")
            .arg("-p:UseSharedCompilation=false")
            .arg("-o")
            .arg(&out_dir)
            .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
            .env("DOTNET_NOLOGO", "1")
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "falha ao compilar DLL externa: {}",
            String::from_utf8_lossy(&build.stderr)
        );

        let dll_path = out_dir.join("CustomUserPlugin.dll");
        let mut ctx = ScriptContext::new(Project::new_default());
        let base_tracks = ctx.session.project.tracks.len();
        run_cs_script(&dll_path, &mut ctx).unwrap();

        assert_eq!(ctx.session.project.tracks.len(), base_tracks + 1);
        assert_eq!(
            ctx.session.project.tracks.last().unwrap().name,
            "ViaDllExterna"
        );
        assert!(ctx
            .session
            .project
            .markers
            .iter()
            .any(|m| m.label == "MarcoDll"));
        assert_eq!(ctx.messages, vec!["DLL-OK".to_string()]);

        ctx.execute("edit.undo").unwrap();
        assert_eq!(ctx.session.project.tracks.len(), base_tracks);
        assert!(ctx.session.project.markers.is_empty());

        // Limpa depois de tudo para provar que a DLL não ficou bloqueada em arquivo no Windows.
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn script_cs_main_com_argumentos_executa_sem_panico() {
        let Ok(env) = find_dotnet_env() else {
            return;
        };
        if !env.has_sdk {
            return;
        }
        let p = temp_cs_path("main_args");
        std::fs::write(
            &p,
            r#"public class Program
{
    public static int Main(string[] args)
    {
        return args.Length;
    }
}
"#,
        )
        .unwrap();
        let mut ctx = ScriptContext::new(Project::new_default());
        run_cs_script(&p, &mut ctx).unwrap();
        let _ = std::fs::remove_file(&p);
        assert!(!ctx.session.can_undo());
    }

    #[test]
    fn automacao_headless_despacha_comandos_da_tabela() {
        let mut ctx = ScriptContext::new(Project::new_default());
        ctx.execute("insert.marker").unwrap();
        ctx.execute("insert.track_video").unwrap();
        assert_eq!(ctx.session.project.markers.len(), 1);
        assert_eq!(ctx.session.project.tracks.len(), 3);
        ctx.execute("edit.undo").unwrap();
        assert_eq!(ctx.session.project.tracks.len(), 2);
    }

    /// Projeto com 3 trilhas (V1, A1, V2) e 3 marcadores, para os testes de
    /// alterações em itens existentes.
    fn projeto_com_itens() -> Project {
        use neoveg_engine::model::{Marker, Track, TrackKind};
        let mut p = Project::new_default();
        p.tracks = vec![
            Track::new(TrackKind::Video, "V1"),
            Track::new(TrackKind::Audio, "A1"),
            Track::new(TrackKind::Video, "V2"),
        ];
        p.markers = (0..3)
            .map(|i| Marker {
                id: neoveg_engine::model::new_id(),
                t: neoveg_engine::time::Ticks::from_secs_i64(i + 1),
                label: format!("M{i}"),
                ..Default::default()
            })
            .collect();
        p
    }

    fn roda_script(
        tag: &str,
        corpo: &str,
        p: Project,
    ) -> Option<(ScriptContext, Result<(), NeovegError>)> {
        let env = find_dotnet_env().ok()?;
        if !env.has_sdk {
            return None;
        }
        let path = temp_cs_path(tag);
        let src = format!(
            "using System.Linq;\nusing ScriptPortal.Vegas;\n\npublic class EntryPoint\n{{\n    public void FromVegas(Vegas vegas)\n    {{\n{corpo}\n    }}\n}}\n"
        );
        std::fs::write(&path, src).ok()?;
        let mut ctx = ScriptContext::new(p);
        let r = run_cs_script(&path, &mut ctx);
        let _ = std::fs::remove_file(&path);
        Some((ctx, r))
    }

    /// Antes: renomear trilha, mover/renomear marcador e apagar marcador
    /// "funcionavam" no script mas eram ignorados em silêncio.
    #[test]
    fn script_altera_trilhas_e_marcadores_existentes() {
        let p = projeto_com_itens();
        let ids: Vec<_> = p.tracks.iter().map(|t| t.id).collect();
        let m1_id = p.markers[1].id;
        let m2_t = p.markers[2].t;
        let corpo = r#"
        vegas.Project.Tracks[0].Name = "Câmera";
        vegas.Project.Markers[0].Position = Timecode.FromSeconds(10.0);
        vegas.Project.Markers[1].Label = "Novo rótulo";
        vegas.Project.Markers.RemoveAt(2);"#;
        let Some((ctx, r)) = roda_script("altera", corpo, p) else {
            return;
        };
        r.unwrap();
        let pr = &ctx.session.project;
        assert_eq!(pr.tracks[0].name, "Câmera");
        assert_eq!(
            pr.tracks.iter().map(|t| t.id).collect::<Vec<_>>(),
            ids,
            "ids mantidos"
        );
        assert_eq!(pr.markers.len(), 2, "marcador apagado");
        assert!(pr.markers.iter().all(|m| m.t != m2_t));
        let m0 = pr.markers.iter().find(|m| m.label == "M0").expect("M0");
        assert_eq!(m0.t, neoveg_engine::time::Ticks::from_secs_i64(10));
        let m1 = pr
            .markers
            .iter()
            .find(|m| m.id == m1_id)
            .expect("M1 mantém id");
        assert_eq!(m1.label, "Novo rótulo");
        assert_eq!(
            m1.t,
            neoveg_engine::time::Ticks::from_secs_i64(2),
            "tempo exato mantido"
        );
    }

    /// Antes: apagar e reordenar trilhas era ignorado, e trilha nova entrava
    /// sempre no fim e sem o Mute pedido.
    #[test]
    fn script_apaga_reordena_e_insere_trilhas() {
        let p = projeto_com_itens();
        let (v1, v2) = (p.tracks[0].id, p.tracks[2].id);
        let corpo = r#"
        var t = vegas.Project.Tracks;
        t.RemoveAt(1);
        var v2 = t[1];
        t.RemoveAt(1);
        t.Insert(0, v2);
        var nova = new AudioTrack { Name = "Narração", Mute = true };
        t.Insert(1, nova);"#;
        let Some((ctx, r)) = roda_script("reordena", corpo, p) else {
            return;
        };
        r.unwrap();
        let pr = &ctx.session.project;
        assert_eq!(pr.tracks.len(), 3);
        assert_eq!(pr.tracks[0].id, v2);
        assert_eq!(pr.tracks[1].name, "Narração");
        assert!(pr.tracks[1].mute, "Mute da trilha nova aplicado");
        assert_eq!(pr.tracks[2].id, v1);
        assert!(pr.tracks.iter().all(|t| t.name != "A1"), "A1 apagada");
    }

    /// §3.1: a mesma trilha duas vezes na lista é recusada inteira.
    #[test]
    fn script_com_trilha_repetida_e_rejeitado_sem_mudar_nada() {
        let p = projeto_com_itens();
        let antes: Vec<_> = p.tracks.iter().map(|t| (t.id, t.name.clone())).collect();
        let corpo = r#"
        vegas.Project.Tracks[1].Name = "mudou";
        vegas.Project.Tracks.Add(vegas.Project.Tracks[0]);"#;
        let Some((ctx, r)) = roda_script("repetida", corpo, p) else {
            return;
        };
        assert!(r.is_err());
        let depois: Vec<_> = ctx
            .session
            .project
            .tracks
            .iter()
            .map(|t| (t.id, t.name.clone()))
            .collect();
        assert_eq!(depois, antes);
    }

    /// Um script que só lê não cria passo de Desfazer nem muda o projeto.
    #[test]
    fn script_que_so_le_nao_muda_o_projeto() {
        let p = projeto_com_itens();
        let corpo = r#"
        var n = vegas.Project.Tracks.Count + vegas.Project.Markers.Count;
        vegas.ShowMessage("itens: " + n);"#;
        let Some((ctx, r)) = roda_script("leitura", corpo, p) else {
            return;
        };
        r.unwrap();
        assert!(ctx.session.undo.is_empty());
        assert_eq!(ctx.session.project.tracks.len(), 3);
        assert_eq!(ctx.session.project.markers.len(), 3);
    }

    /// Projeto com V1 (eventos a 0 s e 5 s), A1 (evento a 0 s) e V2 vazia.
    fn projeto_com_eventos() -> Project {
        use neoveg_engine::model::{Event, MediaItem, MediaSource, Track, TrackKind};
        use neoveg_engine::time::Ticks;
        let media = MediaItem {
            id: neoveg_engine::model::new_id(),
            name: "m".into(),
            source: MediaSource::File {
                path: "m.avi".into(),
            },
            duration: Some(Ticks::from_secs_i64(60)),
            has_video: true,
            has_audio: true,
            width: 64,
            height: 36,
            fps: None,
            info: String::new(),
            proxy_path: None,
        };
        let mut v1 = Track::new(TrackKind::Video, "V1");
        v1.events = vec![
            Event::new(&media, Ticks::ZERO, Ticks::from_secs_i64(4)),
            Event::new(&media, Ticks::from_secs_i64(5), Ticks::from_secs_i64(3)),
        ];
        let mut a1 = Track::new(TrackKind::Audio, "A1");
        a1.events = vec![Event::new(&media, Ticks::ZERO, Ticks::from_secs_i64(4))];
        let mut p = Project::new_default();
        p.media = vec![media];
        p.tracks = vec![v1, a1, Track::new(TrackKind::Video, "V2")];
        p
    }

    /// Eventos, cursor e seleção pela API (Scripting API Summary: TrackEvent,
    /// TransportControl, Vegas.Cursor): mover dentro da trilha e para outra
    /// trilha do mesmo tipo, apagar, mudar duração e fades, com tempo exato.
    #[test]
    fn script_edita_eventos_com_tempo_exato() {
        let p = projeto_com_eventos();
        let (e0, e1) = (p.tracks[0].events[0].id, p.tracks[0].events[1].id);
        let a0 = p.tracks[1].events[0].id;
        let corpo = r#"
        var v1 = vegas.Project.Tracks[0];
        var v2 = vegas.Project.Tracks[2];
        var ev = v1.Events[0];
        ev.Start = ev.Start + Timecode.FromFrames(10);
        ev.Length = Timecode.FromSeconds(2);
        ev.FadeIn.Length = Timecode.FromMilliseconds(500);
        ev.Name = "Abertura";
        v1.Events[1].Track = v2;
        vegas.Project.Tracks[1].Events.Clear();"#;
        let Some((ctx, r)) = roda_script("eventos", corpo, p) else {
            return;
        };
        r.unwrap();
        let pr = &ctx.session.project;
        let fps = pr.settings.fps;
        let ev = pr.tracks[0].events.iter().find(|e| e.id == e0).expect("e0");
        assert_eq!(ev.start, fps.frame_to_ticks(10), "10 quadros exatos");
        assert_eq!(ev.length, neoveg_engine::time::Ticks::from_secs_i64(2));
        assert_eq!(
            ev.fade_in.len,
            neoveg_engine::time::Ticks::from_millis_i64(500)
        );
        assert_eq!(ev.name, "Abertura");
        assert_eq!(pr.tracks[0].events.len(), 1);
        assert!(
            pr.tracks[2].events.iter().any(|e| e.id == e1),
            "e1 foi para V2"
        );
        assert!(
            pr.tracks[1].events.iter().all(|e| e.id != a0),
            "evento de áudio apagado"
        );
        assert_eq!(ctx.session.undo.len(), 1, "um passo de Desfazer");
    }

    #[test]
    fn script_evento_em_trilha_de_outro_tipo_e_recusado() {
        let p = projeto_com_eventos();
        let antes = p.tracks[0].events.len();
        let corpo = r#"
        vegas.Project.Tracks[0].Events[0].Track = vegas.Project.Tracks[1];"#;
        let Some((ctx, r)) = roda_script("tipo", corpo, p) else {
            return;
        };
        assert!(r.is_err());
        assert_eq!(ctx.session.project.tracks[0].events.len(), antes);
        assert!(ctx.session.undo.is_empty());
    }

    #[test]
    fn script_evento_repetido_ou_duracao_zero_e_recusado() {
        for (tag, corpo) in [
            (
                "repetido",
                "        vegas.Project.Tracks[2].Events.Add(vegas.Project.Tracks[0].Events[0]);",
            ),
            (
                "zero",
                "        vegas.Project.Tracks[0].Events[0].Length = new Timecode();",
            ),
            (
                "negativo",
                "        vegas.Project.Tracks[0].Events[0].Start = Timecode.FromSeconds(-1);",
            ),
        ] {
            let p = projeto_com_eventos();
            let antes: Vec<_> = p.tracks.iter().map(|t| t.events.len()).collect();
            let Some((ctx, r)) = roda_script(tag, corpo, p) else {
                return;
            };
            assert!(r.is_err(), "{tag} devia ser recusado");
            let depois: Vec<_> = ctx
                .session
                .project
                .tracks
                .iter()
                .map(|t| t.events.len())
                .collect();
            assert_eq!(depois, antes, "{tag}: projeto mudou");
        }
    }

    /// Seleção e cursor não são edição do projeto: sem passo de Desfazer.
    #[test]
    fn script_seleciona_e_move_cursor_sem_desfazer() {
        let p = projeto_com_eventos();
        let e1 = p.tracks[0].events[1].id;
        let corpo = r#"
        vegas.Project.Tracks[0].Events[1].Selected = true;
        // como no FAQ do manual (InsertFileAt): limpa a seleção de trilhas
        // antes de escolher uma, porque marcar uma não desmarca as outras
        foreach (var t in vegas.Project.Tracks) { t.Selected = false; }
        vegas.Project.Tracks[2].Selected = true;
        vegas.Cursor = Timecode.FromSeconds(3);
        vegas.Transport.SelectionStart = Timecode.FromSeconds(1);
        vegas.Transport.SelectionLength = Timecode.FromSeconds(2);"#;
        let Some((ctx, r)) = roda_script("selecao", corpo, p) else {
            return;
        };
        r.unwrap();
        let s = &ctx.session;
        assert!(s.undo.is_empty(), "seleção não cria passo de Desfazer");
        assert!(s.sel_events.contains(&e1) && s.sel_events.len() == 1);
        assert_eq!(s.sel_track, Some(2));
        assert_eq!(s.cursor, neoveg_engine::time::Ticks::from_secs_i64(3));
        assert_eq!(
            s.time_sel,
            Some((
                neoveg_engine::time::Ticks::from_secs_i64(1),
                neoveg_engine::time::Ticks::from_secs_i64(3)
            ))
        );
    }

    /// O Neoveg seleciona uma trilha por vez: com várias, fica a primeira e
    /// o script recebe uma mensagem (não some em silêncio).
    #[test]
    fn script_com_varias_trilhas_selecionadas_avisa() {
        let p = projeto_com_eventos();
        let corpo = r#"
        foreach (var t in vegas.Project.Tracks) { t.Selected = true; }"#;
        let env = match find_dotnet_env() {
            Ok(e) if e.has_sdk => e,
            _ => return,
        };
        let _ = env;
        let path = temp_cs_path("varias");
        let src = format!(
            "using ScriptPortal.Vegas;\npublic class EntryPoint {{ public void FromVegas(Vegas vegas) {{ {corpo} }} }}"
        );
        std::fs::write(&path, src).unwrap();
        let mut session = neoveg_engine::session::EditorSession::new(p);
        let msgs = run_cs_script_on_session(&path, &mut session).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(session.sel_track, Some(0));
        assert!(
            msgs.iter().any(|m| m.contains("uma trilha por vez")),
            "{msgs:?}"
        );
    }

    /// Eventos sem nenhuma mudança mantêm os ticks exatos (sem passar por
    /// milissegundos em ponto flutuante).
    #[test]
    fn script_que_le_eventos_nao_muda_tempo() {
        let mut p = projeto_com_eventos();
        // um início que não é múltiplo de milissegundo
        p.tracks[0].events[0].start = neoveg_engine::time::Ticks::from_raw(1_234_567);
        let antes = p.tracks[0].events[0].start;
        let corpo = r#"
        var total = new Timecode();
        foreach (var ev in vegas.Project.Tracks[0].Events) { total = total + ev.Length; }
        vegas.ShowMessage(total.ToString());"#;
        let Some((ctx, r)) = roda_script("leitura_eventos", corpo, p) else {
            return;
        };
        r.unwrap();
        assert!(ctx.session.undo.is_empty());
        assert_eq!(ctx.session.project.tracks[0].events[0].start, antes);
    }

    /// Projeto com duas mídias de vídeo+áudio (`a.avi`, `b.avi`) e uma só de
    /// áudio (`c.wav`); V1 tem um evento com dois takes (a ativa, b) e A1 um
    /// evento de áudio.
    fn projeto_com_takes() -> Project {
        use neoveg_engine::model::{Event, MediaItem, MediaSource, Take, Track, TrackKind};
        use neoveg_engine::time::Ticks;
        let item = |name: &str, video: bool| MediaItem {
            id: neoveg_engine::model::new_id(),
            name: name.into(),
            source: MediaSource::File { path: name.into() },
            duration: Some(Ticks::from_secs_i64(60)),
            has_video: video,
            has_audio: true,
            width: 64,
            height: 36,
            fps: None,
            info: String::new(),
            proxy_path: None,
        };
        let (a, b, c) = (
            item("a.avi", true),
            item("b.avi", true),
            item("c.wav", false),
        );
        let mut ev = Event::new(&a, Ticks::ZERO, Ticks::from_secs_i64(4));
        neoveg_engine::takes::add_take(
            &mut ev,
            Take {
                media_id: b.id,
                offset: Ticks::from_secs_i64(1),
                name: "B".into(),
            },
            false,
        );
        let mut v1 = Track::new(TrackKind::Video, "V1");
        v1.events = vec![ev];
        let mut a1 = Track::new(TrackKind::Audio, "A1");
        a1.events = vec![Event::new(&c, Ticks::ZERO, Ticks::from_secs_i64(4))];
        let mut p = Project::new_default();
        p.media = vec![a, b, c];
        p.tracks = vec![v1, a1];
        p
    }

    /// Takes, ActiveTake e Take.MediaPath (Scripting API Summary), como nos
    /// scripts que trocam o take ativo de todos os eventos.
    #[test]
    fn script_troca_take_ativo_e_le_a_midia() {
        let p = projeto_com_takes();
        let b = p.media[1].id;
        let id = p.tracks[0].events[0].id;
        let corpo = r#"
        var ev = vegas.Project.Tracks[0].Events[0];
        if (ev.Takes.Count != 2 || !ev.Takes[0].IsActive) throw new System.Exception("takes");
        ev.ActiveTake = ev.Takes[1];
        vegas.ShowMessage(ev.ActiveTake.MediaPath + "|" + ev.ActiveTake.Name + "|" + ev.ActiveTake.Offset.ToMilliseconds());"#;
        let Some((ctx, r)) = roda_script("take_ativo", corpo, p) else {
            return;
        };
        r.unwrap();
        let ev = ctx.session.project.event(id).expect("evento");
        assert_eq!(ev.media_id, b, "o take B ficou ativo");
        assert_eq!(ev.offset, neoveg_engine::time::Ticks::from_secs_i64(1));
        assert_eq!(neoveg_engine::takes::take_count(ev), 2);
        assert_eq!(ctx.session.undo.len(), 1, "um passo de Desfazer");
        assert_eq!(
            ctx.messages.last().map(String::as_str),
            Some("b.avi|B|1000")
        );
    }

    /// Ler mídia e takes não muda nada nem cria passo de Desfazer.
    #[test]
    fn script_que_so_le_media_e_takes_nao_muda_o_projeto() {
        let p = projeto_com_takes();
        let antes = format!("{:?}", p.tracks[0].events[0]);
        let corpo = r#"
        int n = 0;
        foreach (Media m in vegas.Project.MediaPool) { if (m.HasVideo()) n++; }
        var ev = vegas.Project.Tracks[0].Events[0];
        foreach (Take t in ev.Takes) { n += t.Index; }
        vegas.ShowMessage(n + "|" + vegas.Project.MediaPool.Count + "|" + ev.ActiveTake.Media.GetVideoStreamByIndex(0).Width);"#;
        let Some((ctx, r)) = roda_script("le_takes", corpo, p) else {
            return;
        };
        r.unwrap();
        assert!(ctx.session.undo.is_empty());
        assert_eq!(
            format!("{:?}", ctx.session.project.tracks[0].events[0]),
            antes
        );
        assert_eq!(ctx.messages.last().map(String::as_str), Some("3|3|64"));
    }

    /// AddTake com uma mídia achada pelo caminho (Media(path), como nos
    /// scripts que trocam MTS por AVI) e Offset do take ativo.
    #[test]
    fn script_adiciona_take_de_midia_do_projeto() {
        let mut p = projeto_com_takes();
        // só o take A
        neoveg_engine::takes::delete_take(&mut p.tracks[0].events[0], 1);
        let a = p.media[0].id;
        let b = p.media[1].id;
        let id = p.tracks[0].events[0].id;
        let corpo = r#"
        var ev = (VideoEvent)vegas.Project.Tracks[0].Events[0];
        var old = ev.ActiveTake.Offset;
        Media media = new Media("b.avi");
        ev.AddTake(media.GetVideoStreamByIndex(0), true);
        ev.ActiveTake.Offset = old + Timecode.FromSeconds(2);"#;
        let Some((ctx, r)) = roda_script("add_take", corpo, p) else {
            return;
        };
        r.unwrap();
        let ev = ctx.session.project.event(id).expect("evento");
        let list = neoveg_engine::takes::takes(ev);
        assert_eq!(
            list.iter().map(|t| t.media_id).collect::<Vec<_>>(),
            vec![a, b]
        );
        assert_eq!(ev.media_id, b, "o novo take é o ativo");
        assert_eq!(ev.offset, neoveg_engine::time::Ticks::from_secs_i64(2));
    }

    /// Media.IsOffline, Media.ReplaceWith num UndoBlock, TrackEvent.MediaType,
    /// Project.FilePath e SaveProject sem arquivo (API do VEGAS que faltava).
    #[test]
    fn script_troca_midia_offline_com_replace_with() {
        let p = projeto_com_takes();
        let b = p.media[1].id;
        let id = p.tracks[0].events[0].id;
        let corpo = r#"
        var pool = vegas.Project.MediaPool;
        Media a = pool.Find("a.avi");
        Media b = pool.Find("b.avi");
        if (!a.IsOffline()) throw new System.Exception("a.avi deveria estar offline");
        if (a is Subclip) throw new System.Exception("não é subclipe");
        using (new UndoBlock("Trocar mídia"))
        {
            a.ReplaceWith(b);
        }
        var ev = vegas.Project.Tracks[0].Events[0];
        if (ev.MediaType != MediaType.Video) throw new System.Exception("vídeo");
        if (vegas.Project.Tracks[1].Events[0].MediaType != MediaType.Audio) throw new System.Exception("áudio");
        if (ev.ActiveTake.Media != b || ev.ActiveTake.Index != 0) throw new System.Exception("o take ativo continua o primeiro");
        if (vegas.Project.FilePath != "") throw new System.Exception("projeto sem arquivo");
        if (vegas.SaveProject()) throw new System.Exception("sem arquivo não salva");"#;
        let Some((ctx, r)) = roda_script("replace_with", corpo, p) else {
            return;
        };
        r.unwrap();
        let ev = ctx.session.project.event(id).expect("evento");
        let list = neoveg_engine::takes::takes(ev);
        assert_eq!(
            list.iter().map(|t| t.media_id).collect::<Vec<_>>(),
            vec![b, b]
        );
        assert_eq!(ev.media_id, b);
        assert_eq!(
            ev.offset,
            neoveg_engine::time::Ticks::ZERO,
            "offset do take mantido"
        );
        assert_eq!(ctx.session.undo.len(), 1, "um passo de Desfazer");
    }

    /// new Take(stream) + Takes.Add + ActiveTake + Takes.Remove: o take novo
    /// pertence ao evento (Index, IsActive, Length), como no VEGAS.
    #[test]
    fn script_troca_take_manualmente() {
        let p = projeto_com_takes();
        let b = p.media[1].id;
        let id = p.tracks[0].events[0].id;
        let corpo = r#"
        var ev = vegas.Project.Tracks[0].Events[0];
        Take old = ev.ActiveTake;
        Take nt = new Take(vegas.Project.MediaPool.Find("b.avi").GetVideoStreamByIndex(0));
        ev.Takes.Add(nt);
        nt.Offset = Timecode.FromSeconds(3);
        ev.ActiveTake = nt;
        ev.Takes.Remove(old);
        if (nt.Index != 1 || !nt.IsActive || nt.Length != ev.Length) throw new System.Exception("take fora do evento");"#;
        let Some((ctx, r)) = roda_script("take_manual", corpo, p) else {
            return;
        };
        r.unwrap();
        let ev = ctx.session.project.event(id).expect("evento");
        let list = neoveg_engine::takes::takes(ev);
        assert_eq!(
            list.iter().map(|t| t.media_id).collect::<Vec<_>>(),
            vec![b, b]
        );
        assert_eq!(ev.media_id, b);
        assert_eq!(ev.offset, neoveg_engine::time::Ticks::from_secs_i64(3));
    }

    /// Project.FilePath e Vegas.SaveProject com o projeto já gravado: salva no
    /// arquivo, com as mudanças do script.
    #[test]
    fn script_salva_o_projeto_no_arquivo_atual() {
        if !find_dotnet_env().is_ok_and(|e| e.has_sdk) {
            return;
        }
        let dir = std::env::temp_dir().join(format!("neoveg_save_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("projeto.neoveg");
        let p = Project::new_default();
        p.save_file(&file).unwrap();
        let before = std::fs::metadata(&file).unwrap().len();
        let script = temp_cs_path("save_project");
        let expected = file.to_string_lossy().replace('\\', "\\\\");
        std::fs::write(
            &script,
            format!(
                r#"using ScriptPortal.Vegas;
public class EntryPoint
{{
    public void FromVegas(Vegas vegas)
    {{
        if (vegas.Project.FilePath != "{expected}") throw new System.Exception("FilePath: " + vegas.Project.FilePath);
        vegas.Project.AddMarker(2.0, "SalvoPeloScript");
        if (!vegas.SaveProject()) throw new System.Exception("SaveProject");
    }}
}}
"#
            ),
        )
        .unwrap();
        let mut ctx = ScriptContext::new(p);
        ctx.session.path = Some(file.clone());
        run_cs_script(&script, &mut ctx).unwrap();
        let _ = std::fs::remove_file(&script);
        let (saved, _) = Project::load_file(&file).unwrap();
        assert!(saved.markers.iter().any(|m| m.label == "SalvoPeloScript"));
        assert_ne!(std::fs::metadata(&file).unwrap().len(), before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// TrackEvent.Split com PlaybackRate 2: as duas partes, fades nas pontas, o
    /// take da direita mais adiante na mídia (2x) e o Pan/Crop deslocado.
    #[test]
    fn script_divide_evento_com_split() {
        use neoveg_engine::time::Ticks;
        let mut p = projeto_com_takes();
        // quadro-chave de Pan/Crop em 2 s, para conferir o deslocamento
        let mut k = p.tracks[0].events[0].pan_crop.keys[0].clone();
        k.t = Ticks::from_secs_i64(2);
        p.tracks[0].events[0].pan_crop.keys.push(k);
        let (a, b) = (p.media[0].id, p.media[1].id);
        let id = p.tracks[0].events[0].id;
        let corpo = r#"
        var ev = vegas.Project.Tracks[0].Events[0];
        ev.FadeIn.Length = Timecode.FromSeconds(1);
        ev.FadeOut.Length = Timecode.FromSeconds(1);
        ev.PlaybackRate = 2.0;
        var right = ev.Split(Timecode.FromSeconds(1));
        if (right.Start != Timecode.FromSeconds(1) || right.Length != Timecode.FromSeconds(3)) throw new System.Exception("partes");
        if (vegas.Project.Tracks[0].Events.Count != 2 || right.Index != 1) throw new System.Exception("posição");
        if (right.PlaybackRate != 2.0) throw new System.Exception("taxa");"#;
        let Some((ctx, r)) = roda_script("split", corpo, p) else {
            return;
        };
        r.unwrap();
        let pr = &ctx.session.project;
        assert_eq!(pr.tracks[0].events.len(), 2);
        let left = pr.event(id).expect("esquerda");
        assert_eq!(left.length, Ticks::from_secs_i64(1));
        assert_eq!(left.fade_in.len, Ticks::from_secs_i64(1));
        assert_eq!(left.fade_out.len, Ticks::ZERO);
        assert_eq!((left.rate.num, left.rate.den), (2, 1));
        let right = pr.tracks[0]
            .events
            .iter()
            .find(|e| e.id != id)
            .expect("direita");
        assert_eq!(right.start, Ticks::from_secs_i64(1));
        assert_eq!(right.length, Ticks::from_secs_i64(3));
        assert_eq!(right.fade_in.len, Ticks::ZERO);
        assert_eq!(right.fade_out.len, Ticks::from_secs_i64(1));
        assert_eq!((right.rate.num, right.rate.den), (2, 1));
        // 1 s de evento a 2x = 2 s de mídia a mais em cada take
        let list = neoveg_engine::takes::takes(right);
        assert_eq!(
            list.iter()
                .map(|t| (t.media_id, t.offset))
                .collect::<Vec<_>>(),
            vec![(a, Ticks::from_secs_i64(2)), (b, Ticks::from_secs_i64(3))]
        );
        assert!(
            right
                .pan_crop
                .keys
                .iter()
                .any(|k| k.t == Ticks::from_secs_i64(1)),
            "o quadro-chave de 2 s fica em 1 s na parte da direita"
        );
        assert_eq!(ctx.session.undo.len(), 1, "um passo de Desfazer");
    }

    /// TrackEvent.Copy para outra posição, a cópia de uma cópia (Split depois de
    /// Copy) e AdjustPlaybackRate mudando a duração.
    #[test]
    fn script_copia_evento_e_ajusta_velocidade() {
        use neoveg_engine::time::Ticks;
        let p = projeto_com_takes();
        let id = p.tracks[0].events[0].id;
        let corpo = r#"
        var v = vegas.Project.Tracks[0];
        var ev = v.Events[0];
        var c = ev.Copy(v, Timecode.FromSeconds(10));
        var c2 = c.Split(Timecode.FromSeconds(3));
        ev.AdjustPlaybackRate(0.5, true);"#;
        let Some((ctx, r)) = roda_script("copy", corpo, p) else {
            return;
        };
        r.unwrap();
        let pr = &ctx.session.project;
        let evs = &pr.tracks[0].events;
        assert_eq!(evs.len(), 3);
        let orig = pr.event(id).expect("original");
        // 4 s a 1x passam a 8 s a 0,5x
        assert_eq!(orig.length, Ticks::from_secs_i64(8));
        assert_eq!((orig.rate.num, orig.rate.den), (1, 2));
        let at = |s: i64| {
            evs.iter()
                .find(|e| e.start == Ticks::from_secs_i64(s))
                .expect("evento")
        };
        assert_eq!(at(10).length, Ticks::from_secs_i64(3));
        assert_eq!(at(13).length, Ticks::from_secs_i64(1));
        assert_eq!(
            at(13).offset,
            Ticks::from_secs_i64(3),
            "cópia da cópia com offset somado"
        );
        assert!(evs.iter().filter(|e| e.id == id).count() == 1);
    }

    /// Velocidade fora de (0, 4] é recusada no script, sem mudar o projeto.
    #[test]
    fn script_recusa_velocidade_invalida() {
        let p = projeto_com_takes();
        let before = p.tracks[0].events[0].rate;
        let corpo = r#"
        vegas.Project.Tracks[0].Events[0].PlaybackRate = 5.0;"#;
        let Some((ctx, r)) = roda_script("rate_bad", corpo, p) else {
            return;
        };
        assert!(r.is_err());
        assert_eq!(ctx.session.project.tracks[0].events[0].rate, before);
        assert!(ctx.session.undo.is_empty());
    }

    /// Project.Audio (Scripting API Summary): a taxa de amostragem do projeto
    /// chega ao script (o conversor de projetos do VEGAS a grava no .otio).
    #[test]
    fn script_le_a_taxa_de_amostragem_do_projeto() {
        let mut p = projeto_com_takes();
        p.settings.sample_rate = 44_100;
        let corpo = r#"
        AudioProperties a = vegas.Project.Audio;
        if (a.SampleRate != 44100) throw new System.Exception("SampleRate: " + a.SampleRate);"#;
        let Some((_, r)) = roda_script("audio_props", corpo, p) else {
            return;
        };
        r.unwrap();
    }

    /// Project.Regions (Scripting API Summary): o script lê, muda e cria
    /// regiões; a região que mudou mantém o id.
    #[test]
    fn script_le_e_muda_regioes() {
        use neoveg_engine::model::Region;
        use neoveg_engine::time::Ticks;
        let mut p = projeto_com_takes();
        let rid = neoveg_engine::model::new_id();
        p.regions.push(Region {
            id: rid,
            start: Ticks::from_secs_i64(1),
            end: Ticks::from_secs_i64(3),
            label: "Abertura".into(),
        });
        let corpo = r#"
        Region r = vegas.Project.Regions[0];
        if (r.Label != "Abertura" || r.Length != Timecode.FromSeconds(2) || r.End != Timecode.FromSeconds(3))
            throw new System.Exception("leitura");
        r.Length = Timecode.FromSeconds(5);
        r.Label = "Abertura longa";
        vegas.Project.Regions.Add(new Region(Timecode.FromSeconds(10), Timecode.FromSeconds(4), "Final"));"#;
        let Some((ctx, r)) = roda_script("regioes", corpo, p) else {
            return;
        };
        r.unwrap();
        let regs = &ctx.session.project.regions;
        assert_eq!(regs.len(), 2);
        assert_eq!(regs[0].id, rid);
        assert_eq!(
            (regs[0].start, regs[0].end),
            (Ticks::from_secs_i64(1), Ticks::from_secs_i64(6))
        );
        assert_eq!(regs[0].label, "Abertura longa");
        assert_eq!(
            (regs[1].start, regs[1].end),
            (Ticks::from_secs_i64(10), Ticks::from_secs_i64(14))
        );
        assert_eq!(regs[1].label, "Final");
        assert_eq!(ctx.session.undo.len(), 1);
    }

    /// TrackEventGroup (Scripting API Summary): o script agrupa eventos num grupo
    /// novo, lê IsGrouped e desagrupa; o grupo novo ganha um id só dele.
    #[test]
    fn script_agrupa_e_desagrupa_eventos() {
        let p = projeto_com_takes();
        let ids: Vec<u64> = p
            .tracks
            .iter()
            .flat_map(|t| t.events.iter().map(|e| e.id))
            .collect();
        assert!(ids.len() >= 2);
        let corpo = r#"
        var a = vegas.Project.Tracks[0].Events[0];
        var b = vegas.Project.Tracks[1].Events[0];
        if (a.IsGrouped) throw new System.Exception("já agrupado");
        var g = new TrackEventGroup(vegas.Project);
        vegas.Project.TrackEventGroups.Add(g);
        g.Add(a);
        g.Add(b);
        if (!a.IsGrouped || a.Group != b.Group) throw new System.Exception("grupo");"#;
        let Some((ctx, r)) = roda_script("agrupa", corpo, p) else {
            return;
        };
        r.unwrap();
        let groups: Vec<_> = ctx
            .session
            .project
            .tracks
            .iter()
            .take(2)
            .map(|t| t.events[0].group)
            .collect();
        let g = groups[0].expect("agrupado");
        assert_eq!(groups[1], Some(g));
        assert!((g as i64) > 0, "id definitivo, não o número provisório");
        assert!(!ids.contains(&g));

        let corpo = r#"
        var a = vegas.Project.Tracks[0].Events[0];
        if (!a.IsGrouped || a.Group.Count != 2) throw new System.Exception("leitura do grupo");
        a.Group.Remove(a);"#;
        let Some((ctx, r)) = roda_script("desagrupa", corpo, ctx.session.project) else {
            return;
        };
        r.unwrap();
        let pr = &ctx.session.project;
        assert_eq!(pr.tracks[0].events[0].group, None);
        assert_eq!(pr.tracks[1].events[0].group, Some(g));
    }

    /// Só a velocidade mudou: antes o evento não era considerado alterado e a
    /// mudança se perdia.
    #[test]
    fn script_muda_so_a_velocidade() {
        let p = projeto_com_takes();
        let corpo = r#"
        vegas.Project.Tracks[0].Events[0].PlaybackRate = 2.0;"#;
        let Some((ctx, r)) = roda_script("so_taxa", corpo, p) else {
            return;
        };
        r.unwrap();
        let ev = &ctx.session.project.tracks[0].events[0];
        assert_eq!((ev.rate.num, ev.rate.den), (2, 1));
        assert_eq!(ctx.session.undo.len(), 1);
    }

    /// Subclip invertido como take ativo (o Stutter faz isso): o evento passa a
    /// tocar invertido a mídia-mãe, no trecho certo. Também Media.Title e
    /// Project.Video.
    #[test]
    fn script_usa_subclip_invertido_como_take() {
        use neoveg_engine::time::Ticks;
        let p = projeto_com_takes();
        let a = p.media[0].id;
        let id = p.tracks[0].events[0].id;
        let corpo = r#"
        var ev = vegas.Project.Tracks[0].Events[0];
        Media a = ev.ActiveTake.Media;
        if (a.Title != "a.avi") throw new System.Exception("Title: " + a.Title);
        if (vegas.Project.Video.Width <= 0 || vegas.Project.Video.Height <= 0 || vegas.Project.Video.FrameRate <= 0)
            throw new System.Exception("Project.Video");
        var rev = new Subclip(a.FilePath, Timecode.FromSeconds(10), Timecode.FromSeconds(20), true, a.Title + " (reversed)");
        if (!rev.IsReversed || rev.ParentMedia != a || rev.Length != Timecode.FromSeconds(20))
            throw new System.Exception("subclipe");
        bool inPool = false;
        foreach (Media m in vegas.Project.MediaPool) { if (m is Subclip) inPool = true; }
        if (!inPool) throw new System.Exception("subclipe fora do MediaPool");
        var take = ev.AddTake(rev.Streams[ev.ActiveTake.MediaStream.Index], true);
        take.Offset = Timecode.FromSeconds(5);"#;
        let Some((ctx, r)) = roda_script("subclip", corpo, p) else {
            return;
        };
        r.unwrap();
        let ev = ctx.session.project.event(id).expect("evento");
        assert!(ev.reverse, "take ativo invertido inverte o evento");
        assert_eq!(ev.media_id, a, "toca a mídia-mãe");
        // trecho 10..30 s lido de trás para frente, 5 s adiante, evento de 4 s
        assert_eq!(ev.offset, Ticks::from_secs_i64(21));
        assert_eq!(neoveg_engine::takes::takes(ev).len(), 3);
        assert_eq!(
            ctx.session.project.media.len(),
            3,
            "o subclipe não vira mídia do projeto"
        );
    }

    /// Subclip fora da mídia é recusado no script, sem mudar o projeto.
    #[test]
    fn script_recusa_subclip_fora_da_midia() {
        let p = projeto_com_takes();
        let corpo = r#"
        Media a = vegas.Project.MediaPool.Find("a.avi");
        new Subclip(a.FilePath, Timecode.FromSeconds(50), Timecode.FromSeconds(20), false, "fora");"#;
        let Some((ctx, r)) = roda_script("subclip_bad", corpo, p) else {
            return;
        };
        assert!(r.is_err());
        assert!(ctx.session.undo.is_empty());
    }

    /// Vegas.Renderers e Vegas.Render: renderiza um trecho para o arquivo e
    /// espera terminar; pasta inexistente volta Failed com o motivo.
    #[test]
    fn script_renderiza_trecho_com_render_args() {
        if !find_dotnet_env().is_ok_and(|e| e.has_sdk) {
            return;
        }
        let dir = std::env::temp_dir().join(format!("neoveg_render_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("trecho.y4m");
        let missing = dir.join("nao_existe").join("x.y4m");
        let esc = |p: &std::path::Path| p.to_string_lossy().replace('\\', "\\\\");
        let corpo = format!(
            r#"
        Renderer r = vegas.Renderers.FindByFileExtension("y4m");
        if (r == null || r.Templates.Count == 0) throw new System.Exception("sem renderizador y4m");
        RenderTemplate t = r.Templates[0];
        if (vegas.Renderers.FindByRendererID(r.RendererID) != r || r.Templates.FindByName(t.Name) != t)
            throw new System.Exception("busca");
        var ok = vegas.Render(new RenderArgs {{ OutputFile = "{ok}", Start = new Timecode(), Length = Timecode.FromFrames(3), RenderTemplate = t }});
        if (ok != RenderStatus.Complete) throw new System.Exception("render: " + vegas.LastRenderError);
        var bad = vegas.Render(new RenderArgs {{ OutputFile = "{bad}", Length = Timecode.FromFrames(3), RenderTemplate = t }});
        if (bad != RenderStatus.Failed || vegas.LastRenderError == "") throw new System.Exception("devia falhar");
        vegas.ShowMessage(vegas.LastRenderError);"#,
            ok = esc(&out),
            bad = esc(&missing)
        );
        let Some((ctx, r)) = roda_script("render", &corpo, Project::new_default()) else {
            return;
        };
        r.unwrap();
        assert!(
            std::fs::metadata(&out).is_ok_and(|m| m.len() > 0),
            "arquivo renderizado"
        );
        assert_eq!(ctx.messages.len(), 1);
        assert!(ctx.messages[0].contains("não existe"), "{:?}", ctx.messages);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Projeto com um efeito nativo de vídeo no evento, cujo primeiro parâmetro é
    /// numérico (não liga/desliga).
    fn projeto_com_efeito() -> Option<(Project, neoveg_engine::model::FxKind)> {
        use neoveg_engine::model::{FxInstance, FxKind};
        let kind = FxKind::VIDEO.into_iter().find(|k| {
            !matches!(k, FxKind::Ofx | FxKind::Vst3)
                && k.params()
                    .first()
                    .is_some_and(|s| !s.toggle && s.max > s.min)
        })?;
        let mut p = projeto_com_takes();
        p.tracks[0].events[0].fx.push(FxInstance::new(kind));
        Some((p, kind))
    }

    /// Effect.OFXEffect com parâmetros tipados: SetValueAtTime cria quadros-chave
    /// no parâmetro do efeito nativo, como o Automator faz.
    #[test]
    fn script_anima_parametro_tipado_de_efeito() {
        use neoveg_engine::time::Ticks;
        let Some((p, kind)) = projeto_com_efeito() else {
            return;
        };
        let spec = kind.params()[0];
        let id = p.tracks[0].events[0].id;
        let corpo = r#"
        var fx = vegas.Project.Tracks[0].Events[0].Effects[0];
        if (!fx.IsOFX) throw new System.Exception("efeito de vídeo é OFX");
        var prm = fx.OFXEffect.Parameters[0] as OFXDoubleParameter;
        if (prm == null) throw new System.Exception("primeiro parâmetro devia ser Double");
        if (fx.OFXEffect.FindParameterByName(prm.Name) != prm) throw new System.Exception("busca");
        prm.SetValueAtTime(Timecode.FromFrames(0), prm.DisplayMin);
        prm.SetValueAtTime(Timecode.FromSeconds(1), prm.DisplayMax);
        if (!prm.IsAnimated) throw new System.Exception("animado");
        double mid = prm.GetValueAtTime(Timecode.FromMilliseconds(500));
        if (mid <= prm.DisplayMin || mid >= prm.DisplayMax) throw new System.Exception("interpolação");"#;
        let Some((ctx, r)) = roda_script("ofx_typed", corpo, p) else {
            return;
        };
        r.unwrap();
        let ev = ctx.session.project.event(id).expect("evento");
        let keys = &ev.fx[0].params[0].keys;
        assert_eq!(
            keys,
            &vec![(Ticks::ZERO, spec.min), (Ticks::from_secs_i64(1), spec.max)]
        );
        assert_eq!(ctx.session.undo.len(), 1);
    }

    /// Valor não finito num parâmetro tipado recusa o script inteiro.
    #[test]
    fn script_recusa_valor_nao_finito_em_parametro_tipado() {
        let Some((p, _)) = projeto_com_efeito() else {
            return;
        };
        let before = p.tracks[0].events[0].fx[0].params[0].clone();
        let corpo = r#"
        var prm = (OFXDoubleParameter)vegas.Project.Tracks[0].Events[0].Effects[0].OFXEffect.Parameters[0];
        prm.SetValueAtTime(Timecode.FromFrames(0), double.NaN);"#;
        let Some((ctx, r)) = roda_script("ofx_nan", corpo, p) else {
            return;
        };
        assert!(r.is_err());
        assert_eq!(
            ctx.session.project.tracks[0].events[0].fx[0].params[0],
            before
        );
        assert!(ctx.session.undo.is_empty());
    }

    /// AddVideoEvent/AddAudioEvent + AddTake criam eventos com mídia do
    /// projeto, com tempo exato e um passo de Desfazer.
    #[test]
    fn script_cria_eventos_com_take() {
        let p = projeto_com_takes();
        let (a, c) = (p.media[0].id, p.media[2].id);
        let corpo = r#"
        var pool = vegas.Project.MediaPool;
        var v = (VideoTrack)vegas.Project.Tracks[0];
        var ev = v.AddVideoEvent(Timecode.FromSeconds(10), Timecode.FromFrames(30));
        ev.AddTake(pool.Find("a.avi").GetVideoStreamByIndex(0));
        ev.Name = "Novo";
        ev.Selected = true;
        var au = (AudioTrack)vegas.Project.Tracks[1];
        var ae = au.AddAudioEvent();
        ae.Start = Timecode.FromSeconds(10);
        ae.Length = Timecode.FromSeconds(1);
        ae.AddTake(pool.Find("c.wav").GetAudioStreamByIndex(0), true, "Som");"#;
        let Some((ctx, r)) = roda_script("cria_evento", corpo, p) else {
            return;
        };
        r.unwrap();
        let pr = &ctx.session.project;
        let fps = pr.settings.fps;
        let ten = neoveg_engine::time::Ticks::from_secs_i64(10);
        let ve = pr.tracks[0]
            .events
            .iter()
            .find(|e| e.start == ten)
            .expect("vídeo");
        assert_eq!(
            (ve.media_id, ve.length, ve.name.as_str()),
            (a, fps.frame_to_ticks(30), "Novo")
        );
        assert!(
            ctx.session.sel_events.contains(&ve.id),
            "o evento novo ficou selecionado"
        );
        let ae = pr.tracks[1]
            .events
            .iter()
            .find(|e| e.start == ten)
            .expect("áudio");
        assert_eq!((ae.media_id, ae.take_name.as_str()), (c, "Som"));
        assert_eq!(ctx.session.undo.len(), 1, "um passo de Desfazer");
    }

    /// Evento sem take, take do tipo errado, mídia fora do projeto e
    /// AddMedia recusam o script inteiro, sem mudar nada (§0).
    #[test]
    fn script_com_take_invalido_e_recusado_sem_mudar_nada() {
        for (tag, corpo) in [
            (
                "sem_take",
                r#"((VideoTrack)vegas.Project.Tracks[0]).AddVideoEvent(Timecode.FromSeconds(9), Timecode.FromSeconds(1));"#,
            ),
            (
                "tipo",
                r#"var ev = vegas.Project.Tracks[0].Events[0];
        ev.AddTake(vegas.Project.MediaPool.Find("c.wav").GetAudioStreamByIndex(0));"#,
            ),
            ("fora", r#"var m = new Media("nao_existe.avi");"#),
            (
                "add_media",
                r#"vegas.Project.MediaPool.AddMedia("nao_existe.avi");"#,
            ),
            (
                "offset",
                r#"vegas.Project.Tracks[0].Events[0].ActiveTake.Offset = Timecode.FromNanos(-5);"#,
            ),
            (
                "vazio",
                r#"vegas.Project.Tracks[0].Events[0].Takes.Clear();"#,
            ),
        ] {
            let p = projeto_com_takes();
            let antes = p.tracks.clone();
            let Some((ctx, r)) = roda_script(tag, corpo, p) else {
                return;
            };
            assert!(r.is_err(), "{tag} devia falhar");
            assert_eq!(ctx.session.project.tracks.len(), antes.len(), "{tag}");
            for (t, o) in ctx.session.project.tracks.iter().zip(&antes) {
                assert_eq!(
                    format!("{:?}", t.events),
                    format!("{:?}", o.events),
                    "{tag}: nada muda"
                );
            }
            assert!(ctx.session.undo.is_empty(), "{tag}");
        }
    }

    /// Interface de teste: guarda os pedidos e devolve respostas programadas
    /// (ou `NoUi` quando acabam).
    struct Respondedor {
        respostas: std::sync::Mutex<std::collections::VecDeque<ScriptUiReply>>,
        pedidos: std::sync::Mutex<Vec<ScriptUiRequest>>,
    }

    impl ScriptUi for Respondedor {
        fn request(&self, request: ScriptUiRequest) -> ScriptUiReply {
            if let Ok(mut p) = self.pedidos.lock() {
                p.push(request);
            }
            self.respostas
                .lock()
                .ok()
                .and_then(|mut r| r.pop_front())
                .unwrap_or(ScriptUiReply::NoUi)
        }
    }

    /// Contexto, resultado e pedidos de janela de uma rodada com a camada.
    type RodadaComForms = (
        ScriptContext,
        Result<Vec<String>, NeovegError>,
        Vec<ScriptUiRequest>,
    );

    /// Roda o script com a camada de Forms própria (também no Windows) e o
    /// respondedor; `None` sem .NET SDK.
    fn roda_com_forms(
        tag: &str,
        corpo: &str,
        respostas: Vec<ScriptUiReply>,
    ) -> Option<RodadaComForms> {
        let env = find_dotnet_env().ok()?;
        if !env.has_sdk {
            return None;
        }
        let path = temp_cs_path(tag);
        let src = format!(
            "using System.Windows.Forms;\nusing ScriptPortal.Vegas;\n\npublic class EntryPoint\n{{\n    public void FromVegas(Vegas vegas)\n    {{\n{corpo}\n    }}\n}}\n"
        );
        std::fs::write(&path, src).ok()?;
        let ui = std::sync::Arc::new(Respondedor {
            respostas: std::sync::Mutex::new(respostas.into()),
            pedidos: std::sync::Mutex::new(Vec::new()),
        });
        let opts = ScriptRunOptions {
            ui: Some(ui.clone()),
            force_forms_shim: true,
        };
        let mut ctx = ScriptContext::new(projeto_com_takes());
        let r = run_cs_script_on_session_with(&path, &mut ctx.session, &opts);
        let _ = std::fs::remove_file(&path);
        let pedidos = ui.pedidos.lock().map(|p| p.clone()).unwrap_or_default();
        Some((ctx, r, pedidos))
    }

    #[test]
    fn camada_forms_message_box_responde_pelo_neoveg() {
        let corpo = r#"
        var r = MessageBox.Show("Apagar?", "Confirma", MessageBoxButtons.YesNo, MessageBoxIcon.Question);
        vegas.ShowMessage(r.ToString());"#;
        let resp = vec![ScriptUiReply::MessageBox {
            result: "No".into(),
        }];
        let Some((_, r, pedidos)) = roda_com_forms("forms_msg", corpo, resp) else {
            return;
        };
        assert_eq!(r.unwrap().last().map(String::as_str), Some("No"));
        assert_eq!(
            pedidos,
            vec![ScriptUiRequest::MessageBox {
                text: "Apagar?".into(),
                caption: "Confirma".into(),
                buttons: MessageButtons::YesNo,
                icon: "Question".into(),
            }]
        );
    }

    /// Clique num botão com handler volta ao script, que muda outro
    /// controle; a janela é redesenhada e o OK fecha com DialogResult.OK.
    #[test]
    fn camada_forms_formulario_com_handler_e_ok() {
        let corpo = r#"
        var form = new Form { Text = "Marcador", ClientSize = new System.Drawing.Size(300, 120) };
        var rotulo = new Label { Text = "?", Left = 10, Top = 10 };
        var caixa = new TextBox { Text = "a", Left = 10, Top = 40 };
        var maiusc = new Button { Text = "Maiúsculas", Left = 10, Top = 80 };
        maiusc.Click += (s, e) => rotulo.Text = caixa.Text.ToUpper();
        var ok = new Button { Text = "OK", Left = 200, Top = 80, DialogResult = DialogResult.OK };
        form.Controls.AddRange(new Control[] { rotulo, caixa, maiusc, ok });
        form.AcceptButton = ok;
        var res = form.ShowDialog();
        vegas.Project.AddMarker(1.0, caixa.Text + "|" + rotulo.Text);
        vegas.ShowMessage(res.ToString());"#;
        let valores = |texto: &str| {
            vec![ControlValue {
                id: 1,
                text: texto.into(),
                ..Default::default()
            }]
        };
        let resp = vec![
            ScriptUiReply::Form {
                closed: false,
                result: None,
                clicked: Some(2),
                values: valores("abc"),
            },
            ScriptUiReply::Form {
                closed: false,
                result: None,
                clicked: Some(3),
                values: valores("abc"),
            },
        ];
        let Some((ctx, r, pedidos)) = roda_com_forms("forms_form", corpo, resp) else {
            return;
        };
        assert_eq!(r.unwrap().last().map(String::as_str), Some("OK"));
        assert_eq!(pedidos.len(), 2, "redesenhada depois do clique");
        let ScriptUiRequest::Form(f) = &pedidos[1] else {
            panic!("formulário");
        };
        assert_eq!(
            (f.title.as_str(), f.width, f.height),
            ("Marcador", 300.0, 120.0)
        );
        assert_eq!(f.accept, Some(3));
        assert_eq!(f.controls[0].text, "ABC", "o handler rodou no script");
        assert_eq!(f.controls[1].kind, Some(ControlKind::TextBox));
        assert_eq!(f.controls[3].dialog_result.as_deref(), Some("OK"));
        let m = ctx.session.project.markers.last().expect("marcador");
        assert_eq!(m.label, "abc|ABC");
    }

    #[test]
    fn camada_forms_dialogo_de_arquivo_e_extensao_padrao() {
        let corpo = r#"
        var d = new SaveFileDialog { Filter = "Texto|*.txt", DefaultExt = "txt", Title = "Salvar" };
        var res = d.ShowDialog();
        vegas.ShowMessage(res + "|" + System.IO.Path.GetFileName(d.FileName));"#;
        let resp = vec![ScriptUiReply::File {
            ok: true,
            paths: vec![std::env::temp_dir().join("lista").display().to_string()],
        }];
        let Some((_, r, pedidos)) = roda_com_forms("forms_file", corpo, resp) else {
            return;
        };
        assert_eq!(r.unwrap().last().map(String::as_str), Some("OK|lista.txt"));
        let ScriptUiRequest::FileDialog(d) = &pedidos[0] else {
            panic!("diálogo");
        };
        assert_eq!((d.mode, d.title.as_str()), (FileDialogMode::Save, "Salvar"));
        assert_eq!(
            d.filters(),
            vec![("Texto".to_string(), vec!["txt".to_string()])]
        );
    }

    /// Sem interface (CLI): MessageBox responde com o primeiro botão e
    /// registra o texto; formulário e diálogo de arquivo são cancelados.
    #[test]
    fn camada_forms_sem_interface_usa_o_padrao() {
        let corpo = r#"
        var r = MessageBox.Show("oi", "T", MessageBoxButtons.YesNo);
        var f = new Form().ShowDialog();
        var o = new OpenFileDialog().ShowDialog();
        vegas.ShowMessage(r + "|" + f + "|" + o);"#;
        let Some((_, r, _)) = roda_com_forms("forms_cli", corpo, Vec::new()) else {
            return;
        };
        let msgs = r.unwrap();
        assert!(msgs.iter().any(|m| m == "T: oi"), "{msgs:?}");
        assert_eq!(msgs.last().map(String::as_str), Some("Yes|Cancel|Cancel"));
    }

    /// No Windows, scripts usam o System.Windows.Forms real e rodam numa
    /// thread STA (diálogos de arquivo exigem STA). Só cria controles, sem
    /// abrir janela, para rodar também na CI.
    #[cfg(windows)]
    #[test]
    fn script_usa_winforms_real_no_windows_em_thread_sta() {
        let corpo = r#"
        var caixa = new System.Windows.Forms.TextBox();
        caixa.Text = "ok";
        var ap = System.Threading.Thread.CurrentThread.GetApartmentState();
        vegas.ShowMessage(caixa.Text + "|" + ap + "|" + System.Windows.Forms.DialogResult.OK);"#;
        let Some((ctx, r)) = roda_script("winforms", corpo, projeto_com_takes()) else {
            return;
        };
        r.unwrap();
        assert_eq!(ctx.messages.last().map(String::as_str), Some("ok|STA|OK"));
    }

    /// Antes: com `ImplicitUsings`, `System.Threading` entrava sozinho e um
    /// script com `using System.Windows.Forms;` e `Timer` não compilava
    /// (CS0104). No .NET Framework do VEGAS ele compila.
    #[cfg(windows)]
    #[test]
    fn script_com_timer_do_winforms_compila_sem_ambiguidade() {
        let Ok(env) = find_dotnet_env() else {
            return;
        };
        if !env.has_sdk || !env.use_winforms() {
            return;
        }
        let path = temp_cs_path("timer");
        let src = r#"using System.Windows.Forms;
using ScriptPortal.Vegas;

public class EntryPoint
{
    public void FromVegas(Vegas vegas)
    {
        Timer t = new Timer();
        t.Interval = 250;
        vegas.ShowMessage("timer " + t.Interval);
        t.Dispose();
    }
}
"#;
        std::fs::write(&path, src).unwrap();
        let mut ctx = ScriptContext::new(Project::new_default());
        let r = run_cs_script(&path, &mut ctx);
        let _ = std::fs::remove_file(&path);
        r.unwrap();
        assert_eq!(ctx.messages.last().map(String::as_str), Some("timer 250"));
    }

    /// Uma exceção lançada na thread STA continua chegando como erro do
    /// script, sem mudar o projeto.
    #[cfg(windows)]
    #[test]
    fn excecao_na_thread_sta_vira_erro_do_script() {
        let corpo = r#"vegas.Project.Tracks[0].Name = "x";
        throw new System.InvalidOperationException("falhou na STA");"#;
        let p = projeto_com_takes();
        let nome = p.tracks[0].name.clone();
        let Some((ctx, r)) = roda_script("sta_erro", corpo, p) else {
            return;
        };
        let e = r.expect_err("o script falhou");
        assert!(format!("{e}").contains("falhou na STA"), "{e}");
        assert_eq!(ctx.session.project.tracks[0].name, nome);
    }

    /// WAV PCM 16 bits mono de `ms` milissegundos a 48 kHz, para o script
    /// importar (mídia gerada aqui, nunca commitada).
    fn grava_wav(tag: &str, ms: u32) -> std::path::PathBuf {
        let path =
            std::env::temp_dir().join(format!("neoveg_addmedia_{}_{tag}.wav", std::process::id()));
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
        b.resize(44 + data as usize, 0);
        std::fs::write(&path, b).expect("grava wav");
        path
    }

    /// MediaPool.AddMedia e new Media(path) com um arquivo fora do projeto:
    /// o Neoveg abre o arquivo durante o script, e a mídia entra no projeto
    /// junto com o evento, num passo só de Desfazer.
    #[test]
    fn script_importa_midia_com_add_media() {
        let wav = grava_wav("importa", 1000);
        let caminho = wav.display().to_string();
        let corpo = format!(
            r#"
        var m = vegas.Project.MediaPool.AddMedia(@"{caminho}");
        if (!m.HasAudio() || m.HasVideo()) throw new System.Exception("streams");
        var au = (AudioTrack)vegas.Project.Tracks[1];
        var ae = au.AddAudioEvent(Timecode.FromSeconds(20), m.Length);
        ae.AddTake(m.GetAudioStreamByIndex(0));
        var de_novo = new Media(@"{caminho}");
        vegas.ShowMessage(vegas.Project.MediaPool.Count + "|" + (de_novo == m));"#
        );
        let p = projeto_com_takes();
        let Some((ctx, r)) = roda_script("add_media_ok", &corpo, p) else {
            let _ = std::fs::remove_file(&wav);
            return;
        };
        let _ = std::fs::remove_file(&wav);
        r.unwrap();
        let pr = &ctx.session.project;
        assert_eq!(pr.media.len(), 4, "a mídia importada entrou no projeto");
        let nova = pr.media.last().expect("mídia");
        assert!(nova.has_audio && !nova.has_video);
        let ev = pr.tracks[1]
            .events
            .iter()
            .find(|e| e.start == neoveg_engine::time::Ticks::from_secs_i64(20))
            .expect("evento novo");
        assert_eq!(ev.media_id, nova.id);
        assert_eq!(Some(ev.length), nova.duration);
        assert_eq!(ctx.messages.last().map(String::as_str), Some("4|True"));
        assert_eq!(ctx.session.undo.len(), 1, "um passo de Desfazer");
        assert_eq!(
            ctx.session.undo[0].media.len(),
            3,
            "o Desfazer volta ao projeto sem a mídia"
        );
    }

    /// Um script que importa mídia e depois falha não deixa a mídia no
    /// projeto (§0: nada muda num script que falha). Só importar, sem usar,
    /// põe a mídia no projeto, como no VEGAS.
    #[test]
    fn script_que_falha_depois_de_importar_nao_deixa_midia() {
        let wav = grava_wav("falha", 200);
        let caminho = wav.display().to_string();
        let falha = format!(
            r#"vegas.Project.MediaPool.AddMedia(@"{caminho}");
        throw new System.Exception("depois");"#
        );
        let so_importa = format!(r#"vegas.Project.MediaPool.AddMedia(@"{caminho}");"#);
        let r1 = roda_script("add_media_falha", &falha, projeto_com_takes());
        let r2 = roda_script("add_media_so", &so_importa, projeto_com_takes());
        let _ = std::fs::remove_file(&wav);
        let (Some((c1, r1)), Some((c2, r2))) = (r1, r2) else {
            return;
        };
        assert!(r1.is_err(), "o script falhou");
        assert_eq!(c1.session.project.media.len(), 3, "nada foi importado");
        assert!(c1.session.undo.is_empty());
        r2.unwrap();
        assert_eq!(c2.session.project.media.len(), 4);
        assert_eq!(c2.session.undo.len(), 1);
    }

    /// Efeitos e envelopes pela API (Scripting API Summary: Effects,
    /// Effect, PlugInNode, Vegas.VideoFX/AudioFX, Envelopes, Envelope,
    /// EnvelopePoint, CurveType): o script adiciona efeitos na trilha e no
    /// evento, liga o Bypass e cria um envelope de volume com dois pontos.
    #[test]
    fn script_adiciona_efeitos_e_envelopes() {
        use neoveg_engine::model::{Curve, EnvKind, FxKind};
        use neoveg_engine::time::Ticks;
        let p = projeto_com_eventos();
        let corpo = r#"
        var v = vegas.Project.Tracks[0];
        var blur = v.Effects.AddEffect(vegas.VideoFX.FindChildByUniqueID("GaussianBlur"));
        blur.Bypass = true;
        var a = vegas.Project.Tracks[1];
        a.Effects.AddEffect(vegas.AudioFX.FindChildByName("Reverb"));
        var env = new Envelope(EnvelopeType.Volume);
        a.Envelopes.Add(env);
        env.Points.Add(new EnvelopePoint(Timecode.FromSeconds(2), 0.5, CurveType.Fast));
        v.Events[0].Effects.Add(new Effect(vegas.VideoFX.FindChildByUniqueID("Sepia")));
        if (blur.Index != 0 || !a.Envelopes.HasEnvelope(EnvelopeType.Volume))
        {
            throw new System.Exception("Index ou HasEnvelope errados");
        }"#;
        let Some((ctx, r)) = roda_script("efeitos", corpo, p) else {
            return;
        };
        r.unwrap();
        let pr = &ctx.session.project;
        let v = &pr.tracks[0];
        assert_eq!(v.fx.len(), 1);
        assert_eq!(v.fx[0].kind, FxKind::GaussianBlur);
        assert!(!v.fx[0].enabled, "Bypass desliga o efeito");
        assert_eq!(v.events[0].fx.len(), 1);
        assert_eq!(v.events[0].fx[0].kind, FxKind::Sepia);
        let a = &pr.tracks[1];
        assert_eq!(a.fx.len(), 1);
        assert_eq!(a.fx[0].kind, FxKind::Reverb);
        let env = a
            .envelopes
            .iter()
            .find(|e| e.kind == EnvKind::Volume)
            .expect("envelope de volume");
        assert_eq!(env.points.len(), 2, "ponto neutro do início + o novo");
        assert_eq!(env.points[0].t, Ticks::ZERO);
        assert_eq!(env.points[0].v, 1.0);
        assert_eq!(env.points[1].t, Ticks::from_secs_i64(2));
        assert_eq!(env.points[1].v, 0.5);
        assert_eq!(env.points[1].curve, Curve::Fast);
        assert_eq!(ctx.session.undo.len(), 1, "um passo de Desfazer");
    }

    /// Efeito de áudio em trilha de vídeo, plug-in inexistente e envelope que
    /// o Neoveg não tem recusam o script sem mudar nada.
    #[test]
    fn script_efeito_ou_envelope_invalido_e_recusado_sem_mudar_nada() {
        for (tag, corpo) in [
            (
                "fx_tipo",
                r#"
        vegas.Project.Tracks[0].Effects.AddEffect(vegas.AudioFX.FindChildByUniqueID("Reverb"));"#,
            ),
            (
                "env_tipo",
                r#"
        vegas.Project.Tracks[1].Envelopes.Add(new Envelope(EnvelopeType.BusA));"#,
            ),
            (
                "env_video",
                r#"
        vegas.Project.Tracks[0].Envelopes.Add(new Envelope(EnvelopeType.Volume));"#,
            ),
        ] {
            let p = projeto_com_eventos();
            let Some((ctx, r)) = roda_script(tag, corpo, p) else {
                return;
            };
            assert!(r.is_err(), "{tag} deveria falhar");
            let pr = &ctx.session.project;
            assert!(pr.tracks.iter().all(|t| t.fx.is_empty()), "{tag}");
            assert!(ctx.session.undo.is_empty(), "{tag}");
        }
    }

    /// Script que só lê efeitos e envelopes (e remove e recoloca o mesmo
    /// efeito) não cria passo de Desfazer.
    #[test]
    fn script_que_so_le_efeitos_e_envelopes_nao_muda_o_projeto() {
        use neoveg_engine::model::{EnvKind, EnvPoint, Envelope, FxInstance, FxKind};
        use neoveg_engine::time::Ticks;
        let mut p = projeto_com_eventos();
        p.tracks[0].fx.push(FxInstance::new(FxKind::Glow));
        let mut env = Envelope::new(EnvKind::Volume);
        env.points.push(EnvPoint {
            t: Ticks::from_secs_i64(1),
            v: 0.25,
            curve: Default::default(),
            smoothness: 0.0,
        });
        p.tracks[1].envelopes.push(env);
        let corpo = r#"
        double soma = 0;
        foreach (var t in vegas.Project.Tracks)
        {
            foreach (Effect fx in t.Effects) { soma += fx.Description.Length + (fx.Bypass ? 1 : 0); }
            foreach (Envelope e in t.Envelopes)
            {
                foreach (EnvelopePoint pt in e.Points) { soma += pt.Y + pt.X.ToMilliseconds(); }
                soma += e.ValueAt(Timecode.FromSeconds(0.5));
            }
        }
        var v = vegas.Project.Tracks[0];
        var glow = v.Effects[0];
        v.Effects.RemoveAt(0);
        v.Effects.Add(glow);
        vegas.ShowMessage("soma " + soma);"#;
        let Some((ctx, r)) = roda_script("le_fx", corpo, p) else {
            return;
        };
        r.unwrap();
        assert!(ctx.session.undo.is_empty(), "nada mudou: sem Desfazer");
        assert_eq!(ctx.session.project.tracks[0].fx.len(), 1);
    }

    fn grava_wav_com_tom(path: &Path, ms: u32, amp: i16) {
        let n = 48 * ms;
        let data = n * 2;
        let mut b = Vec::with_capacity(44 + data as usize);
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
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
        std::fs::write(path, b).expect("grava wav");
    }

    fn pico_wav_pcm16(path: &Path) -> i32 {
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

    struct RespondedorFn<F: Fn(ScriptUiRequest) -> ScriptUiReply + Send + Sync>(F);

    impl<F: Fn(ScriptUiRequest) -> ScriptUiReply + Send + Sync> ScriptUi for RespondedorFn<F> {
        fn request(&self, request: ScriptUiRequest) -> ScriptUiReply {
            (self.0)(request)
        }
    }

    /// `Project.Length` devolve o fim do último evento da timeline (ou zero se
    /// vazia) e `RenderTemplate.VideoStreamCount`/`AudioStreamCount` separam
    /// formatos só de áudio dos formatos com vídeo.
    #[test]
    fn script_le_project_length_e_stream_counts_de_render_template() {
        let p = projeto_com_eventos();
        let corpo = r#"
        if (vegas.Project.Length != Timecode.FromSeconds(8))
            throw new System.Exception("Project.Length esperado 8s, obtido " + vegas.Project.Length);
        var wav = vegas.Renderers.FindByFileExtension("wav").Templates[0];
        if (wav.VideoStreamCount != 0 || wav.AudioStreamCount != 1)
            throw new System.Exception("WAV streams: " + wav.VideoStreamCount + "/" + wav.AudioStreamCount);
        var avi = vegas.Renderers.FindByFileExtension("avi").Templates[0];
        if (avi.VideoStreamCount != 1 || avi.AudioStreamCount != 1)
            throw new System.Exception("AVI streams: " + avi.VideoStreamCount + "/" + avi.AudioStreamCount);"#;
        let Some((ctx, r)) = roda_script("proj_len", corpo, p) else {
            return;
        };
        r.unwrap();
        assert!(ctx.session.undo.is_empty());
    }

    /// Regressão de ponta a ponta: mutar uma trilha antes de `vegas.Render`
    /// silencia o WAV renderizado e restaurar o `Mute` deixa o projeto intacto.
    #[test]
    fn script_render_respeita_mute_alterado_antes_do_render() {
        use neoveg_engine::model::{Event, Track, TrackKind};
        use neoveg_engine::time::Ticks;
        let Ok(env) = find_dotnet_env() else {
            return;
        };
        if !env.has_sdk {
            return;
        }
        let dir = std::env::temp_dir().join(format!("neoveg_render_mute_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let src = dir.join("tom.wav");
        grava_wav_com_tom(&src, 400, 12_000);
        let imp = neoveg_engine::media::import_file(&src).expect("importa wav");
        let mut p = Project::new_default();
        let mut a1 = Track::new(TrackKind::Audio, "Voz");
        a1.events.push(Event::new(
            &imp.item,
            Ticks::ZERO,
            Ticks::from_millis_i64(300),
        ));
        p.media.push(imp.item);
        p.tracks = vec![a1];

        let out_on = dir.join("on.wav");
        let out_off = dir.join("off.wav");
        let on_s = out_on.display().to_string();
        let off_s = out_off.display().to_string();
        let corpo = format!(
            r#"
        var wav = vegas.Renderers.FindByFileExtension("wav").Templates[0];
        var len = Timecode.FromMilliseconds(250);
        var tr = vegas.Project.Tracks[0];
        if (vegas.Render(new RenderArgs {{ OutputFile = @"{on_s}", Start = new Timecode(), Length = len, RenderTemplate = wav }}) != RenderStatus.Complete)
            throw new System.Exception("render on: " + vegas.LastRenderError);
        tr.Mute = true;
        if (vegas.Render(new RenderArgs {{ OutputFile = @"{off_s}", Start = new Timecode(), Length = len, RenderTemplate = wav }}) != RenderStatus.Complete)
            throw new System.Exception("render off: " + vegas.LastRenderError);
        tr.Mute = false;"#
        );
        let Some((ctx, r)) = roda_script("render_mute", &corpo, p) else {
            let _ = std::fs::remove_dir_all(&dir);
            return;
        };
        r.unwrap();
        assert!(pico_wav_pcm16(&out_on) > 1000, "WAV ativo deve ter áudio");
        assert_eq!(pico_wav_pcm16(&out_off), 0, "WAV mutado deve ser silêncio");
        assert!(ctx.session.undo.is_empty(), "Mute restaurado não gera Undo");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Os scripts de fábrica em `scripts/` existem, compilam e executam de ponta
    /// a ponta: `AgruparEventosVideoEAudio.cs`, `RenderizarEmLote.cs` (por
    /// região, via camada de Forms) e `RenderizarTrilhasDeAudio.cs` (isolando
    /// cada stem com verificação real de energia PCM e restauração de Mute).
    #[test]
    fn scripts_de_fabrica_compilam_e_funcionam() {
        use neoveg_engine::model::{Event, Region, Track, TrackKind};
        use neoveg_engine::time::Ticks;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let scripts_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts");
        let mut names: Vec<String> = std::fs::read_dir(&scripts_dir)
            .expect("pasta scripts/")
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                (p.extension().and_then(|s| s.to_str()) == Some("cs"))
                    .then(|| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                    .flatten()
            })
            .collect();
        names.sort();
        for expected in [
            "AdicionarTimecode.cs",
            "AgruparEventosVideoEAudio.cs",
            "EstereoParaMono.cs",
            "ExportarCapitulos.cs",
            "ExportarLegendasFechadas.cs",
            "ExportarLegendasMultiplataforma.cs",
            "ExportarRegioesComoLegendas.cs",
            "ImportarLegendasFechadas.cs",
            "PromoverLegendasDeMidia.cs",
            "PromoverMarcadoresDeMidia.cs",
            "RedimensionarMidiaGerada.cs",
            "RemoverLetterbox.cs",
            "RemoverTimecode.cs",
            "RenderizarEmLote.cs",
            "RenderizarSequenciaDeImagens.cs",
            "RenderizarTrilhasDeAudio.cs",
            "RepararESuavizarTrecho.cs",
            "RestaurarFluxoFaltante.cs",
        ] {
            assert!(
                names.iter().any(|n| n == expected),
                "falta {expected} em {names:?}"
            );
        }

        let Ok(env) = find_dotnet_env() else {
            return;
        };
        if !env.has_sdk {
            return;
        }

        // 1) AgruparEventosVideoEAudio.cs: agrupa o par alinhado em 0 s e não
        // mexe no evento de vídeo solto em 5 s; Desfazer reverte o grupo.
        {
            let mut ctx = ScriptContext::new(projeto_com_eventos());
            run_cs_script(&scripts_dir.join("AgruparEventosVideoEAudio.cs"), &mut ctx).unwrap();
            let pr = &ctx.session.project;
            let gv = pr.tracks[0].events[0].group.expect("V1[0] agrupado");
            assert_eq!(
                pr.tracks[1].events[0].group,
                Some(gv),
                "A1[0] no mesmo grupo"
            );
            assert_eq!(
                pr.tracks[0].events[1].group, None,
                "V1[1] sem par fica solto"
            );
            assert_eq!(ctx.session.undo.len(), 1);
            ctx.execute("edit.undo").unwrap();
            assert_eq!(ctx.session.project.tracks[0].events[0].group, None);
        }

        let dir = std::env::temp_dir().join(format!("neoveg_scripts_fab_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let tone_wav = dir.join("voz.wav");
        let silence_wav = dir.join("fundo.wav");
        grava_wav_com_tom(&tone_wav, 600, 12_000);
        grava_wav_com_tom(&silence_wav, 600, 0);
        let imp_tone = neoveg_engine::media::import_file(&tone_wav).expect("importa tom");
        let imp_sil = neoveg_engine::media::import_file(&silence_wav).expect("importa silêncio");

        // 2) RenderizarEmLote.cs: escolhe "Cada região", troca o formato para
        // WAV usando os botões Remover/Adicionar e renderiza 2 regiões.
        {
            let batch_out = dir.join("lote");
            std::fs::create_dir_all(&batch_out).unwrap();
            let mut p = Project::new_default();
            let mut a1 = Track::new(TrackKind::Audio, "Voz");
            a1.events.push(Event::new(
                &imp_tone.item,
                Ticks::ZERO,
                Ticks::from_millis_i64(500),
            ));
            p.media.push(imp_tone.item.clone());
            p.tracks = vec![a1];
            p.regions = vec![
                Region {
                    id: neoveg_engine::model::new_id(),
                    start: Ticks::ZERO,
                    end: Ticks::from_millis_i64(200),
                    label: "Abertura".into(),
                },
                Region {
                    id: neoveg_engine::model::new_id(),
                    start: Ticks::from_millis_i64(250),
                    end: Ticks::from_millis_i64(450),
                    label: "Bloco 2".into(),
                },
            ];

            let step = AtomicUsize::new(0);
            let batch_out_s = batch_out.display().to_string();
            let ui = std::sync::Arc::new(RespondedorFn(move |req| match req {
                ScriptUiRequest::Form(f) => {
                    let round = step.fetch_add(1, Ordering::SeqCst);
                    let mut vals: Vec<ControlValue> = f
                        .controls
                        .iter()
                        .map(|c| ControlValue {
                            id: c.id,
                            text: c.text.clone(),
                            checked: c.checked,
                            selected: c.selected,
                            value: c.value,
                        })
                        .collect();
                    let mut btn_remove = None;
                    let mut btn_add = None;
                    let mut btn_ok = None;
                    let mut first_tb = true;
                    for (c, v) in f.controls.iter().zip(vals.iter_mut()) {
                        match c.kind {
                            Some(ControlKind::TextBox) if first_tb => {
                                v.text = batch_out_s.clone();
                                first_tb = false;
                            }
                            Some(ControlKind::RadioButton) => {
                                v.checked = c.text.starts_with("Cada região");
                            }
                            Some(ControlKind::ComboBox) => {
                                if let Some(idx) =
                                    c.items.iter().position(|it| it.starts_with("[WAV]"))
                                {
                                    v.selected = idx as i32;
                                }
                            }
                            Some(ControlKind::ListBox) => {
                                v.selected = 0;
                            }
                            Some(ControlKind::Button) => match c.text.as_str() {
                                "Remover" => btn_remove = Some(c.id),
                                "Adicionar" => btn_add = Some(c.id),
                                "Renderizar" => btn_ok = Some(c.id),
                                _ => {}
                            },
                            _ => {}
                        }
                    }
                    let clicked = match round {
                        0 => btn_remove,
                        1 => btn_add,
                        _ => btn_ok,
                    };
                    ScriptUiReply::Form {
                        closed: false,
                        result: None,
                        clicked,
                        values: vals,
                    }
                }
                _ => ScriptUiReply::NoUi,
            }));
            let opts = ScriptRunOptions {
                ui: Some(ui),
                force_forms_shim: true,
            };
            let mut ctx = ScriptContext::new(p);
            let msgs = run_cs_script_on_session_with(
                &scripts_dir.join("RenderizarEmLote.cs"),
                &mut ctx.session,
                &opts,
            )
            .unwrap();
            assert!(
                msgs.iter().any(|m| m.contains("2 arquivo(s) concluído(s)")),
                "{msgs:?}"
            );
            let r1 = batch_out.join("lote_01_Abertura.wav");
            let r2 = batch_out.join("lote_02_Bloco 2.wav");
            assert!(r1.is_file(), "esperava {}", r1.display());
            assert!(r2.is_file(), "esperava {}", r2.display());
            assert!(pico_wav_pcm16(&r1) > 1000);
            assert!(pico_wav_pcm16(&r2) > 1000);
        }

        // 3) RenderizarTrilhasDeAudio.cs: 3 trilhas (Voz com tom, Fundo em
        // silêncio e Muda já mutada). Só Voz e Fundo são exportadas; Voz tem
        // áudio, Fundo sai em silêncio e o Mute original é restaurado.
        {
            let stems_out = dir.join("stems");
            std::fs::create_dir_all(&stems_out).unwrap();
            let mut p = Project::new_default();
            let mut a1 = Track::new(TrackKind::Audio, "Voz");
            a1.events.push(Event::new(
                &imp_tone.item,
                Ticks::ZERO,
                Ticks::from_millis_i64(300),
            ));
            let mut a2 = Track::new(TrackKind::Audio, "Fundo");
            a2.events.push(Event::new(
                &imp_sil.item,
                Ticks::ZERO,
                Ticks::from_millis_i64(300),
            ));
            let mut a3 = Track::new(TrackKind::Audio, "Muda");
            a3.mute = true;
            a3.events.push(Event::new(
                &imp_tone.item,
                Ticks::ZERO,
                Ticks::from_millis_i64(300),
            ));
            p.media.push(imp_tone.item);
            p.media.push(imp_sil.item);
            p.tracks = vec![a1, a2, a3];

            let stems_out_s = stems_out.display().to_string();
            let ui = std::sync::Arc::new(RespondedorFn(move |req| match req {
                ScriptUiRequest::Form(f) => {
                    let mut vals: Vec<ControlValue> = f
                        .controls
                        .iter()
                        .map(|c| ControlValue {
                            id: c.id,
                            text: c.text.clone(),
                            checked: c.checked,
                            selected: c.selected,
                            value: c.value,
                        })
                        .collect();
                    let mut btn_ok = None;
                    let mut first_tb = true;
                    for (c, v) in f.controls.iter().zip(vals.iter_mut()) {
                        match c.kind {
                            Some(ControlKind::TextBox) if first_tb => {
                                v.text = stems_out_s.clone();
                                first_tb = false;
                            }
                            Some(ControlKind::Button) if c.text == "Renderizar" => {
                                btn_ok = Some(c.id);
                            }
                            _ => {}
                        }
                    }
                    ScriptUiReply::Form {
                        closed: false,
                        result: None,
                        clicked: btn_ok,
                        values: vals,
                    }
                }
                _ => ScriptUiReply::NoUi,
            }));
            let opts = ScriptRunOptions {
                ui: Some(ui),
                force_forms_shim: true,
            };
            let mut ctx = ScriptContext::new(p);
            let msgs = run_cs_script_on_session_with(
                &scripts_dir.join("RenderizarTrilhasDeAudio.cs"),
                &mut ctx.session,
                &opts,
            )
            .unwrap();
            assert!(
                msgs.iter().any(|m| m.contains("2 trilha(s) exportada(s)")),
                "{msgs:?}"
            );
            let s1 = stems_out.join("stem_01_Voz.wav");
            let s2 = stems_out.join("stem_02_Fundo.wav");
            let s3 = stems_out.join("stem_03_Muda.wav");
            assert!(s1.is_file(), "stem Voz ausente");
            assert!(s2.is_file(), "stem Fundo ausente");
            assert!(!s3.exists(), "trilha muda deve ser ignorada");
            assert!(pico_wav_pcm16(&s1) > 1000, "stem Voz precisa ter sinal");
            assert_eq!(
                pico_wav_pcm16(&s2),
                0,
                "stem Fundo precisa sair isolado em silêncio"
            );
            assert!(!ctx.session.project.tracks[0].mute);
            assert!(!ctx.session.project.tracks[1].mute);
            assert!(
                ctx.session.project.tracks[2].mute,
                "Mute original restaurado"
            );
            assert!(ctx.session.undo.is_empty(), "stems não deixam Undo sujo");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `AudioEvent.Channels` (`ChannelRemapping`) e `VideoEvent.VideoMotion` /
    /// `MaintainAspectRatio`: leitura não gera passo de Desfazer; mutações são
    /// aplicadas com precisão e entradas hostis falham atomicamente (§0.4).
    #[test]
    fn script_configura_canais_de_audio_e_video_motion() {
        use neoveg_engine::model::{AudioChannelMode, Curve};
        use neoveg_engine::time::Ticks;

        // Só leitura não gera Undo
        let p = projeto_com_eventos();
        let corpo_le = r#"
        var ve = (VideoEvent)vegas.Project.Tracks[0].Events[0];
        var b = ve.VideoMotion.Keyframes[0].Bounds;
        var ae = (AudioEvent)vegas.Project.Tracks[1].Events[0];
        vegas.ShowMessage(b.Width + "|" + ae.Channels);"#;
        let Some((ctx_le, r_le)) = roda_script("le_motion", corpo_le, p) else {
            return;
        };
        r_le.unwrap();
        assert!(ctx_le.session.undo.is_empty(), "só leitura não gera Undo");

        // Mutação de canais e Pan/Crop + segundo quadro-chave
        let mut p = projeto_com_eventos();
        p.settings.width = 1920;
        p.settings.height = 1080;
        let corpo_ed = r#"
        var ve = (VideoEvent)vegas.Project.Tracks[0].Events[0];
        ve.MaintainAspectRatio = false;
        ve.VideoMotion.ScaleToFill = false;
        var k0 = ve.VideoMotion.Keyframes[0];
        k0.ScaleBy(new VideoMotionVertex(0.5f, 0.5f));
        k0.MoveBy(new VideoMotionVertex(192f, -108f));
        k0.RotateBy(System.Math.PI / 2.0);
        k0.Type = VideoKeyframeType.Hold;
        k0.Smoothness = 40f;
        var k1 = new VideoMotionKeyframe(vegas.Project, Timecode.FromSeconds(2));
        ve.VideoMotion.Keyframes.Add(k1);
        var ae = (AudioEvent)vegas.Project.Tracks[1].Events[0];
        ae.Channels = ChannelRemapping.Swap;"#;
        let Some((ctx, r)) = roda_script("ed_motion", corpo_ed, p) else {
            return;
        };
        r.unwrap();
        let pr = &ctx.session.project;
        let ve = &pr.tracks[0].events[0];
        assert!(!ve.maintain_aspect);
        assert!(!ve.pan_crop_stretch_to_fill);
        assert_eq!(ve.pan_crop.keys.len(), 2);
        let k0 = &ve.pan_crop.keys[0];
        assert!((k0.value.size - 0.5).abs() < 1e-4, "size={}", k0.value.size);
        assert!((k0.value.cx - 0.6).abs() < 1e-4, "cx={}", k0.value.cx);
        assert!((k0.value.cy - 0.4).abs() < 1e-4, "cy={}", k0.value.cy);
        assert!((k0.value.rot - 90.0).abs() < 1e-3, "rot={}", k0.value.rot);
        assert!((k0.value.smoothness - 40.0).abs() < 1e-3);
        assert_eq!(k0.curve, Curve::Hold);
        assert_eq!(ve.pan_crop.keys[1].t, Ticks::from_secs_i64(2));
        assert_eq!(
            pr.tracks[1].events[0].audio_channels,
            AudioChannelMode::Swap
        );
        assert_eq!(ctx.session.undo.len(), 1);

        // Entrada hostil (ScaleBy com 0) recusa atomicamente sem tocar no projeto
        let corpo_bad = r#"
        var ve = (VideoEvent)vegas.Project.Tracks[0].Events[0];
        ve.MaintainAspectRatio = false;
        ve.VideoMotion.Keyframes[0].ScaleBy(new VideoMotionVertex(0f, 1f));"#;
        let Some((ctx_bad, r_bad)) = roda_script("bad_motion", corpo_bad, projeto_com_eventos())
        else {
            return;
        };
        assert!(r_bad.is_err());
        assert!(ctx_bad.session.project.tracks[0].events[0].maintain_aspect);
        assert!(ctx_bad.session.undo.is_empty());
    }

    /// Scripts de fábrica `EstereoParaMono.cs` e `RemoverLetterbox.cs` compilam
    /// e executam de ponta a ponta, incluindo separação real no Mixer e
    /// idempotência no remoção de letterbox/pillarbox.
    #[test]
    fn scripts_de_fabrica_estereo_para_mono_e_remover_letterbox() {
        use neoveg_engine::engine::audio::Mixer;
        use neoveg_engine::media::AudioData;
        use neoveg_engine::model::{
            AudioChannelMode, Event, MediaItem, MediaSource, Track, TrackKind,
        };
        use neoveg_engine::time::Ticks;
        use std::collections::HashMap;
        use std::sync::Arc;

        let Ok(env) = find_dotnet_env() else {
            return;
        };
        if !env.has_sdk {
            return;
        }
        let scripts_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts");

        // 1) EstereoParaMono.cs: divide evento estéreo (L=0.8, R=0.0) em duas
        // trilhas mono pareadas e agrupadas; Mixer prova canal L ativo e R mudo.
        {
            let sr = 48_000u32;
            let mut p = Project::new_default();
            let mid = neoveg_engine::model::new_id();
            let m = MediaItem {
                id: mid,
                name: "entrevista.wav".into(),
                source: MediaSource::File {
                    path: "entrevista.wav".into(),
                },
                duration: Some(Ticks::from_secs_i64(4)),
                has_video: false,
                has_audio: true,
                width: 0,
                height: 0,
                fps: None,
                info: String::new(),
                proxy_path: None,
            };
            let mut a1 = Track::new(TrackKind::Audio, "Voz");
            a1.events
                .push(Event::new(&m, Ticks::ZERO, Ticks::from_secs_i64(2)));
            p.media = vec![m];
            p.tracks = vec![a1];

            let mut ctx = ScriptContext::new(p);
            run_cs_script(&scripts_dir.join("EstereoParaMono.cs"), &mut ctx).unwrap();
            let pr = &ctx.session.project;
            assert_eq!(pr.tracks.len(), 2, "criou trilha direita logo abaixo");
            assert_eq!(pr.tracks[1].name, "Voz (Dir)");
            let ev_l = &pr.tracks[0].events[0];
            let ev_r = &pr.tracks[1].events[0];
            assert_eq!(ev_l.audio_channels, AudioChannelMode::LeftOnly);
            assert_eq!(ev_r.audio_channels, AudioChannelMode::RightOnly);
            assert!(ev_l.group.is_some() && ev_l.group == ev_r.group);

            let mut samples = Vec::with_capacity(sr as usize * 2 * 2);
            for _ in 0..(sr as usize * 2) {
                samples.push(0.8_f32); // L
                samples.push(0.0_f32); // R
            }
            let mut audio_map = HashMap::new();
            audio_map.insert(mid, Arc::new(AudioData::from_stereo(sr, samples)));

            // Isolando apenas a trilha direita, o áudio sai em silêncio (R=0)
            let mut p_right = pr.clone();
            p_right.tracks[0].mute = true;
            let mut out_r = vec![0.0_f32; 16 * 2];
            Mixer::new(sr).process(&p_right, &audio_map, 0, &mut out_r);
            assert!(out_r.iter().all(|v| v.abs() < 1e-5), "canal direito mudo");

            // Isolando apenas a trilha esquerda, ambos L e R tocam 0.8 (mono)
            let mut p_left = pr.clone();
            p_left.tracks[1].mute = true;
            let mut out_l = vec![0.0_f32; 16 * 2];
            Mixer::new(sr).process(&p_left, &audio_map, 0, &mut out_l);
            assert!((out_l[0] - 0.8).abs() < 1e-4 && (out_l[1] - 0.8).abs() < 1e-4);

            ctx.execute("edit.undo").unwrap();
            assert_eq!(ctx.session.project.tracks.len(), 1);
            assert_eq!(
                ctx.session.project.tracks[0].events[0].audio_channels,
                AudioChannelMode::Both
            );
        }

        // 2) RemoverLetterbox.cs: 4:3 (pillarbox), 2.4:1 (letterbox) e 16:9
        // (intacto) em projeto 1920x1080 + prova de idempotência na 2ª execução.
        {
            let mk_vid = |name: &str, w: u32, h: u32| MediaItem {
                id: neoveg_engine::model::new_id(),
                name: name.into(),
                source: MediaSource::File { path: name.into() },
                duration: Some(Ticks::from_secs_i64(10)),
                has_video: true,
                has_audio: false,
                width: w,
                height: h,
                fps: None,
                info: String::new(),
                proxy_path: None,
            };
            let m43 = mk_vid("clip43.mp4", 1440, 1080);
            let m24 = mk_vid("clip24.mp4", 1920, 800);
            let m169 = mk_vid("clip169.mp4", 1920, 1080);

            let mut p = Project::new_default();
            p.settings.width = 1920;
            p.settings.height = 1080;
            let mut v1 = Track::new(TrackKind::Video, "V1");
            v1.events = vec![
                Event::new(&m43, Ticks::ZERO, Ticks::from_secs_i64(2)),
                Event::new(&m24, Ticks::from_secs_i64(2), Ticks::from_secs_i64(2)),
                Event::new(&m169, Ticks::from_secs_i64(4), Ticks::from_secs_i64(2)),
            ];
            p.media = vec![m43, m24, m169];
            p.tracks = vec![v1];

            let mut ctx = ScriptContext::new(p);
            run_cs_script(&scripts_dir.join("RemoverLetterbox.cs"), &mut ctx).unwrap();
            let evs = &ctx.session.project.tracks[0].events;
            let s43 = evs[0].pan_crop.keys[0].value.size;
            let s24 = evs[1].pan_crop.keys[0].value.size;
            let s169 = evs[2].pan_crop.keys[0].value.size;
            assert!(
                (s43 - 0.75).abs() < 1e-4,
                "4:3 em 16:9 -> 0.75, obtido {s43}"
            );
            assert!(
                (s24 - (800.0 / 1080.0)).abs() < 1e-4,
                "2.4:1 em 16:9 -> 800/1080, obtido {s24}"
            );
            assert!((s169 - 1.0).abs() < 1e-4, "16:9 intacto, obtido {s169}");

            // Idempotência: rodar de novo mantém 0.75 (não dá zoom duplo)
            run_cs_script(&scripts_dir.join("RemoverLetterbox.cs"), &mut ctx).unwrap();
            let s43_again = ctx.session.project.tracks[0].events[0].pan_crop.keys[0]
                .value
                .size;
            assert!(
                (s43_again - 0.75).abs() < 1e-4,
                "segunda execução deve ser idempotente, obtido {s43_again}"
            );
        }
    }

    /// `Media.Effects` e `Project.CommandMarkers` (`CommandMarker`, `MarkerCommandType`):
    /// leitura pura não suja Undo; mutações preservam marcadores comuns e são
    /// revertidas em um passo de Desfazer.
    #[test]
    fn script_aplica_media_fx_e_command_markers() {
        use neoveg_engine::model::{FxKind, Marker, MarkerKind};
        use neoveg_engine::time::Ticks;

        let mut p = projeto_com_eventos();
        p.markers.push(Marker {
            id: neoveg_engine::model::new_id(),
            t: Ticks::from_secs_i64(1),
            label: "Comum".into(),
            kind: MarkerKind::Standard,
            ..Default::default()
        });
        p.markers.push(Marker {
            id: neoveg_engine::model::new_id(),
            t: Ticks::from_secs_i64(2),
            label: "Ini".into(),
            kind: MarkerKind::Command,
            command_type: "CEA608CC1".into(),
            command_arg: "Texto inicial".into(),
        });

        // Só leitura não gera Undo
        let corpo_le = r#"
        int nFx = 0;
        foreach (Media m in vegas.Project.MediaPool) { nFx += m.Effects.Count; }
        vegas.ShowMessage(nFx + "|" + vegas.Project.Markers.Count + "|" + vegas.Project.CommandMarkers.Count + "|" + vegas.Project.CommandMarkers[0].CommandType.Name);"#;
        let Some((ctx_le, r_le)) = roda_script("le_media_cmd", corpo_le, p.clone()) else {
            return;
        };
        r_le.unwrap();
        assert!(ctx_le.session.undo.is_empty(), "só leitura não gera Undo");
        assert_eq!(ctx_le.messages, vec!["0|1|1|CEA608CC1"]);

        // Mutação: Timecode na mídia + edição/adição de CommandMarkers
        let corpo_ed = r#"
        var tc = vegas.VideoFX.FindChildByUniqueID("Timecode");
        foreach (Media m in vegas.Project.MediaPool) {
            if (m.HasVideo()) { m.Effects.Add(new Effect(tc)); }
        }
        vegas.Project.CommandMarkers[0].SetCommand(MarkerCommandType.CEA608CC2, "Editado");
        vegas.Project.CommandMarkers.Add(new CommandMarker(
            Timecode.FromSeconds(5),
            new MarkerCommandType("CUSTOM"),
            "param",
            "nota"));"#;
        let Some((mut ctx, r)) = roda_script("ed_media_cmd", corpo_ed, p) else {
            return;
        };
        r.unwrap();
        let vid_id = ctx
            .session
            .project
            .media
            .iter()
            .find(|m| m.has_video)
            .unwrap()
            .id;
        assert_eq!(ctx.session.project.media_fx(vid_id).len(), 1);
        assert_eq!(
            ctx.session.project.media_fx(vid_id)[0].kind,
            FxKind::Timecode
        );
        assert_eq!(ctx.session.project.markers.len(), 3);
        assert_eq!(ctx.session.project.markers[0].kind, MarkerKind::Standard);
        assert_eq!(ctx.session.project.markers[0].label, "Comum");
        assert_eq!(ctx.session.project.markers[1].kind, MarkerKind::Command);
        assert_eq!(ctx.session.project.markers[1].command_type, "CEA608CC2");
        assert_eq!(ctx.session.project.markers[1].command_arg, "Editado");
        assert_eq!(ctx.session.project.markers[2].command_type, "CUSTOM");
        assert_eq!(ctx.session.project.markers[2].command_arg, "param");
        assert_eq!(ctx.session.project.markers[2].label, "nota");

        ctx.execute("edit.undo").unwrap();
        assert!(ctx.session.project.media_fx(vid_id).is_empty());
        assert_eq!(ctx.session.project.markers.len(), 2);
        assert_eq!(ctx.session.project.markers[1].command_type, "CEA608CC1");
    }

    /// Scripts de fábrica `AdicionarTimecode.cs`, `RemoverTimecode.cs`,
    /// `ImportarLegendasFechadas.cs` e `ExportarLegendasFechadas.cs` compilam
    /// e executam de ponta a ponta (incluindo round-trip SRT -> CommandMarkers -> VTT/SRT).
    #[test]
    fn scripts_de_fabrica_timecode_e_legendas_fechadas() {
        use crate::script_ui::{FileDialogMode, ScriptUiReply, ScriptUiRequest};
        use neoveg_engine::model::{FxKind, GenSpec, MarkerKind, MediaItem, MediaSource};
        use neoveg_engine::time::Ticks;

        let Ok(env) = find_dotnet_env() else {
            return;
        };
        if !env.has_sdk {
            return;
        }
        let scripts_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts");

        // 1) AdicionarTimecode.cs (idempotente, só mídias de vídeo) e RemoverTimecode.cs
        {
            let mut p = Project::new_default();
            let mv = MediaItem {
                id: neoveg_engine::model::new_id(),
                name: "video".into(),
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
            let vid_id = mv.id;
            let ma = MediaItem {
                id: neoveg_engine::model::new_id(),
                name: "som.wav".into(),
                source: MediaSource::File {
                    path: "som.wav".into(),
                },
                duration: Some(Ticks::from_secs_i64(2)),
                has_video: false,
                has_audio: true,
                width: 0,
                height: 0,
                fps: None,
                info: String::new(),
                proxy_path: None,
            };
            let aud_id = ma.id;
            p.media = vec![mv, ma];

            let mut ctx = ScriptContext::new(p);
            run_cs_script(&scripts_dir.join("AdicionarTimecode.cs"), &mut ctx).unwrap();
            assert_eq!(ctx.session.project.media_fx(vid_id).len(), 1);
            assert_eq!(
                ctx.session.project.media_fx(vid_id)[0].kind,
                FxKind::Timecode
            );
            assert!(
                ctx.session.project.media_fx(aud_id).is_empty(),
                "mídia só de áudio não recebe Timecode"
            );

            // Idempotência: 2ª execução não duplica efeito
            run_cs_script(&scripts_dir.join("AdicionarTimecode.cs"), &mut ctx).unwrap();
            assert_eq!(ctx.session.project.media_fx(vid_id).len(), 1);

            // RemoverTimecode.cs limpa e Undo restaura
            run_cs_script(&scripts_dir.join("RemoverTimecode.cs"), &mut ctx).unwrap();
            assert!(ctx.session.project.media_fx(vid_id).is_empty());
            ctx.execute("edit.undo").unwrap();
            assert_eq!(ctx.session.project.media_fx(vid_id).len(), 1);
        }

        // 2) ImportarLegendasFechadas.cs -> ExportarLegendasFechadas.cs (round-trip SRT -> VTT)
        {
            let dir =
                std::env::temp_dir().join(format!("neoveg_cc_roundtrip_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();

            let srt_in = dir.join("entrada.srt");
            let vtt_out = dir.join("saida.vtt");
            std::fs::write(
                &srt_in,
                "1\r\n00:00:01,000 --> 00:00:03,500\r\n<i>Olá mundo!</i>\r\n\r\n\
                 2\r\n00:00:05,000 --> 00:00:07,250\r\nLinha 1\r\nLinha 2\r\n",
            )
            .unwrap();

            let mut ctx = ScriptContext::new(Project::new_default());
            let srt_str = srt_in.display().to_string();
            let ui_open = std::sync::Arc::new(RespondedorFn(move |req| match req {
                ScriptUiRequest::FileDialog(spec) if spec.mode == FileDialogMode::Open => {
                    ScriptUiReply::File {
                        ok: true,
                        paths: vec![srt_str.clone()],
                    }
                }
                _ => ScriptUiReply::NoUi,
            }));
            let _ = run_cs_script_on_session_with(
                &scripts_dir.join("ImportarLegendasFechadas.cs"),
                &mut ctx.session,
                &ScriptRunOptions {
                    ui: Some(ui_open),
                    force_forms_shim: true,
                },
            )
            .unwrap();

            let cmds: Vec<_> = ctx
                .session
                .project
                .markers
                .iter()
                .filter(|m| m.kind == MarkerKind::Command)
                .collect();
            assert_eq!(
                cmds.len(),
                4,
                "2 legendas + 2 marcadores de limpeza: {cmds:?}"
            );
            assert_eq!(cmds[0].t, Ticks::from_millis_i64(1000));
            assert_eq!(cmds[0].command_type, "CEA608CC1");
            assert_eq!(cmds[0].command_arg, "Olá mundo!");
            assert_eq!(cmds[1].t, Ticks::from_millis_i64(3500));
            assert!(cmds[1].command_arg.is_empty());
            assert_eq!(cmds[2].t, Ticks::from_millis_i64(5000));
            assert_eq!(cmds[2].command_arg, "Linha 1\nLinha 2");
            assert_eq!(cmds[3].t, Ticks::from_millis_i64(7250));
            assert!(cmds[3].command_arg.is_empty());

            let vtt_str = vtt_out.display().to_string();
            let ui_save = std::sync::Arc::new(RespondedorFn(move |req| match req {
                ScriptUiRequest::FileDialog(spec) if spec.mode == FileDialogMode::Save => {
                    ScriptUiReply::File {
                        ok: true,
                        paths: vec![vtt_str.clone()],
                    }
                }
                _ => ScriptUiReply::NoUi,
            }));
            let _ = run_cs_script_on_session_with(
                &scripts_dir.join("ExportarLegendasFechadas.cs"),
                &mut ctx.session,
                &ScriptRunOptions {
                    ui: Some(ui_save),
                    force_forms_shim: true,
                },
            )
            .unwrap();

            let exported = std::fs::read_to_string(&vtt_out).unwrap();
            assert!(exported.starts_with("WEBVTT"), "{exported}");
            assert!(
                exported.contains("00:00:01.000 --> 00:00:03.500"),
                "{exported}"
            );
            assert!(exported.contains("Olá mundo!"), "{exported}");
            assert!(
                exported.contains("00:00:05.000 --> 00:00:07.250"),
                "{exported}"
            );
            assert!(exported.contains("Linha 1"), "{exported}");
            assert!(exported.contains("Linha 2"), "{exported}");

            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}
