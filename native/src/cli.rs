use regex::Regex;
use serde_json::Value;
use std::{
    env,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

pub const PROVIDERS: [(&str, &str); 3] = [
    ("gemini", "Agy"),
    ("claude", "Claude"),
    ("chatgpt", "Codex"),
];
pub fn defaults() -> Value {
    serde_json::from_str(include_str!("../../config.json")).expect("bundled config")
}

pub(crate) fn strip(key: &str) -> bool {
    let k = key.to_ascii_uppercase();
    if matches!(
        k.as_str(),
        "CLAUDE_CONFIG_DIR" | "CLAUDE_CODE_GIT_BASH_PATH" | "CLAUDE_CODE_OAUTH_TOKEN"
    ) {
        return false;
    }
    matches!(
        k.as_str(),
        "CODEX_API_KEY" | "GEMINI_API_KEY" | "GOOGLE_API_KEY" | "GOOGLE_APPLICATION_CREDENTIALS"
    ) || [
        "CLAUDE",
        "ANTHROPIC_",
        "OPENAI_",
        "GOOGLE_GENAI_",
        "GOOGLE_CLOUD_",
    ]
    .iter()
    .any(|p| k.starts_with(p))
}

pub fn resolve(exe: &str) -> Option<PathBuf> {
    if Path::new(exe).is_absolute() {
        return Path::new(exe).is_file().then(|| PathBuf::from(exe));
    }
    let path = env::var_os("PATH")?;
    for dir in env::split_paths(&path).filter(|d| d.is_absolute()) {
        for ext in if cfg!(windows) {
            &[".exe", ".cmd", ".bat"][..]
        } else {
            &[""][..]
        } {
            let p = dir.join(format!("{exe}{ext}"));
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

pub fn command(exe: &str) -> io::Result<Command> {
    let mut cmd = Command::new(
        resolve(exe).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, exe.to_owned()))?,
    );
    for (key, _) in env::vars_os() {
        if strip(&key.to_string_lossy()) {
            cmd.env_remove(key);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    Ok(cmd)
}

pub struct Output {
    pub success: bool,
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}
fn capture(
    pipe: impl Read + Send + 'static,
    stdout: bool,
    tx: std::sync::mpsc::SyncSender<(bool, io::Result<Vec<u8>>)>,
) {
    use std::io::{BufRead, BufReader};
    thread::spawn(move || {
        let mut reader = BufReader::new(pipe);
        loop {
            let mut data = Vec::new();
            match reader.read_until(b'\n', &mut data) {
                Ok(0) => break,
                Ok(_) => {
                    if tx.send((stdout, Ok(data))).is_err() {
                        break;
                    }
                }
                Err(e) => {
                    let _ = tx.send((stdout, Err(e)));
                    break;
                }
            }
        }
    });
}

pub fn run(
    cmd: Command,
    input: Vec<u8>,
    timeout: Duration,
    cancel: &AtomicBool,
) -> io::Result<Output> {
    stream(cmd, input, timeout, cancel, |_| {})
}

pub fn terminate(child: &mut std::process::Child) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        if let Some(root) = env::var_os("SystemRoot") {
            let _ = Command::new(PathBuf::from(root).join("System32/taskkill.exe"))
                .creation_flags(0x08000000)
                .args(["/PID", &child.id().to_string(), "/T", "/F"])
                .output();
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

pub fn stream(
    mut cmd: Command,
    input: Vec<u8>,
    timeout: Duration,
    cancel: &AtomicBool,
    mut live: impl FnMut(&str),
) -> io::Result<Output> {
    use std::sync::mpsc::{RecvTimeoutError, sync_channel};
    if cancel.load(Ordering::Relaxed) {
        return Err(io::ErrorKind::Interrupted.into());
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdin = child.stdin.take().unwrap();
    let writer = thread::spawn(move || stdin.write_all(&input));
    let (tx, rx) = sync_channel(128);
    capture(child.stdout.take().unwrap(), true, tx.clone());
    capture(child.stderr.take().unwrap(), false, tx);
    let start = Instant::now();
    let mut exited = None;
    let mut stdout = String::new();
    let mut stderr = String::new();
    let mut disconnected = false;
    let mut failure = None;
    loop {
        if exited.is_none()
            && let Some(status) = child.try_wait()?
        {
            exited = Some((status, Instant::now()));
        }
        if let Some((status, ended)) = exited {
            if disconnected || ended.elapsed() >= Duration::from_secs(5) {
                if let Some(e) = failure {
                    return Err(e);
                }
                if status.success() && writer.is_finished() {
                    writer.join().map_err(|_| io::Error::other("stdin"))??;
                }
                return Ok(Output {
                    success: status.success(),
                    code: status.code(),
                    stdout,
                    stderr,
                });
            }
        } else if cancel.load(Ordering::Relaxed) || start.elapsed() >= timeout {
            terminate(&mut child);
            return Err(if cancel.load(Ordering::Relaxed) {
                io::ErrorKind::Interrupted
            } else {
                io::ErrorKind::TimedOut
            }
            .into());
        }

        if disconnected {
            thread::sleep(Duration::from_millis(25));
            continue;
        }
        match rx.recv_timeout(Duration::from_millis(25)) {
            Ok((out, Ok(bytes))) => {
                let line = String::from_utf8_lossy(&bytes);
                if out {
                    live(line.trim_end());
                    stdout.push_str(&line);
                } else {
                    stderr.push_str(&line);
                }
            }
            Ok((_, Err(e))) => failure = Some(e),
            Err(RecvTimeoutError::Disconnected) => disconnected = true,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Health {
    Checking,
    Ready,
    Missing,
    Offline,
    Timeout,
}
pub struct Diagnosis {
    pub health: Health,
    /// What the CLI answered, without e-mail addresses.
    pub detail: String,
    pub version: String,
}
pub fn diagnose(spec: &Value, cancel: &AtomicBool) -> Diagnosis {
    let result = |health, detail: &str| Diagnosis {
        health,
        detail: detail.into(),
        version: String::new(),
    };
    let ask = |args: &Value, seconds| {
        let mut cmd = command(spec["cmd"][0].as_str().unwrap_or("")).ok()?;
        cmd.args(
            args.as_array()
                .into_iter()
                .flatten()
                .skip(1)
                .filter_map(Value::as_str),
        );
        Some(run(cmd, Vec::new(), Duration::from_secs(seconds), cancel))
    };
    let out = match ask(&spec["check"], 60) {
        None => return result(Health::Missing, ""),
        Some(Err(e)) if e.kind() == io::ErrorKind::TimedOut => {
            return result(Health::Timeout, "sem resposta em 60s");
        }
        Some(Err(e)) => return result(Health::Offline, &e.to_string()),
        Some(Ok(out)) => out,
    };
    let text = format!("{} {}", out.stdout, out.stderr)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let bad = spec["bad"]
        .as_str()
        .is_some_and(|p| Regex::new(p).map_or(true, |r| r.is_match(&text)));
    let mail = Regex::new(r"[\w.+-]+@[\w-]+\.[\w.]+").unwrap();
    let version = Regex::new(r"\d+\.\d+(?:\.\d+)?").unwrap();
    Diagnosis {
        health: if out.success && !bad {
            Health::Ready
        } else {
            Health::Offline
        },
        detail: mail
            .replace_all(&text, "<e-mail>")
            .chars()
            .take(160)
            .collect(),
        version: match ask(&spec["version"], 20) {
            Some(Ok(v)) if spec["version"].is_array() => {
                version.find(&v.stdout).map_or("", |m| m.as_str()).into()
            }
            _ => String::new(),
        },
    }
}
pub fn doctor(spec: &Value, cancel: &AtomicBool) -> Health {
    diagnose(spec, cancel).health
}

pub fn login(provider: &str) -> io::Result<std::process::Child> {
    let (exe, args): (&str, &[&str]) = match provider {
        "gemini" => ("agy", &[]),
        "claude" => ("claude", &["auth", "login"]),
        "chatgpt" => ("codex", &["login"]),
        _ => return Err(io::ErrorKind::InvalidInput.into()),
    };
    let mut cmd = command(exe)?;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x00000010);
    }
    if let Some(home) = env::var_os("USERPROFILE") {
        cmd.current_dir(home);
    }
    cmd.args(args).spawn()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn subscription_environment() {
        for key in [
            "OpenAI_API_KEY",
            "ANTHROPIC_API_KEY",
            "CLAUDECODE",
            "GOOGLE_CLOUD_PROJECT",
            "GEMINI_API_KEY",
        ] {
            assert!(strip(key));
        }
        for key in ["PATH", "CLAUDE_CONFIG_DIR", "CLAUDE_CODE_OAUTH_TOKEN"] {
            assert!(!strip(key));
        }
    }
}
