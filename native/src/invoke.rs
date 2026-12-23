use crate::{cli, protocol};
use regex::Regex;
use serde_json::{Value, json};
use std::{io, path::Path, sync::atomic::AtomicBool, time::Duration};

pub struct Invocation<'a> {
    pub provider: &'a str,
    pub spec: &'a Value,
    pub args: &'a [String],
    pub session: Option<&'a str>,
    pub permission: &'a str,
    pub cwd: &'a Path,
    pub attachments: &'a Path,
    pub timeout: Duration,
}

pub fn strings(v: &Value) -> io::Result<Vec<String>> {
    if v.is_null() {
        return Ok(Vec::new());
    }
    v.as_array()
        .ok_or(io::ErrorKind::InvalidData)?
        .iter()
        .map(|a| {
            a.as_str()
                .map(String::from)
                .ok_or(io::ErrorKind::InvalidData.into())
        })
        .collect()
}

fn deny(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, msg.to_owned())
}

impl Invocation<'_> {
    fn prepare(&self) -> io::Result<(String, Vec<String>, Vec<String>)> {
        let mut base = strings(&self.spec["cmd"])?;
        if base.is_empty() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let exe = base.remove(0);
        let perms = &self.spec["permissions"];
        let perm = strings(&perms[self.permission])?;
        if perm.is_empty() && (self.permission == "plan" || !perms.is_null()) {
            return Err(deny("O provedor não suporta o modo selecionado"));
        }
        let mut extra = self.args.to_vec();
        if let Some(id) = self.session {
            if !Regex::new(r"^[\w-]{8,}$").unwrap().is_match(id) {
                return Err(deny("Sessão inválida"));
            }
            extra.extend(
                strings(&self.spec["resume"])?
                    .iter()
                    .map(|a| a.replace("{session}", id)),
            );
        }
        if self.permission == "plan" {
            let required = match self.provider {
                "gemini" => ["--mode", "plan"],
                "chatgpt" => ["-s", "read-only"],
                "claude" => ["--permission-mode", "plan"],
                _ => return Err(deny("Provedor desconhecido")),
            };
            let mut reserved = vec![
                "--sandbox",
                "--permission-mode",
                "--mode",
                "--dangerously-skip-permissions",
                "--dangerously-bypass-approvals-and-sandbox",
                "--approve-for-me",
                "-s",
            ];
            for v in perms
                .as_object()
                .into_iter()
                .flatten()
                .flat_map(|(_, v)| v.as_array())
                .flatten()
                .filter_map(Value::as_str)
            {
                if v.starts_with('-') {
                    reserved.push(v);
                }
            }
            if perm != required
                || base
                    .iter()
                    .chain(&extra)
                    .any(|a| reserved.contains(&a.split('=').next().unwrap()))
                || self.spec["version"].is_null()
            {
                return Err(deny("Argumentos incompatíveis com o modo de planejamento"));
            }
        }
        base.extend(perm.iter().cloned());
        base.extend(extra);
        Ok((exe, base, perm))
    }

    fn check_flags(
        &self,
        exe: &str,
        permissions: &[String],
        cancel: &AtomicBool,
    ) -> io::Result<Option<String>> {
        if permissions.is_empty() || self.spec["version"].is_null() {
            return Ok(None);
        }
        let mut version = cli::command(exe)?;
        version.args(strings(&self.spec["version"])?.into_iter().skip(1));
        let v = cli::run(version, vec![], Duration::from_secs(20), cancel)?;
        let text = format!("{} {}", v.stdout, v.stderr);
        let Some(version) = Regex::new(r"\d+\.\d+(?:\.\d+)?").unwrap().find(&text) else {
            return Err(deny("Versão da CLI desconhecida"));
        };
        let version = version.as_str().to_owned();
        let mut help = cli::command(exe)?;
        if self.spec["cmd"][1] == "exec" {
            help.arg("exec");
        }
        help.arg("--help");
        let result = cli::run(help, vec![], Duration::from_secs(10), cancel)?;
        let text = format!("{}\n{}", result.stdout, result.stderr);
        if !result.success
            // Rules such as Bash(cargo test:*) are values that no help text lists.
            || permissions.iter().filter(|p| !p.contains('(')).any(|flag| {
                !text
                    .split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_'))
                    .any(|s| s == flag)
            })
        {
            return Err(deny(
                "A CLI instalada não confirmou as permissões solicitadas",
            ));
        }
        Ok(Some(version))
    }

    pub fn invoke(
        &self,
        prompt: &str,
        cancel: &AtomicBool,
        mut emit: impl FnMut(Value),
    ) -> io::Result<protocol::Reply> {
        let (exe, args, perm) = self.prepare()?;
        let mut cmd = cli::command(&exe)?;
        let version = self.check_flags(&exe, &perm, cancel)?;
        cmd.current_dir(self.cwd);
        if self.provider == "claude" && args.iter().any(|a| a == "--mcp-config") {
            cmd.env("MCP_CONNECTION_NONBLOCKING", "false")
                .env("ENABLE_TOOL_SEARCH", "false");
        }
        let mut as_arg = false;
        for a in &args {
            match a.as_str() {
                "{attach}" => {
                    std::fs::create_dir_all(self.attachments)?;
                    cmd.arg(self.attachments);
                }
                "{prompt}" => {
                    as_arg = true;
                    cmd.arg(prompt);
                }
                _ => {
                    cmd.arg(a);
                }
            }
        }
        let input = if as_arg {
            vec![]
        } else if self.spec["stream_input"] == true {
            format!("{}\n", json!({"event":"user","message":{"content":prompt}})).into_bytes()
        } else {
            prompt.as_bytes().to_vec()
        };
        let result = cli::stream(cmd, input, self.timeout, cancel, |line| {
            protocol::live(line, |mut event| {
                event["warrior"] = json!(self.provider);
                emit(event);
            })
        })?;
        let mut reply = protocol::decode(self.spec, result.success, &result.stdout, &result.stderr);
        reply.version = version;
        Ok(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plan_and_resume() {
        let cfg = cli::defaults();
        for (provider, _) in cli::PROVIDERS {
            let mut call = Invocation {
                provider,
                spec: &cfg["warriors"][provider],
                permission: "plan",
                args: &[],
                session: Some("session-1234"),
                cwd: Path::new("."),
                attachments: Path::new("."),
                timeout: Duration::from_secs(1),
            };
            let (_, argv, _) = call.prepare().unwrap();
            assert!(argv.iter().any(|s| s == "session-1234"));
            let flags = ["--mode=accept-edits".into()];
            call.args = &flags;
            assert_eq!(
                call.prepare().unwrap_err().kind(),
                io::ErrorKind::PermissionDenied
            );
        }
    }
}
