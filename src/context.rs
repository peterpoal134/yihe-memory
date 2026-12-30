//! Request-local budgeting. The archive and tool receipts are never edited.
//! No recursive completions, no summary requests and no provider I/O on the hot path.
use crate::json::{Value as V, stringify};
use std::{
    net::SocketAddrV4,
    sync::atomic::{AtomicU64, Ordering},
};
static DETECTED: AtomicU64 = AtomicU64::new(0);
fn configured() -> Option<usize> {
    std::env::var("YIHE_GENERAL_CONTEXT_TOKENS")
        .ok()?
        .parse::<usize>()
        .ok()
        .filter(|n| (1024..=4194304).contains(n))
}
pub(crate) fn observe(addr: SocketAddrV4) {
    if !addr.ip().is_loopback() || addr.port() != 18138 || configured().is_some() {
        return;
    }
    std::thread::spawn(move || {
        loop {
            use std::{
                io::{Read, Write},
                net::TcpStream,
                time::Duration,
            };
            let probe = || -> Option<usize> {
                let t = Duration::from_millis(450);
                let mut s = TcpStream::connect_timeout(&addr.into(), t).ok()?;
                s.set_read_timeout(Some(t)).ok()?;
                s.set_write_timeout(Some(t)).ok()?;
                write!(
                    s,
                    "GET /props HTTP/1.0\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
                )
                .ok()?;
                let mut data = String::new();
                s.take(262144).read_to_string(&mut data).ok()?;
                let (head, body) = data.split_once("\r\n\r\n")?;
                if head.split_whitespace().nth(1) != Some("200") {
                    return None;
                }
                let json = crate::json::parse(body).ok()?;
                let V::Number(n) = json.get("default_generation_settings")?.get("n_ctx")? else {
                    return None;
                };
                n.parse::<usize>()
                    .ok()
                    .filter(|n| (1024..=4194304).contains(n))
            };
            let n = probe().unwrap_or(0) as u64;
            DETECTED.store(n << 16 | addr.port() as u64, Ordering::Relaxed);
            std::thread::sleep(Duration::from_secs(120));
        }
    });
}
fn window(port: u16) -> usize {
    let seen = DETECTED.load(Ordering::Relaxed);
    configured().unwrap_or(if port != 0 && seen as u16 == port && seen >> 16 > 0 {
        (seen >> 16) as usize
    } else {
        16384
    })
}
// Conservative tokenizer-independent estimate, including message framing and escaping.
fn cost(input: &str) -> usize {
    let mut ascii = 0usize;
    let mut other = 0;
    for c in input.chars() {
        if c.is_ascii_alphanumeric() {
            ascii += 1
        } else if c.is_ascii() {
            other += 1
        } else {
            other += if c.len_utf8() == 4 { 3 } else { 2 }
        }
    }
    ascii.div_ceil(2) + other + 8
}
fn shortened(s: &str) -> String {
    if s.chars().nth(4096).is_none() {
        return s.to_owned();
    }
    let end = s.char_indices().rev().nth(511).unwrap().0;
    format!(
        "{}\n[…中段省略，原文仍可复查…]\n{}",
        s.chars().take(2048).collect::<String>(),
        &s[end..]
    )
}
fn role(v: &V) -> &str {
    v.get("role").and_then(V::as_str).unwrap_or("")
}
fn drop_round(rows: &mut Vec<V>, keep: usize) -> bool {
    if rows.is_empty() {
        return false;
    }
    if role(&rows[0]) != "user" {
        let n = rows
            .iter()
            .position(|r| role(r) == "user")
            .unwrap_or(rows.len());
        rows.drain(0..n);
        return true;
    }
    let mut users = rows
        .iter()
        .enumerate()
        .skip(1)
        .filter(|(_, r)| role(r) == "user");
    let end = users.next().map(|(i, _)| i).unwrap_or(rows.len());
    if keep > 0 && (end == rows.len() || users.count() + 1 < keep) {
        return false;
    }
    rows.drain(0..end);
    true
}
fn fit(mut data: V, prefix: &str, window: usize, output: usize) -> Result<V, String> {
    // Leave explicit headroom for templates, tokenization differences and generation.
    let budget = (window * 4 / 5)
        .min(24576)
        .saturating_sub(output + cost(prefix) + 96);
    if let V::Object(fields) = &mut data {
        for key in ["tool_result", "tool_output", "prior_result"] {
            if let Some(V::String(s)) = fields.get_mut(key) {
                *s = shortened(s)
            }
        }
        if let Some(V::Array(a)) = fields.get_mut("memories") {
            for item in a {
                if let V::String(s) = item
                    && s.starts_with("Prior same-goal result #")
                {
                    *s = shortened(s)
                }
            }
        }
        if let Some(V::Array(rows)) = fields.get_mut("recent_turns_chronological") {
            for row in rows.iter_mut() {
                if role(row) == "tool"
                    && let V::Object(m) = row
                    && let Some(V::String(s)) = m.get_mut("text")
                {
                    *s = shortened(s)
                }
            }
        }
    }
    // Current question, system prompt, identity, policy and tool schema are mandatory.
    // Each successful iteration removes input. There is no retry or inference here.
    loop {
        if cost(&stringify(&data)) <= budget {
            return Ok(data);
        }
        let V::Object(m) = &mut data else { break };
        let trim = |m: &mut std::collections::BTreeMap<String, V>, keep| {
            if let Some(V::Array(a)) = m.get_mut("recent_turns_chronological") {
                drop_round(a, keep)
            } else {
                false
            }
        };
        if trim(m, 4) {
            continue;
        }
        if let Some(x) = m.get_mut("earlier_same_thread_generated_summary")
            && *x != V::Null
        {
            *x = V::Null;
            continue;
        }
        if let Some(V::Array(a)) = m.get_mut("earlier_same_thread_extracts")
            && !a.is_empty()
        {
            a.remove(0);
            continue;
        }
        let mut changed = false;
        for key in ["historical_memories", "memories"] {
            if let Some(V::Array(a)) = m.get_mut(key)
                && a.len() > 1
            {
                a.truncate(if a.len() > 32 {
                    a.len() / 2
                } else {
                    a.len() - 1
                });
                changed = true;
                break;
            }
        }
        if changed {
            continue;
        }
        for key in ["historical_memories", "memories"] {
            if let Some(V::Array(a)) = m.get_mut(key)
                && !a.is_empty()
            {
                a.clear();
                changed = true;
                break;
            }
        }
        if changed || trim(m, 0) {
            continue;
        }
        break;
    }
    Err("model context too small for required input".into())
}
pub(crate) fn budget(data: V, instruction: &str, port: u16, output: usize) -> Result<V, String> {
    fit(data, instruction, window(port), output)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(role: &str, s: String) -> V {
        V::Object(
            [
                ("role".into(), V::String(role.into())),
                ("text".into(), V::String(s)),
            ]
            .into(),
        )
    }
    #[test]
    fn no_orphan_and_question_survives() {
        let history = (0..12)
            .flat_map(|i| {
                [
                    row("user", format!("问题{i} {}", "甲".repeat(80))),
                    row("assistant", "答".repeat(80)),
                ]
            })
            .collect();
        let data = V::Object(
            [
                ("question".into(), V::String("现在呢".into())),
                ("recent_turns_chronological".into(), V::Array(history)),
                (
                    "memories".into(),
                    V::Array(vec![V::String("旧".repeat(1500)); 8]),
                ),
            ]
            .into(),
        );
        let a = fit(data.clone(), "规则", 4096, 512).unwrap();
        let turns = a
            .get("recent_turns_chronological")
            .unwrap()
            .as_array()
            .unwrap();
        assert_eq!(turns.len(), 8);
        assert_eq!(role(&turns[0]), "user");
        assert!(stringify(&a).contains("问题11"));
        assert!(stringify(&a).contains("现在呢"));
        assert!(cost(&stringify(&a)) + 512 < 4096 * 4 / 5);
        assert!(fit(data, "规则", 256, 256).is_err());
    }
    #[test]
    fn tool_excerpt_preserves_utf8_and_original() {
        let raw = format!("起点{}终点", "🔍结果".repeat(2000));
        let v = V::Object([("tool_output".to_owned(), V::String(raw.clone()))].into());
        let out = stringify(&fit(v, "规则", 16000, 512).unwrap());
        assert!(
            out.contains("起点")
                && out.contains("终点")
                && out.contains("省略")
                && out.len() < raw.len()
        );
    }
}
