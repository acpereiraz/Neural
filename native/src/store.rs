use rusqlite::{Connection, OpenFlags, params};
use serde_json::Value;
use std::{path::Path, time::Duration};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
pub type UsageTotals = std::collections::HashMap<String, (Option<u64>, u64, u64)>;
pub struct Store(Connection);

impl Store {
    pub fn open(dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(dir)?;
        let mut db = Connection::open(dir.join("neural.db"))?;
        db.busy_timeout(Duration::from_secs(30))?;
        let version: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version > 1 {
            return Err("Banco criado por uma versão mais nova do Neural".into());
        }
        if version == 0
            && db.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table')",
                [],
                |r| r.get::<_, bool>(0),
            )?
        {
            return Err("Banco legado requer migração em uma cópia".into());
        }
        db.pragma_update(None, "journal_mode", "WAL")?;
        let txn = db.transaction()?;
        txn.execute_batch("CREATE TABLE IF NOT EXISTS events(seq INTEGER PRIMARY KEY AUTOINCREMENT,run TEXT,type TEXT,body TEXT NOT NULL);
        CREATE INDEX IF NOT EXISTS events_run ON events(run);
        CREATE TABLE IF NOT EXISTS queued(run TEXT PRIMARY KEY,payload TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS submits(key TEXT PRIMARY KEY,digest TEXT NOT NULL,ts REAL NOT NULL,run TEXT);
        PRAGMA user_version=1;")?;
        txn.commit()?;
        Ok(Self(db))
    }
    pub fn readonly(file: &Path) -> Result<Self> {
        let db = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let version: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version > 1 {
            return Err("Banco criado por uma versão mais nova do Neural".into());
        }
        Ok(Self(db))
    }
    pub fn append(&mut self, event: &Value) -> Result<i64> {
        let run = event["run"].as_str().unwrap_or("");
        let kind = event["type"].as_str().ok_or("Evento sem tipo")?;
        let tx = self.0.transaction()?;
        if matches!(kind, "task" | "plan_start" | "run_end") {
            tx.execute("DELETE FROM queued WHERE run=?", [run])?;
        }
        tx.execute(
            "INSERT INTO events(run,type,body) VALUES (?,?,?)",
            params![run, kind, event.to_string()],
        )?;
        let id = tx.last_insert_rowid();
        tx.commit()?;
        Ok(id)
    }
    pub fn daily_usage(&self, at: f64) -> Result<UsageTotals> {
        let mut stmt=self.0.prepare("WITH day AS (SELECT seq,run,type,json_extract(body,'$.warrior') AS provider,json_extract(body,'$.tokens') AS tokens,json_extract(body,'$.attempt') AS attempt,json_extract(body,'$.ok') AS ok,json_extract(body,'$.status') AS status FROM events WHERE type IN ('result','classified','planned','verify','run_end') AND json_extract(body,'$.ts') BETWEEN ? AND ?),
        latest AS (SELECT *,row_number() OVER(PARTITION BY run,type ORDER BY seq DESC) AS pos FROM day WHERE type IN ('verify','run_end'))
        SELECT d.provider,sum(d.tokens),sum(d.type='result'),sum(CASE WHEN d.type='result' AND v.ok=1 AND v.attempt=d.attempt AND e.status='ok' THEN 1 ELSE 0 END)
        FROM day d LEFT JOIN latest v ON v.run=d.run AND v.type='verify' AND v.pos=1 LEFT JOIN latest e ON e.run=d.run AND e.type='run_end' AND e.pos=1
        WHERE d.provider IS NOT NULL AND d.type IN ('result','classified','planned') GROUP BY d.provider")?;
        Ok(stmt
            .query_map([at - 86400., at], |r| {
                Ok((r.get(0)?, (r.get(1)?, r.get(2)?, r.get(3)?)))
            })?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn actions(&self, folder: &Path) -> Result<Vec<Value>> {
        let mut stmt=self.0.prepare("SELECT a.body FROM events a WHERE a.type='action' AND EXISTS (
            SELECT 1 FROM events t WHERE t.run=a.run AND t.type='task' AND json_extract(t.body,'$.cwd')=?1
        ) ORDER BY a.seq DESC LIMIT 500")?;
        let mut rows = stmt
            .query_map([folder.to_string_lossy().as_ref()], |r| {
                r.get::<_, String>(0)
            })?
            .map(|s| Ok(serde_json::from_str::<Value>(&s?)?))
            .collect::<Result<Vec<_>>>()?;
        rows.reverse();
        Ok(rows)
    }
    pub fn history(&self, folder: &Path) -> Result<Vec<Value>> {
        let mut stmt=self.0.prepare("SELECT body FROM events WHERE type IN ('task','plan_start') AND json_extract(body,'$.cwd')=? AND json_extract(body,'$.parent') IS NULL ORDER BY seq DESC")?;
        let rows = stmt.query_map([folder.to_string_lossy().as_ref()], |r| {
            r.get::<_, String>(0)
        })?;
        rows.map(|s| Ok(serde_json::from_str(&s?)?)).collect()
    }
    pub fn family(&self, id: &str, folder: &Path) -> Result<Vec<Value>> {
        let mut stmt = self.0.prepare(
            "SELECT body FROM events WHERE run=?1 OR run IN (
            SELECT run FROM events WHERE type='task' AND json_extract(body,'$.parent')=?1
                AND json_extract(body,'$.cwd')=?2) ORDER BY seq",
        )?;
        let rows = stmt.query_map(params![id, folder.to_string_lossy().as_ref()], |r| {
            r.get::<_, String>(0)
        })?;
        rows.map(|s| Ok(serde_json::from_str(&s?)?)).collect()
    }
    pub fn run(&self, id: &str) -> Result<Vec<Value>> {
        let mut stmt = self
            .0
            .prepare("SELECT body FROM events WHERE run=? ORDER BY seq")?;
        let rows = stmt.query_map([id], |r| r.get::<_, String>(0))?;
        rows.map(|s| Ok(serde_json::from_str(&s?)?)).collect()
    }
    pub fn events(&self, after: i64, limit: u32) -> Result<Vec<(i64, Value)>> {
        let mut stmt = self
            .0
            .prepare("SELECT seq,body FROM events WHERE seq>? ORDER BY seq LIMIT ?")?;
        let mut rows = stmt.query(params![after, limit])?;
        let mut result = Vec::new();
        while let Some(row) = rows.next()? {
            result.push((
                row.get(0)?,
                serde_json::from_str(&row.get::<_, String>(1)?)?,
            ));
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn queue_and_events() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Store::open(dir.path()).unwrap();
        db.0.execute("INSERT INTO queued VALUES ('x','{}')", [])
            .unwrap();
        for kind in ["queued", "task", "run_end"] {
            db.append(&serde_json::json!({"type":kind,"run":"x","task":"Conexões"}))
                .unwrap();
        }
        assert_eq!(
            db.0.query_row("SELECT count(*) FROM queued", [], |r| r.get::<_, u32>(0))
                .unwrap(),
            0
        );
        let mut reader = Store::readonly(&dir.path().join("neural.db")).unwrap();
        assert!(reader.append(&serde_json::json!({"type":"task"})).is_err());
        assert_eq!(reader.events(1, 1).unwrap()[0].1["type"], "task");
        assert_eq!(reader.events(1, 2).unwrap()[1].1["task"], "Conexões");
    }
}

#[cfg(test)]
mod family_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn replay_direct_children_in_event_order_for_selected_folder() {
        let temp = tempfile::tempdir().unwrap();
        let mut db = Store::open(temp.path()).unwrap();
        for event in [
            json!({"run":"root","type":"plan_start","cwd":"selected"}),
            json!({"run":"a","type":"task","parent":"root","cwd":"selected"}),
            json!({"run":"unrelated","type":"task","parent":"root","cwd":"other"}),
            json!({"run":"unrelated","type":"dispatch","level":4}),
            json!({"run":"b","type":"task","parent":"root","cwd":"selected"}),
            json!({"run":"b","type":"dispatch","level":6}),
            json!({"run":"a","type":"dispatch","level":9}),
        ] {
            db.append(&event).unwrap();
        }
        let events = db.family("root", Path::new("selected")).unwrap();
        let graph = crate::brain::Graph::replay(&events);
        assert_eq!(
            graph.steps.iter().map(|s| s.node).collect::<Vec<_>>(),
            [0, 6, 9]
        );
        assert_eq!(graph.edges, [(0, 1), (0, 2)]);
    }
}
