//! Usage figures and cost estimates, computed only from recorded events.
use crate::{
    engine::{Engine, Result, now, simple},
    routing, settings,
    store::Store,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Tokens of a trivial call, measured in December 2026. Used while there is no history.
fn floor(provider: &str) -> Option<u64> {
    match provider {
        "gemini" => Some(10043),
        "chatgpt" => Some(4361),
        "claude" => Some(7841),
        _ => None,
    }
}
fn average(values: &[u64]) -> Option<u64> {
    (!values.is_empty()).then(|| values.iter().sum::<u64>() / values.len() as u64)
}
fn day(ts: &Value) -> String {
    chrono::DateTime::from_timestamp(ts.as_f64().unwrap_or(0.) as i64, 0)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%Y-%m-%d")
                .to_string()
        })
        .unwrap_or_default()
}

#[derive(Default, Clone, Copy)]
struct Provider {
    tokens: u64,
    calls: u64,
    ok: u64,
    ms: u64,
}
pub fn stats(db: &Store, cfg: &Value) -> Result<Value> {
    let events = db.of_types(&[
        "result",
        "classified",
        "planned",
        "run_end",
        "skip",
        "verify",
    ])?;
    let mut providers = BTreeMap::<&str, Provider>::new();
    let mut levels = BTreeMap::<String, u64>::new();
    let mut first = BTreeMap::<String, [u64; 2]>::new();
    let mut statuses = BTreeMap::<&str, u64>::new();
    let mut days = BTreeMap::<String, u64>::new();
    let mut checks = BTreeMap::new();
    let mut runs = vec![];
    let mut paid = vec![];
    let (mut orchestrator, mut cache, mut hits, mut triaged) = (0, 0, 0, 0);
    let (mut known, mut skips, mut regressions) = (0, 0, 0);
    for e in &events {
        let tokens = e["tokens"].as_u64().unwrap_or(0);
        let kind = e["type"].as_str().unwrap_or("");
        if matches!(kind, "result" | "classified" | "planned") {
            *days.entry(day(&e["ts"])).or_default() += tokens;
            cache += e["cache_tokens"].as_u64().unwrap_or(0);
        }
        match kind {
            "result" => {
                let ok = u64::from(e["status"] == "ok");
                let p = providers
                    .entry(e["warrior"].as_str().unwrap_or(""))
                    .or_default();
                p.calls += 1;
                p.ok += ok;
                p.tokens += tokens;
                p.ms += e["ms"].as_u64().unwrap_or(0);
                known += u64::from(e["tokens"].is_u64());
                *statuses
                    .entry(e["status"].as_str().unwrap_or(""))
                    .or_default() += 1;
                if e["attempt"] == 1 {
                    let row = first.entry(e["level"].to_string()).or_default();
                    row[0] += 1;
                    row[1] += ok;
                }
            }
            "classified" => {
                *levels.entry(e["level"].to_string()).or_default() += 1;
                hits += u64::from(e["cached"] == true);
                triaged += u64::from(e["triaged"] == true);
                orchestrator += tokens;
                if tokens > 0 {
                    paid.push(tokens);
                }
            }
            "planned" => orchestrator += tokens,
            "run_end" => runs.push(e),
            "skip" => skips += 1,
            _ => {
                regressions += e["regressions"].as_array().map_or(0, Vec::len);
                if e["integrated"] != true {
                    checks.insert(e["run"].as_str().unwrap_or(""), e["ok"] == true);
                }
            }
        }
    }
    let good = runs.iter().filter(|r| r["status"] == "ok");
    let verified = good
        .clone()
        .filter(|r| checks.get(r["run"].as_str().unwrap_or("")) == Some(&true))
        .count() as u64;
    let mut durations: Vec<_> = runs.iter().filter_map(|r| r["ms"].as_u64()).collect();
    durations.sort_unstable();
    let percentile = |p: usize| {
        (!durations.is_empty()).then(|| durations[(durations.len() * p).saturating_sub(1) / 100])
    };
    let total = providers.values().map(|p| p.tokens).sum::<u64>() + orchestrator;
    let attempts: u64 = runs.iter().filter_map(|r| r["attempts"].as_u64()).sum();
    let each = average(&paid)
        .or(floor(cfg["orchestrator"]["warrior"].as_str().unwrap_or("")))
        .unwrap_or(0);
    let recent: BTreeMap<_, _> = days.into_iter().rev().take(14).collect();
    Ok(json!({
        "runs":runs.len(),"ok":good.count(),"skips":skips,
        "avg_attempts":if runs.is_empty(){0.}else{(attempts as f64/runs.len() as f64*100.).round()/100.},
        "tokens_total":total,"tokens_orchestrator":orchestrator,"tokens_cache":cache,
        "warriors":cfg["warriors"].as_object().into_iter().flatten().map(|(name,_)|{
            let p = providers.get(name.as_str()).copied().unwrap_or_default();
            (name.clone(),json!({"tokens":p.tokens,"calls":p.calls,"ok":p.ok,"avg_ms":p.ms.checked_div(p.calls).unwrap_or(0)}))
        }).collect::<serde_json::Map<_,_>>(),
        "levels":(1..10).map(|n|n.to_string()).map(|n|(n.clone(),json!(levels.get(&n).unwrap_or(&0)))).collect::<serde_json::Map<_,_>>(),"statuses":statuses,"days":recent,
        "first_try":first.into_iter().map(|(n,r)|(n,json!({"runs":r[0],"ok":r[1]}))).collect::<serde_json::Map<_,_>>(),
        "quality":{"verified":verified,"p50_ms":percentile(50),"p95_ms":percentile(95),"tokens_per_verified":(verified>0&&known>0).then(||total/verified),"known_calls":known,"calls":providers.values().map(|p|p.calls).sum::<u64>(),"regressions":regressions},
        "saved":{"classify_cache_hits":hits,"classify_cache_tokens":hits*each,"triaged":triaged,"triage_tokens":triaged*each,"per_classification":each,"tokens":(hits+triaged)*each}
    }))
}

/// Cost if the first attempt works. Escalations are not included.
pub fn estimate(
    db: &Store,
    engine: &Engine,
    task: &str,
    strategy: Option<&str>,
    level: Option<u8>,
) -> Result<Value> {
    let cfg = &engine.config;
    let mut by_level = BTreeMap::<u64, Vec<u64>>::new();
    let mut by_provider = BTreeMap::<String, Vec<u64>>::new();
    let mut classifications = vec![];
    for e in db.of_types(&["result", "classified"])? {
        let Some(tokens) = e["tokens"].as_u64().filter(|n| *n > 0) else {
            continue;
        };
        if e["type"] == "result" {
            by_level
                .entry(e["level"].as_u64().unwrap_or(0))
                .or_default()
                .push(tokens);
            by_provider
                .entry(e["warrior"].as_str().unwrap_or("").into())
                .or_default()
                .push(tokens);
        } else {
            classifications.push(tokens);
        }
    }
    let tier = |lv: u8| &cfg["tiers"][usize::from((lv - 1) / 3)];
    let cost = |lv: u8| {
        let name = tier(lv)["warrior"].as_str().unwrap_or("");
        by_level
            .get(&lv.into())
            .and_then(|v| average(v))
            .or_else(|| by_provider.get(name).and_then(|v| average(v)))
            .or(floor(name))
    };
    let name = strategy.or(cfg["strategy"].as_str()).unwrap_or("");
    let steps = cfg["strategies"][name]["steps"]
        .as_array()
        .ok_or("Modelo de orquestração desconhecido")?;
    let remembered = (cfg["cache_classification"] != false)
        .then(|| settings::known_level(&engine.home, task))
        .flatten();
    let local = (cfg["triage"] != false && simple(task)).then_some(1);
    let start = level.or(remembered).or(local);
    let auto = |v: &Value| v.is_null() || v == "auto";
    let mut parts = vec![];
    if start.is_none() && auto(&steps[0]["level"]) && steps[0]["levels"].is_null() {
        let spent = average(&classifications)
            .or(floor(cfg["orchestrator"]["warrior"].as_str().unwrap_or("")));
        parts.push(json!({"what":"Classificação","tokens":spent}));
    }
    let tiers = engine.preview(now()).tiers;
    for (i, step) in steps.iter().enumerate() {
        // If the check passes at the first try, this step does not run.
        if step["skip_if_verified"] == true
            && cfg["verify_cmd"].as_str().is_some_and(|c| !c.is_empty())
        {
            continue;
        }
        let single = [step["level"].clone()];
        for v in step["levels"].as_array().map_or(&single[..], Vec::as_slice) {
            let mut lv = match level.filter(|_| i == 0 && step["levels"].is_null()) {
                Some(n) => Some(n),
                None => v.as_u64().map(|n| n as u8).or(start),
            };
            if auto(v) && level.is_none() {
                lv = lv
                    .and_then(|n| routing::route(n, now(), &tiers))
                    .map(|r| r.level);
            }
            let agent =
                lv.and_then(|n| tier(n)["agents"][usize::from((n - 1) % 3)]["name"].as_str());
            let all: Vec<_> = by_level.values().flatten().copied().collect();
            parts.push(json!({"what":step["name"].as_str().unwrap_or("Executor"),"agent":agent,"level":lv,"tokens":match lv{Some(n)=>cost(n),None=>average(&all)}}));
        }
    }
    let total: Option<u64> = parts.iter().map(|p| p["tokens"].as_u64()).sum();
    let how = if level.is_some() {
        ""
    } else if remembered.is_some() {
        "cache"
    } else if local.is_some() {
        "triagem local"
    } else {
        ""
    };
    Ok(
        json!({"strategy":name,"level":start,"how":how,"parts":parts,"total":total,"samples":by_level.values().map(Vec::len).sum::<usize>()}),
    )
}
