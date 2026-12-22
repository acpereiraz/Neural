#[cfg(windows)]
fn main() {
    use neural::usage::claude;
    match std::env::args().nth(1).as_deref() {
        Some("--claude-usage") => {
            if let Err(e) = claude::probe() {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        Some("--statusline") => {
            if claude::statusline().is_err() {
                std::process::exit(1);
            }
        }
        Some("--demo") => {
            if neural::mcp::demo().is_err() {
                std::process::exit(1);
            }
        }
        Some("--relay") => {
            let Some(path) = std::env::args_os().nth(2) else {
                std::process::exit(2)
            };
            if neural::mcp::relay(std::path::Path::new(&path)).is_err() {
                std::process::exit(1);
            }
        }
        _ => std::process::exit(2),
    }
}
#[cfg(not(windows))]
fn main() {}
