//! Runs the expect scripts against the built binary. Each skips itself when
//! a tool it needs is not installed, or fails if `HM_TEST_ALL` is set. None can
//! reach a real model (`setup.sh`).

use std::process::Command;

fn passes(script: &str) {
    let path = format!("{}/tests/{script}", env!("CARGO_MANIFEST_DIR"));
    let status = Command::new("sh")
        .arg(path)
        .env("HM", env!("CARGO_BIN_EXE_hm"))
        .status()
        .expect("sh");
    assert!(status.success(), "tests/{script} failed");
}

#[test]
fn menu_works_on_a_pty_and_restores_the_terminal() {
    passes("pty.sh");
}

#[test]
fn the_zsh_hook_acts_in_the_users_shell() {
    passes("zsh_hook.sh");
}

#[test]
fn the_bash_hook_acts_in_the_users_shell() {
    passes("bash_hook.sh");
}
