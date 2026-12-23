//! A fake AI CLI for the tests, so no quota is spent.
//! Arguments: NAME WORKER ORCHESTRATOR [real CLI arguments]. The last two say how to behave:
//! `reply:TEXT`, `file:PATH` (replies with the file), `fail[:STDERR]`, `sleep` or `sleep1`.
//! `echo` alone repeats stdin, and `stream` prints a line and hangs.
use std::{fs, io::Read, process::exit, thread::sleep, time::Duration};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args[1] == "stream" {
        println!("streaming");
        sleep(Duration::from_secs(30));
        return;
    }
    let mut prompt = String::new();
    std::io::stdin().read_to_string(&mut prompt).unwrap();
    if args[1] == "echo" {
        print!("{prompt}");
        return;
    }
    if prompt.is_empty() {
        prompt = args.get(4).cloned().unwrap_or_default();
    }
    let worker = prompt.contains("Você faz parte");
    if worker && prompt.contains("CONFLITO DE MERGE") {
        // Keeps both sides, without the markers.
        let files = prompt.split_once("Arquivos em conflito:").unwrap().1;
        for name in files.split("\n- ").skip(1) {
            let path = name.trim().lines().next().unwrap();
            let kept: String = fs::read_to_string(path)
                .unwrap()
                .lines()
                .filter(|l| {
                    !["<<<<<<<", "=======", ">>>>>>>"]
                        .iter()
                        .any(|m| l.starts_with(m))
                })
                .map(|l| format!("{l}\n"))
                .collect();
            fs::write(path, kept).unwrap();
        }
    } else if worker {
        // "@write FILE TEXT" in the task itself, not in what came from other parts.
        let task = prompt.split("JÁ FEITO ANTES").next().unwrap();
        for m in regex::Regex::new(r"@write (\S+) (.+)")
            .unwrap()
            .captures_iter(task)
        {
            fs::write(&m[1], format!("{}\n", m[2].trim_end())).unwrap();
        }
    }
    let behavior = &args[if worker { 2 } else { 3 }];
    let (kind, text) = behavior.split_once(':').unwrap_or((behavior, ""));
    match kind {
        "reply" => println!("{text}"),
        "file" => {
            let saved = fs::read_to_string(text).unwrap();
            println!("{}", saved.strip_prefix("reply:").unwrap_or(&saved));
        }
        "fail" => {
            eprintln!("{}", if text.is_empty() { "boom" } else { text });
            exit(3);
        }
        "sleep" => sleep(Duration::from_secs(30)),
        "sleep1" => {
            sleep(Duration::from_secs(1));
            println!("feito");
        }
        _ => panic!("unknown behavior {behavior}"),
    }
}
