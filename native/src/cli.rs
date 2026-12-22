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

fn strip(key: &str) -> bool {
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
    pub stdout: String,
    pub stderr: String,
}
fn capture(mut pipe: impl Read + Send + 'static) -> thread::JoinHandle<io::Result<String>> {
    thread::spawn(move || {
        let mut data = Vec::new();
        pipe.read_to_end(&mut data)?;
        Ok(String::from_utf8_lossy(&data).into_owned())
    })
}

pub fn run(
    mut cmd: Command,
    input: Vec<u8>,
    timeout: Duration,
    cancel: &AtomicBool,
) -> io::Result<Output> {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdin = child.stdin.take().unwrap();
    let writer = thread::spawn(move || stdin.write_all(&input));
    let out = capture(child.stdout.take().unwrap());
    let err = capture(child.stderr.take().unwrap());
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if cancel.load(Ordering::Relaxed) || start.elapsed() >= timeout {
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
            return Err(if cancel.load(Ordering::Relaxed) {
                io::ErrorKind::Interrupted
            } else {
                io::ErrorKind::TimedOut
            }
            .into());
        }
        thread::sleep(Duration::from_millis(40));
    };
    if status.success() {
        writer.join().map_err(|_| io::Error::other("stdin"))??;
    }
    Ok(Output {
        success: status.success(),
        stdout: out.join().map_err(|_| io::Error::other("stdout"))??,
        stderr: err.join().map_err(|_| io::Error::other("stderr"))??,
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Health {
    Checking,
    Ready,
    Missing,
    Offline,
    Timeout,
}
pub fn doctor(spec: &Value, cancel: &AtomicBool) -> Health {
    let Some(exe) = spec["cmd"][0].as_str() else {
        return Health::Missing;
    };
    let Ok(mut cmd) = command(exe) else {
        return Health::Missing;
    };
    if let Some(args) = spec["check"].as_array() {
        cmd.args(args.iter().skip(1).filter_map(Value::as_str));
    }
    match run(cmd, Vec::new(), Duration::from_secs(60), cancel) {
        Ok(out) if out.success => {
            let text = format!("{} {}", out.stdout, out.stderr)
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            if spec["bad"]
                .as_str()
                .is_some_and(|p| Regex::new(p).map_or(true, |r| r.is_match(&text)))
            {
                Health::Offline
            } else {
                Health::Ready
            }
        }
        Err(e) if e.kind() == io::ErrorKind::TimedOut => Health::Timeout,
        _ => Health::Offline,
    }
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
