//! Regressão da issue #222: a saída da CLI para um pipe já fechado
//! (`neoveg --list-commands | head -1`) não pode entrar em pânico.

use std::process::{Command, Stdio};

/// Executa o binário com o stdout ligado a um pipe cujo lado de leitura é
/// fechado logo depois do início, como faz `head` ao terminar.
fn run_with_closed_stdout(args: &[&str]) -> std::process::Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_neoveg"))
        .args(args)
        .env("NEOVEG_LANG", "pt")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("inicia o neoveg");
    drop(child.stdout.take());
    child.wait_with_output().expect("espera o neoveg")
}

#[test]
fn saida_para_pipe_fechado_encerra_sem_panico() {
    for args in [
        &["--list-commands"][..],
        &["--list-commands", "--json"],
        &["--help"],
    ] {
        let out = run_with_closed_stdout(args);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            !stderr.contains("erro interno") && !stderr.contains("panicked"),
            "{args:?} entrou em pânico: {stderr}"
        );
        assert_eq!(out.status.code(), Some(0), "{args:?}: {stderr}");
    }
}
