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
