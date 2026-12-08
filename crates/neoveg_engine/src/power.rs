//! Impede o computador de suspender enquanto o Neoveg renderiza, grava ou
//! captura (§0: uma render de horas não pode morrer porque o PC dormiu).
//!
//! Fronteira FFI do sistema operacional (AGENTS.md §0.3, exceção "energia do
//! SO"): no Windows, uma chamada a `SetThreadExecutionState`, sem ponteiros.
#![allow(unsafe_code)]

/// Enquanto existir, o sistema não suspende por inatividade (a tela ainda pode
/// apagar). Criado e solto na mesma thread de vida longa (a da interface): no
/// Windows o pedido vale para a thread que o fez.
pub struct KeepAwake {
    _private: (),
}

impl KeepAwake {
    /// Pede ao sistema para não suspender. Falha em silêncio: sem o pedido, o
    /// trabalho continua (só o risco de suspender volta).
    pub fn acquire() -> Self {
        #[cfg(windows)]
        {
            use windows::Win32::System::Power::{
                SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED,
            };
            // SAFETY: só recebe flags por valor; não há ponteiro nem estado
            // compartilhado com Rust. O retorno (estado anterior) é ignorado.
            let _ = unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
        }
        // shortcut: Linux (systemd-inhibit) e macOS (IOPMAssertion) ainda não pedem; fazer quando portarmos para lá
        KeepAwake { _private: () }
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            use windows::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS};
            // SAFETY: mesma chamada, só flags por valor; devolve o padrão do sistema.
            let _ = unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pedir e soltar não trava nem falha, mesmo repetido.
    #[test]
    fn pedir_e_soltar_nao_falha() {
        for _ in 0..3 {
            let a = KeepAwake::acquire();
            drop(a);
        }
    }
}

/// Segundos entre o fim da renderização e o desligamento: dá tempo de
/// cancelar (`shutdown /a` no Windows, `shutdown -c` no Linux).
pub const SHUTDOWN_DELAY_SECS: u32 = 60;

/// Comando do sistema que desliga o computador daqui a `delay_secs`.
fn shutdown_command(windows: bool, delay_secs: u32) -> (&'static str, Vec<String>) {
    if windows {
        (
            "shutdown",
            vec!["/s".into(), "/t".into(), delay_secs.to_string()],
        )
    } else {
        // `shutdown` do Linux/macOS agenda em minutos
        let mins = delay_secs.div_ceil(60).max(1);
        ("shutdown", vec!["-h".into(), format!("+{mins}")])
    }
}

/// Agenda o desligamento do computador (*Desligar ao terminar a renderização*).
pub fn schedule_shutdown(delay_secs: u32) -> Result<(), String> {
    let (prog, args) = shutdown_command(cfg!(windows), delay_secs);
    let status = std::process::Command::new(prog)
        .args(&args)
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{prog} terminou com {status}"))
    }
}

#[cfg(test)]
mod shutdown_tests {
    use super::shutdown_command;

    #[test]
    fn comando_de_desligar_com_espera() {
        let (p, a) = shutdown_command(true, 60);
        assert_eq!((p, a.join(" ").as_str()), ("shutdown", "/s /t 60"));
        let (_, a) = shutdown_command(false, 60);
        assert_eq!(a.join(" "), "-h +1");
        // menos de um minuto arredonda para cima; nunca "agora" (+0)
        assert_eq!(shutdown_command(false, 0).1.join(" "), "-h +1");
        assert_eq!(shutdown_command(false, 61).1.join(" "), "-h +2");
    }
}
