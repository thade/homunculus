//! Runs tests/pty.sh against the built binary. The script skips itself when
//! `expect` is not installed, so this never fails for want of a tool.

use std::process::Command;

#[test]
fn menu_works_on_a_pty_and_restores_the_terminal() {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/pty.sh");
    let status = Command::new("sh")
        .arg(script)
        .env("HM", env!("CARGO_BIN_EXE_hm"))
        .status()
        .expect("sh");
    assert!(status.success(), "tests/pty.sh failed");
}
