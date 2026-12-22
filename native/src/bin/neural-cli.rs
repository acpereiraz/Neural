//! The command line of Neural, without the desktop window.
use neural::{
    cli,
    engine::{Engine, Mode, Request, Result},
    profile, settings, stats,
    store::Store,
};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::atomic::AtomicBool};

const HELP: &str = "\
Uso: neural-cli [opções] <tarefa> [outra tarefa…]

Várias tarefas rodam em paralelo.

  --cwd PASTA            projeto onde os agentes trabalham (padrão: pasta atual)
  --level 1-9            escolhe o agente e pula a classificação
  --strategy NOME        modelo de orquestração
  --plan                 divide a tarefa e roda as partes em paralelo
  --resume ID            continua um plano interrompido
  --permission MODO      plan, edits, auto ou bypass
  --verify COMANDO       comando que comprova o resultado, como \"cargo test\"
  --estimate             estima os tokens sem executar
  --stats                uso e economia de tokens
  --doctor               confere a instalação e o login das três IAs
  --import PASTA         traz o histórico de um perfil da versão anterior
  --backup-to PASTA      copia o perfil para uma pasta nova
  --restore CÓPIA PASTA  valida uma cópia e restaura em uma pasta nova
  --home PASTA           perfil usado (padrão: NEURAL_HOME ou o perfil do aplicativo)";

#[derive(Default)]
struct Options {
    tasks: Vec<String>,
    cwd: Option<PathBuf>,
    home: Option<PathBuf>,
    level: Option<u8>,
    strategy: Option<String>,
    permission: Option<String>,
    verify: Option<String>,
    resume: Option<String>,
    action: String,
    paths: Vec<PathBuf>,
}
fn parse(mut args: impl Iterator<Item = String>) -> Result<Options> {
    let mut o = Options::default();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("Falta o valor de {arg}"));
        match arg.as_str() {
            "--cwd" => o.cwd = Some(value()?.into()),
            "--home" => o.home = Some(value()?.into()),
            "--strategy" => o.strategy = Some(value()?),
            "--permission" => o.permission = Some(value()?),
            "--verify" => o.verify = Some(value()?),
            "--resume" => o.resume = Some(value()?),
            "--level" => {
                o.level = Some(
                    value()?
                        .parse()
                        .ok()
                        .filter(|n| (1..=9).contains(n))
                        .ok_or("O nível vai de 1 a 9")?,
                )
            }
            "--import" | "--backup-to" => {
                o.paths = vec![value()?.into()];
                o.action = arg;
            }
            "--restore" => {
                o.paths = vec![value()?.into(), value()?.into()];
                o.action = arg;
            }
            "--plan" | "--estimate" | "--stats" | "--doctor" | "--help" => o.action = arg,
            "-h" => o.action = "--help".into(),
            _ if arg.starts_with("--") => return Err(format!("Opção desconhecida: {arg}").into()),
            _ => o.tasks.push(arg),
        }
    }
    Ok(o)
}
fn doctor(cfg: &Value) -> bool {
    let mut ready = true;
    for (key, label) in cli::PROVIDERS {
        let spec = &cfg["warriors"][key];
        let state = cli::doctor(spec, &AtomicBool::new(false));
        let ok = state == cli::Health::Ready;
        ready &= ok;
        println!("[{}] {label}", if ok { "OK" } else { "X" });
        let help = match state {
            cli::Health::Missing => &spec["install"],
            cli::Health::Ready => continue,
            _ => &spec["login"],
        };
        println!("     {}", help.as_str().unwrap_or(""));
    }
    ready
}
fn show(e: &Value) {
    let text = |k: &str| e[k].as_str().unwrap_or("");
    match text("type") {
        "dispatch" => eprintln!("[{} {}] {}…", text("tier"), e["level"], text("agent")),
        "result" if e["ok"] != true => eprintln!("  {}: {}", text("agent"), text("status")),
        "planned" => {
            for (i, part) in e["subtasks"].as_array().into_iter().flatten().enumerate() {
                eprintln!(
                    "  {}. {}",
                    i + 1,
                    part.as_str().unwrap_or("").lines().next().unwrap_or("")
                );
            }
        }
        "verify" => eprintln!(
            "  verificação: {}",
            if e["ok"] == true { "passou" } else { "falhou" }
        ),
        "waiting" => eprintln!("  aguardando: {}", text("reason")),
        _ => {}
    }
}
fn run() -> Result<bool> {
    let o = parse(std::env::args().skip(1))?;
    if o.action == "--help" {
        println!("{HELP}");
        return Ok(true);
    }
    let home = o
        .home
        .or_else(|| std::env::var_os("NEURAL_HOME").map(PathBuf::from))
        .unwrap_or_else(settings::home);
    let mut path = o.paths.iter();
    let mut path = || std::path::absolute(path.next().unwrap());
    match o.action.as_str() {
        "--backup-to" => {
            profile::export(&home, &path()?)?;
            return Ok(true);
        }
        "--restore" => {
            profile::restore(&path()?, &path()?)?;
            return Ok(true);
        }
        "--import" => {
            let source = path()?;
            Store::open(&home)?;
            println!("{} conversas importadas", profile::import(&source, &home)?);
            return Ok(true);
        }
        _ => {}
    }
    let mut cfg = settings::load(&home)?;
    if let Some(check) = o.verify {
        cfg["verify_cmd"] = json!(check);
    }
    if o.action == "--doctor" {
        return Ok(doctor(&cfg));
    }
    let db = Store::open(&home)?;
    if o.action == "--stats" {
        println!(
            "{}",
            serde_json::to_string_pretty(&stats::stats(&db, &cfg)?)?
        );
        return Ok(true);
    }
    if o.tasks.is_empty() && o.resume.is_none() {
        eprintln!("{HELP}");
        return Ok(false);
    }
    let permission = o
        .permission
        .unwrap_or_else(|| cfg["permission"].as_str().unwrap_or("edits").into());
    if !settings::PERMISSIONS.contains(&permission.as_str()) {
        return Err("Permissão desconhecida".into());
    }
    let engine = Engine::new(home, cfg);
    if o.level.is_none() {
        // The desktop reads balances in the background. Here they must arrive before routing.
        std::thread::scope(|s| {
            for name in ["gemini", "chatgpt"] {
                let book = &engine.usage;
                s.spawn(move || {
                    if let Ok(sample) = neural::usage::read(name, &AtomicBool::new(false)) {
                        book.lock().unwrap().merge(name, sample);
                    }
                });
            }
        });
        if let Ok(sample) = neural::usage::claude::cached() {
            engine.usage.lock().unwrap().merge("claude", sample);
        }
    }
    if o.action == "--estimate" {
        let e = stats::estimate(
            &db,
            &engine,
            &o.tasks.join(" "),
            o.strategy.as_deref(),
            o.level,
        )?;
        println!("{}", serde_json::to_string_pretty(&e)?);
        return Ok(true);
    }
    let mode = match o.resume {
        Some(id) => Mode::Resume(id),
        None if o.action == "--plan" => Mode::Plan,
        None if o.tasks.len() > 1 => Mode::Multi,
        None => Mode::Single,
    };
    let task = if mode == Mode::Multi {
        // One task per line is the queue format, so keep each argument on its own line.
        let lines: Vec<_> = o
            .tasks
            .iter()
            .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
            .collect();
        lines.join("\n")
    } else {
        o.tasks.join(" ")
    };
    let request = Request {
        task,
        folder: dunce::canonicalize(o.cwd.unwrap_or(std::env::current_dir()?))?,
        level: o.level,
        permission,
        mode,
        strategy: o.strategy,
        ..Default::default()
    };
    let mut last = Value::Null;
    engine.execute(&request, &AtomicBool::new(false), |e| {
        show(&e);
        if (e["type"] == "run_end" && last["type"] != "plan_end") || e["type"] == "plan_end" {
            last = e;
        }
    })?;
    println!("{}", last["answer"].as_str().unwrap_or(""));
    Ok(last["status"] == "ok")
}
fn main() {
    match run() {
        Ok(true) => {}
        Ok(false) => std::process::exit(1),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn options() {
        let read = |line: &str| parse(line.split(' ').map(String::from));
        let o = read("--level 4 um --cwd C:\\x dois --verify teste").unwrap();
        assert_eq!((o.level, o.tasks.len()), (Some(4), 2));
        assert_eq!(o.verify.as_deref(), Some("teste"));
        assert!(read("--level 10 x").is_err());
        assert!(read("--nada").is_err());
        assert!(read("x --cwd").is_err());
        assert_eq!(read("--restore a b").unwrap().paths.len(), 2);
    }
}
