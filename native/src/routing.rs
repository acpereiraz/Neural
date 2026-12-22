use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Window {
    pub group: String,
    pub minutes: Option<u32>,
    pub reset: Option<f64>,
    pub left: Option<f64>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Capacity {
    pub left: f64,
    pub margin: f64,
    pub minutes: Option<u32>,
    pub reset: Option<f64>,
}

pub fn capacity(
    name: &str,
    exe: &str,
    checked: f64,
    now: f64,
    windows: &[Window],
) -> Option<Capacity> {
    let age = now - checked;
    let valid = match (name, exe) {
        ("gemini", "agy") | ("chatgpt", "codex") => (0.0..150.0).contains(&age),
        ("claude", "claude") => (0.0..900.0).contains(&age),
        _ => false,
    };
    if !valid {
        return None;
    }
    windows
        .iter()
        .filter_map(|w| {
            let group = w.group.to_lowercase();
            let applicable = match name {
                "gemini" => group.contains("gemini"),
                "chatgpt" => matches!(group.as_str(), "" | "codex"),
                _ => group.is_empty() && matches!(w.minutes, Some(300 | 10080)),
            };
            let left = w.left?;
            if !applicable || !(0.0..=100.0).contains(&left) || w.reset.is_some_and(|r| r <= now) {
                return None;
            }
            let remaining = match (w.reset, w.minutes) {
                (Some(r), Some(m)) if m > 0 => ((r - now) / (60.0 * m as f64)).min(1.0),
                _ => 0.5,
            };
            let margin = if left == 0.0 {
                -100.0
            } else {
                left - (5.0 + 35.0 * remaining)
            };
            Some(Capacity {
                left,
                margin,
                minutes: w.minutes,
                reset: w.reset,
            })
        })
        .min_by(|a, b| a.margin.total_cmp(&b.margin))
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Tier {
    pub capacity: Option<Capacity>,
    pub active: u32,
    pub paused_until: f64,
}
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum Reason {
    Quota,
    Balance,
    Load,
}
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Route {
    pub level: u8,
    pub reason: Option<Reason>,
}

// Preserve the requested sublevel when switching providers. Equal scores
// favor the earliest eligible tier, including when the origin is paused.
pub fn route(level: u8, now: f64, tiers: &[Tier; 3]) -> Option<Route> {
    if !(1..=9).contains(&level) {
        return None;
    }
    let at = |lv: u8| tiers[usize::from((lv - 1) / 3)];
    let eligible = (level..=9).step_by(3).filter(|&lv| {
        let t = at(lv);
        t.paused_until <= now && t.capacity.is_none_or(|c| c.left > 0.0)
    });
    let first = eligible.clone().next()?;
    let score = |lv| {
        at(lv)
            .capacity
            .map(|c| c.margin.min(25.0) - 15.0 * f64::from(at(lv).active))
    };
    let best = eligible
        .filter_map(|lv| score(lv).map(|s| (lv, s)))
        .reduce(|a, b| if b.1 > a.1 { b } else { a });
    if first != level {
        return Some(Route {
            level: best.map_or(first, |b| b.0),
            reason: Some(Reason::Quota),
        });
    }
    let keep = Some(Route {
        level,
        reason: None,
    });
    let (Some(current), Some(cap), Some((target, gain))) = (score(level), at(level).capacity, best)
    else {
        return keep;
    };
    if (current >= 0.0 && at(level).active == 0)
        || gain <= current + 5.0
        || (cap.margin >= 0.0 && gain < 0.0)
    {
        return keep;
    }
    Some(Route {
        level: target,
        reason: Some(if cap.margin < 0.0 {
            Reason::Balance
        } else {
            Reason::Load
        }),
    })
}

pub fn next_level(level: u8, infra: bool) -> Option<u8> {
    match level {
        1..=6 => Some(level + 3),
        7 | 8 if !infra => Some(9),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ignores_expired_and_unrelated_windows() {
        let w = Window {
            group: "codex".into(),
            minutes: Some(300),
            reset: Some(18100.0),
            left: Some(32.0),
        };
        let rows = [
            w.clone(),
            Window {
                left: Some(0.0),
                reset: Some(100.0),
                ..w.clone()
            },
            Window {
                group: "review".into(),
                left: Some(0.0),
                ..w
            },
        ];
        assert_eq!(
            capacity("chatgpt", "codex", 98.0, 100.0, &rows)
                .unwrap()
                .margin,
            -8.0
        );
        assert!(capacity("chatgpt", "codex", 100.0, 250.0, &rows).is_none());
        assert!(capacity("chatgpt", "custom", 98.0, 100.0, &rows).is_none());
    }
    #[test]
    fn escalation_stops() {
        assert_eq!(next_level(3, false), Some(6));
        assert_eq!(next_level(7, true), None);
        assert_eq!(next_level(8, false), Some(9));
        assert_eq!(next_level(9, false), None);
    }
}
