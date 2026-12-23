use std::path::{Path, PathBuf};

/// `cargo test` builds examples/fake_cli.rs. With `--test NAME`, run `cargo build --examples` first.
pub fn fake_cli() -> PathBuf {
    let exe = Path::new(env!("CARGO_BIN_EXE_neural-cli")).with_file_name("examples/fake_cli.exe");
    assert!(exe.is_file(), "run cargo build --examples first");
    exe
}
/// Codex and Claude are often installed as .cmd files, so the tests go through one.
pub fn shim(dir: &Path) -> PathBuf {
    let shim = dir.join("fixture.cmd");
    let text = format!(
        "@echo off\r\nif \"%~1\"==\"--version\" (echo 1.2.3& exit /b 0)\r\nif \"%~1\"==\"--help\" (echo --mode plan accept-edits -s read-only workspace-write& exit /b 0)\r\n\"{}\" %*\r\n",
        fake_cli().display()
    );
    std::fs::write(&shim, text).unwrap();
    shim
}
