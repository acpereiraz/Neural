//! Run the project's own check command and compare it with the state before the task.
use crate::{cli, engine::Result, protocol, review::Shadow};
use regex::Regex;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::Path,
    process::Command,
    sync::{LazyLock, atomic::AtomicBool},
    time::Duration,
};

static FAILED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^(?:FAILED |ERROR |FAIL: |ERROR: )(.+?)(?: - .*|$)").unwrap()
});

#[derive(Default, Debug)]
pub struct Report {
    pub ok: bool,
    pub regressions: BTreeSet<String>,
    pub missing: BTreeSet<String>,
    pub inconclusive: bool,
    pub log: String,
    failures: BTreeSet<String>,
    active: BTreeSet<String>,
    counts: BTreeMap<&'static str, u32>,
    cmd: String,
    revision: Option<String>,
}
impl Report {
    pub fn event(&self, kind: &str) -> Value {
        json!({"type":kind,"ok":self.ok,"cmd":self.cmd,"revision":self.revision,"failures":self.failures,"counts":self.counts,"missing":self.missing,"regressions":self.regressions,"inconclusive":self.inconclusive,"log":self.log})
    }
}
fn shell(line: &str) -> io::Result<Command> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut cmd = cli::command("cmd")?;
        cmd.raw_arg(format!("/d /s /c \"{line}\""));
        Ok(cmd)
    }
    #[cfg(not(windows))]
    {
        let mut cmd = cli::command("sh")?;
        cmd.args(["-c", line]);
        Ok(cmd)
    }
}
fn junit(path: &Path) -> Result<BTreeMap<String, &'static str>> {
    if std::fs::metadata(path)?.len() > 16 * 1024 * 1024 {
        return Err("relatório maior que 16 MB".into());
    }
    let text = std::fs::read_to_string(path)?;
    let doc = roxmltree::Document::parse(text.trim_start_matches('\u{feff}'))?;
    let mut cases = BTreeMap::new();
    for case in doc.descendants().filter(|n| n.has_tag_name("testcase")) {
        let name = format!(
            "{}::{}",
            case.attribute("classname").unwrap_or(""),
            case.attribute("name").ok_or("caso sem nome")?
        );
        let has = |tag: &str| case.children().any(|c| c.has_tag_name(tag));
        let state = if has("failure") || has("error") {
            "failed"
        } else if has("skipped") {
            "skipped"
        } else {
            "passed"
        };
        if cases.insert(name.clone(), state).is_some() {
            return Err(format!("identidade duplicada: {name}").into());
        }
    }
    if cases.is_empty() {
        return Err("nenhum teste".into());
    }
    Ok(cases)
}
pub fn run(
    line: &str,
    work: &Shadow,
    base: Option<&Report>,
    timeout: Duration,
    cancel: &AtomicBool,
) -> io::Result<Report> {
    let revision = work.snapshot().ok();
    let temp = tempfile::tempdir()?;
    let file = temp.path().join("report.xml");
    let mut cmd = shell(&line.replace("{junit}", &file.to_string_lossy()))?;
    cmd.current_dir(work.root());
    let (mut ok, mut log) = match cli::run(cmd, vec![], timeout, cancel) {
        Ok(out) => (out.success, format!("{}\n{}", out.stdout, out.stderr)),
        Err(e) if e.kind() == io::ErrorKind::TimedOut => {
            (false, format!("A verificação '{line}' passou do tempo"))
        }
        Err(e) => return Err(e),
    };
    log = log.replace("\r\n", "\n").trim().to_owned();
    let mut cases = BTreeMap::new();
    let mut invalid = false;
    if line.contains("{junit}") {
        match junit(&file) {
            Ok(found) => cases = found,
            Err(e) => {
                (ok, invalid) = (false, true);
                log.push_str(&format!("\nJUnit XML: {e}"));
            }
        }
    }
    Ok(compare(line, ok, invalid, cases, log, base, revision))
}
fn compare(
    line: &str,
    ok: bool,
    invalid: bool,
    cases: BTreeMap<String, &'static str>,
    log: String,
    base: Option<&Report>,
    revision: Option<String>,
) -> Report {
    let mut report = Report {
        cmd: line.into(),
        revision,
        ..Default::default()
    };
    for (name, state) in &cases {
        *report.counts.entry(state).or_default() += 1;
        if *state == "failed" {
            report.failures.insert(name.clone());
        }
        if *state != "skipped" {
            report.active.insert(name.clone());
        }
    }
    if cases.is_empty() {
        report.failures = FAILED.captures_iter(&log).map(|m| m[1].into()).collect();
    }
    if let Some(base) = base {
        report.regressions = &report.failures - &base.failures;
        if !cases.is_empty() {
            report.missing = &base.active - &report.active;
        }
    }
    report.ok = ok
        && report.missing.is_empty()
        && (cases.is_empty() || !report.active.is_empty() && report.failures.is_empty());
    report.inconclusive =
        invalid || !report.ok && report.failures.is_empty() && report.missing.is_empty();
    report.log = protocol::tail(&log, 3000).into();
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_cases_and_known_failures() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("r.xml");
        let cases = |xml: &str| {
            std::fs::write(&file, xml).unwrap();
            junit(&file)
        };
        let two = "<testsuite><testcase classname='A' name='x'/><testcase classname='A' name='y'><failure/></testcase></testsuite>";
        let base = compare(
            "t",
            false,
            false,
            cases(two).unwrap(),
            String::new(),
            None,
            None,
        );
        let one = cases("<testsuite><testcase classname='A' name='x'/></testsuite>").unwrap();
        let after = compare("t", true, false, one, String::new(), Some(&base), None);
        assert!(!after.ok && after.missing.contains("A::y") && !after.inconclusive);
        assert!(cases("<testsuite/>").is_err());
        assert!(cases("<a><testcase name='x'/><testcase name='x'/></a>").is_err());
        let text =
            |log: &str, base| compare("t", false, false, BTreeMap::new(), log.into(), base, None);
        let old = text("FAILED a.py::x - boom", None);
        let new = text("FAILED a.py::x - boom\nFAILED a.py::y", Some(&old));
        assert_eq!(new.regressions.into_iter().collect::<Vec<_>>(), ["a.py::y"]);
        assert!(text("erro", None).inconclusive);
    }
}
