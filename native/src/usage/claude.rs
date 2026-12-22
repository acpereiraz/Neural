use super::{Sample, window};
use crate::{
    cli,
    engine::{Result, now},
    routing::Window,
};

use serde_json::{Value, json};
use std::{
    env, fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    thread,
    time::{Duration, Instant},
};

fn cache_path() -> Result<PathBuf> {
    Ok(PathBuf::from(
        env::var_os("USERPROFILE")
            .or_else(|| env::var_os("HOME"))
            .ok_or("Perfil indisponível")?,
    )
    .join(".neural/claude-limits.json"))
}
/// A folder the user already trusted in Claude Code.
fn trusted(config: &[u8]) -> Option<PathBuf> {
    serde_json::from_slice::<Value>(config).ok()?["projects"]
        .as_object()?
        .iter()
        .filter(|(_, v)| v["hasTrustDialogAccepted"] == true)
        .map(|(path, _)| PathBuf::from(path))
        .find(|path| path.is_dir())
}
pub fn cached() -> Result<Sample> {
    let mut sample: Sample = serde_json::from_slice(&fs::read(cache_path()?)?)?;
    if sample.checked > now() || sample.checked <= 0. {
        return Err("Horário inválido".into());
    }
    sample.windows.retain(|w| {
        w.group.is_empty()
            && matches!(w.minutes, Some(300 | 10080))
            && w.left.is_some_and(|n| (0.0..=100.).contains(&n))
    });
    if sample.windows.is_empty() {
        return Err("Sem leitura".into());
    }
    Ok(sample)
}
fn save(data: &Value, path: &Path) -> Result<Vec<Window>> {
    let mut windows = Vec::new();
    for (name, minutes) in [("five_hour", 300), ("seven_day", 10080)] {
        let info = &data["rate_limits"][name];
        if let Some(used) = info["used_percentage"]
            .as_f64()
            .filter(|p| (0.0..=100.).contains(p))
        {
            windows.push(window(
                "",
                Some(minutes),
                Some(100. - used),
                &info["resets_at"],
            ));
        }
    }
    if !windows.is_empty() {
        let folder = path.parent().ok_or("Pasta inválida")?;
        fs::create_dir_all(folder)?;
        let mut tmp = tempfile::NamedTempFile::new_in(folder)?;
        serde_json::to_writer(&mut tmp, &json!({"checked":now(),"windows":windows}))?;
        tmp.persist(path)?;
    }
    Ok(windows)
}
fn format_line(windows: &[Window], at: f64) -> String {
    let mut parts = vec![];
    for w in windows {
        if w.reset.is_some_and(|t| t <= at) {
            continue;
        }
        let label = if w.minutes == Some(300) {
            "5h"
        } else {
            "Semanal"
        };
        let Some(left) = w.left else { continue };
        let mut s = format!("{label}: {left:.1}% livre");
        if let Some(reset) = w.reset {
            let min = ((reset - at) / 60.).ceil() as u64;
            s.push_str(" · renova em ");
            if min >= 1440 {
                s.push_str(&format!("{}d ", min / 1440));
            }
            s.push_str(&format!("{}h {:02}m", min / 60 % 24, min % 60));
        }
        parts.push(s);
    }
    if parts.is_empty() {
        "Claude · aguardando dados do plano".into()
    } else {
        parts.join(" | ")
    }
}
pub fn statusline() -> Result<()> {
    let data: Value = serde_json::from_reader(io::stdin().lock().take(1024 * 1024))?;
    let windows = save(&data, &cache_path()?)?;
    println!("{}", format_line(&windows, now()));
    Ok(())
}
fn menu(text: &str) -> bool {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
        .contains("/usage show session cost, plan usage")
}

// A private pseudo-terminal, never the user's terminal. Only allow Enter when Claude
// displays the built-in /usage completion. No confirmation of login or trust prompts.
pub fn refresh(cancel: &AtomicBool) -> Result<Sample> {
    let exe = env::current_exe()?.with_file_name("neural-probe.exe");
    let mut command = cli::command(exe.to_str().ok_or("Caminho inválido")?)?;
    command
        .arg("--claude-usage")
        .env("NEURAL_PRIVATE_CONSOLE", "1");
    let began = now();
    cli::run(command, vec![], Duration::from_secs(18), cancel)?;
    if let Ok(sample) = cached()
        && sample.checked >= began
    {
        return Ok(sample);
    }
    Err("Claude sem atualização".into())
}
#[cfg(windows)]
pub fn probe() -> Result<Sample> {
    let exe = cli::resolve("claude").ok_or("Claude ausente")?;
    if cfg!(windows)
        && !exe
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
    {
        return Err("Claude exige executável nativo".into());
    }
    let this = env::current_exe()?;
    let path = this
        .to_str()
        .ok_or("Caminho inválido")?
        .replace('\\', "/")
        .replace('\'', "'\\''");
    let settings =
        json!({"statusLine":{"type":"command","command":format!("'{path}' --statusline")}})
            .to_string();
    let mut cmd = std::process::Command::new(exe);
    // Claude asks for trust in a new folder, and that answer belongs to the user.
    let trusted = env::var_os("USERPROFILE")
        .and_then(|home| trusted(&fs::read(Path::new(&home).join(".claude.json")).ok()?));
    cmd.current_dir(match &trusted {
        Some(folder) => folder,
        None => this.parent().ok_or("Pasta inválida")?,
    });
    cmd.args([
        "--strict-mcp-config",
        "--setting-sources",
        "",
        "--settings",
        &settings,
        "--tools",
        "",
    ]);
    for (key, _) in env::vars_os() {
        if cli::strip(&key.to_string_lossy()) {
            cmd.env_remove(key);
        }
    }
    cmd.env("DISABLE_AUTOUPDATER", "1");
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::Console::*;
    let mut attached = [0; 2];
    // Refuse a shared console even if someone runs the probe manually.
    if env::var_os("NEURAL_PRIVATE_CONSOLE").is_none()
        || unsafe { GetConsoleProcessList(attached.as_mut_ptr(), 2) } != 1
        || attached[0] != std::process::id()
    {
        return Err("Console privado necessário".into());
    }
    cmd.env_remove("NEURAL_PRIVATE_CONSOLE");
    let input = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("CONIN$")?;
    let output = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("CONOUT$")?;
    let visible = || -> Result<String> {
        let mut buf = [0u16; 16000];
        let mut read = 0;
        // Handles remain owned by this helper throughout the synchronous calls.
        if unsafe {
            ReadConsoleOutputCharacterW(
                output.as_raw_handle(),
                buf.as_mut_ptr(),
                buf.len() as u32,
                COORD { X: 0, Y: 0 },
                &mut read,
            )
        } == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        Ok(String::from_utf16_lossy(&buf[..read as usize])
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "))
    };
    let keys = |text: &str| -> Result<()> {
        let mut events = Vec::new();
        for ch in text.encode_utf16() {
            for down in [1, 0] {
                events.push(INPUT_RECORD {
                    EventType: KEY_EVENT as u16,
                    Event: INPUT_RECORD_0 {
                        KeyEvent: KEY_EVENT_RECORD {
                            bKeyDown: down,
                            wRepeatCount: 1,
                            wVirtualKeyCode: if ch < 32 { ch } else { 0 },
                            wVirtualScanCode: 0,
                            uChar: KEY_EVENT_RECORD_0 { UnicodeChar: ch },
                            dwControlKeyState: 0,
                        },
                    },
                });
            }
        }
        let mut sent = 0;
        // Only the private console created by the parent receives these key events.
        if unsafe {
            WriteConsoleInputW(
                input.as_raw_handle(),
                events.as_ptr(),
                events.len() as u32,
                &mut sent,
            )
        } == 0
            || sent as usize != events.len()
        {
            return Err(io::Error::last_os_error().into());
        }
        Ok(())
    };
    let started = now();
    let mut child = cmd
        .stdin(input.try_clone()?)
        .stdout(output.try_clone()?)
        .stderr(output.try_clone()?)
        .spawn()?;
    let mut phase = 0;
    let result = (|| -> Result<Sample> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(14) && child.try_wait()?.is_none() {
            if let Ok(s) = cached()
                && s.checked >= started
            {
                return Ok(s);
            }
            thread::sleep(Duration::from_millis(150));
            let text = visible()?;
            keys(match phase {
                0 if text.contains("aguardando dados do plano") => "/usage",
                1 if menu(&text) => "\r",
                2 if text.contains("Current week (all models)") && text.contains("% used") => {
                    "\x1b"
                }
                _ => continue,
            })?;
            phase += 1;
        }
        Err(format!("Claude não atualizou o saldo (etapa {phase})").into())
    })();
    let _ = keys("\x03\x03");
    for _ in 0..10 {
        if matches!(child.try_wait(), Ok(Some(_))) {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    if matches!(child.try_wait(), Ok(None)) {
        cli::terminate(&mut child);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quota_fields_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("limits.json");
        let rows=save(&json!({"transcript_path":"private","rate_limits":{"five_hour":{"used_percentage":25,"resets_at":13660},"seven_day":{"used_percentage":72,"resets_at":182830}}}),&path).unwrap();
        let line = format_line(&rows, 10000.);
        assert!(
            line.contains("5h: 75.0% livre · renova em 1h 01m")
                && line.contains("Semanal: 28.0% livre · renova em 2d 0h 01m")
        );
        assert!(!format_line(&rows, 13660.).contains("5h:"));
        save(&json!({}), &path).unwrap();
        let raw = fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("private"));
        assert_eq!(
            serde_json::from_str::<Sample>(&raw).unwrap().windows.len(),
            2
        );
    }
    #[test]
    fn only_folders_trusted_by_the_user() {
        let dir = tempfile::tempdir().unwrap();
        let (new, old) = (dir.path().join("a"), dir.path().join("b"));
        fs::create_dir(&new).unwrap();
        fs::create_dir(&old).unwrap();
        let config = |old_trust: bool| {
            json!({"projects":{
                new.to_str().unwrap():{"hasTrustDialogAccepted":false},
                dir.path().join("aa").to_str().unwrap():{"hasTrustDialogAccepted":true},
                old.to_str().unwrap():{"hasTrustDialogAccepted":old_trust}
            }})
            .to_string()
        };
        assert_eq!(trusted(config(true).as_bytes()), Some(old.clone()));
        assert_eq!(trusted(config(false).as_bytes()), None);
        assert_eq!(trusted(b"{}"), None);
    }
    #[test]
    fn only_confirm_usage() {
        assert!(menu(
            "/usage    Show session cost, plan usage, and activity stats"
        ));
        for text in [
            "/usage",
            "Trust this folder?",
            "/usage-credits Configure usage credits",
        ] {
            assert!(!menu(text));
        }
    }
}
