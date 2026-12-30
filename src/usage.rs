use crate::json::{self, Value};
use std::{
    collections::BTreeMap,
    fs::{File, OpenOptions},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[path = "usage_detail.rs"]
mod detail;
const NAME: &str = "model-usage.tsv";
const CAP: u64 = 32 * 1024 * 1024;
static LEDGER: OnceLock<Mutex<PathBuf>> = OnceLock::new();
static FAILED: AtomicBool = AtomicBool::new(false);
type Counts = [Option<u64>; 3];

pub(crate) fn configure(root: &Path) {
    let _ = LEDGER.set(Mutex::new(root.join(NAME)));
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
fn provider(s: &str) -> &str {
    match s {
        "local" | "deepseek" => s,
        _ => "unknown",
    }
}
fn kind(s: &str) -> &str {
    match s {
        "chat" | "embedding" | "summary" | "vision" => s,
        _ => "unknown",
    }
}
fn model(s: &str) -> &str {
    if s.is_empty()
        || s.len() > 128
        || s.to_ascii_lowercase().starts_with("sk-")
        || s.contains("://")
        || !s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_./:".contains(&b))
    {
        "unknown"
    } else {
        s
    }
}
fn number(value: Option<&Value>) -> Option<u64> {
    match value? {
        Value::Number(s) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) => {
            s.parse().ok()
        }
        _ => None,
    }
}
fn counts(value: &Value) -> Counts {
    let Some(u) = value.get("usage") else {
        return [None; 3];
    };
    [
        number(u.get("prompt_tokens")).or_else(|| number(u.get("input_tokens"))),
        number(u.get("completion_tokens")).or_else(|| number(u.get("output_tokens"))),
        number(u.get("total_tokens")),
    ]
}
fn value(x: Option<u64>, missing: &str) -> String {
    x.map_or_else(|| missing.into(), |n| n.to_string())
}
struct UsageRecord<'a> {
    time: u64,
    provider: &'a str,
    model: &'a str,
    kind: &'a str,
    answered: bool,
    counts: Counts,
    elapsed_ms: Option<u64>,
    extra: detail::Extra,
}
fn append(path: &Path, row: UsageRecord<'_>) -> std::io::Result<()> {
    let line = format!(
        "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
        row.time,
        provider(row.provider),
        model(row.model),
        kind(row.kind),
        if row.answered { "response" } else { "failed" },
        value(row.counts[0], "-"),
        value(row.counts[1], "-"),
        value(row.counts[2], "-"),
        value(row.elapsed_ms, "-"),
        value(row.extra.hit, "-"),
        value(row.extra.miss, "-"),
        value(row.extra.reasoning, "-")
    );
    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path)?;
    if f.metadata()?.len().saturating_add(line.len() as u64) > CAP {
        return Err(std::io::Error::other("usage capacity reached"));
    }
    f.write_all(line.as_bytes())?;
    f.sync_data()
}

/// Metadata only; no request or response bodies are logged. Fields absent
/// from the provider receipt are never inferred from text or other counts.
pub(crate) fn record_response_timed(
    p: &str,
    m: &str,
    k: &str,
    reply: Option<&[u8]>,
    elapsed: Option<Duration>,
) {
    let Some(path) = LEDGER.get() else { return };
    let elapsed_ms = elapsed.and_then(|d| u64::try_from(d.as_millis()).ok());
    let parsed = reply
        .and_then(|b| std::str::from_utf8(b).ok())
        .and_then(|s| json::parse(s).ok());
    let c = parsed.as_ref().map(counts).unwrap_or_default();
    if path.lock().map_or(true, |f| {
        append(
            &f,
            UsageRecord {
                time: now(),
                provider: p,
                model: m,
                kind: k,
                answered: parsed.is_some(),
                counts: c,
                elapsed_ms,
                extra: parsed
                    .as_ref()
                    .map(|v| detail::extra(v, c))
                    .unwrap_or_default(),
            },
        )
        .is_err()
    }) && !FAILED.swap(true, Ordering::Relaxed)
    {
        eprintln!("模型用量记录写入失败；请求结果未受影响");
    }
}
#[derive(Debug, Default)]
struct Totals {
    calls: u64,
    failed: u64,
    incomplete: u64,
    total: Counts,
    timed_ms: u64,
    timed_calls: u64,
}
fn aggregate(
    path: &Path,
    since: u64,
) -> std::io::Result<BTreeMap<(String, String, String), Totals>> {
    let file = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => return Err(e),
    };
    if file.metadata()?.len() > CAP {
        return Err(std::io::Error::other("usage capacity exceeded"));
    }
    let mut out = BTreeMap::<_, Totals>::new();
    for line in BufReader::new(file).lines() {
        let line = line?;
        let parts: Vec<_> = line.split('\t').collect();
        let [t, p, m, k, s, i, o, n, extra @ ..] = parts.as_slice() else {
            continue;
        };
        if !t.parse::<u64>().is_ok_and(|t| t >= since) || !matches!(*s, "response" | "failed") {
            continue;
        }
        let row = out
            .entry((provider(p).into(), model(m).into(), kind(k).into()))
            .or_default();
        row.calls += 1;
        row.failed += u64::from(*s == "failed");
        if *s == "response"
            && let Some(ms) = extra.first().and_then(|x| x.parse::<u64>().ok())
        {
            row.timed_ms = row.timed_ms.saturating_add(ms);
            row.timed_calls += 1;
        }
        let c: Counts = [i.parse().ok(), o.parse().ok(), n.parse().ok()];
        row.incomplete += u64::from(c.contains(&None));
        for (sum, v) in row.total.iter_mut().zip(c) {
            if let Some(n) = v {
                *sum = Some(sum.unwrap_or(0).saturating_add(n));
            }
        }
    }
    Ok(out)
}
pub(crate) fn render(root: &Path, all: bool) -> String {
    let since = if all { 0 } else { now().saturating_sub(86400) };
    let path = root.join(NAME);
    let (rows, detail_html) = {
        let _guard = LEDGER.get().and_then(|l| l.lock().ok());
        (aggregate(&path, since), detail::html(&path, since))
    };
    let caption = if all {
        "累计记录"
    } else {
        "最近 24 小时"
    };
    let mut body = format!(
        "<p><a href=\"/usage\">最近 24 小时</a> · <a href=\"/usage?all=1\">累计</a></p><h2>{caption}</h2><p>Token 数取自模型接口回执。合计仅包括已记录且用量已知的请求，费用以服务商账单为准。耗时包含请求往返。</p>"
    );
    if FAILED.load(Ordering::Relaxed) {
        body.push_str("<p>部分用量写入失败，以下统计可能不完整。</p>");
    }
    match rows {
        Ok(rows) if rows.is_empty() => body.push_str("<p>暂无模型调用记录</p>"),
        Err(_) => body.push_str("<p>用量账本暂时无法读取</p>"),
        Ok(rows) => {
            body.push_str("<div style=\"overflow:auto\"><table><thead><tr><th>服务</th><th>模型</th><th>请求</th><th>调用数</th><th>无有效回执</th><th>输入 Token</th><th>输出 Token</th><th>总 Token</th><th>用量不完整</th><th>平均响应耗时</th></tr></thead><tbody>");
            for ((p, m, k), row) in rows {
                let p = match p.as_str() {
                    "local" => "本机",
                    "deepseek" => "DeepSeek",
                    _ => "未知",
                };
                let k = match k.as_str() {
                    "chat" => "对话 / 推理",
                    "embedding" => "向量",
                    "summary" => "会话摘要",
                    "vision" => "图像对话",
                    _ => "未知",
                };
                body.push_str(&format!("<tr><td>{p}</td><td>{m}</td><td>{k}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                    row.calls,row.failed,value(row.total[0],"—"),value(row.total[1],"—"),value(row.total[2],"—"),row.incomplete,row.timed_ms.checked_div(row.timed_calls).map_or_else(|| "—".into(),|ms|format!("{ms} ms"))));
            }
            body.push_str("</tbody></table></div>");
        }
    }
    body.push_str(&detail_html);
    body
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn usage_receipt_preserves_zero_partial_and_rejects_invalid() {
        let v = json::parse(r#"{"usage":{"prompt_tokens":81,"completion_tokens":0}}"#).unwrap();
        assert_eq!(counts(&v), [Some(81), Some(0), None]);
        let v =
            json::parse(r#"{"usage":{"input_tokens":"81","output_tokens":-2,"total_tokens":42}}"#)
                .unwrap();
        assert_eq!(counts(&v), [None, None, Some(42)]);
        assert_eq!(counts(&Value::Null), [None; 3]);
    }
    #[test]
    fn ledger_persists_only_curated_metadata_and_aggregates_known_counts() {
        let root = std::env::temp_dir().join(format!(
            "yihe-usage-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let p = root.join(NAME);
        append(
            &p,
            UsageRecord {
                time: 1,
                provider: "local",
                model: "test-model",
                kind: "chat",
                answered: true,
                counts: [Some(7), Some(3), Some(10)],
                elapsed_ms: Some(35),
                extra: detail::Extra::default(),
            },
        )
        .unwrap();
        append(
            &p,
            UsageRecord {
                time: 2,
                provider: "local",
                model: "test-model",
                kind: "chat",
                answered: false,
                counts: [None; 3],
                elapsed_ms: Some(99),
                extra: detail::Extra::default(),
            },
        )
        .unwrap();
        let protected = format!("sk-test-{}", std::process::id());
        append(
            &p,
            UsageRecord {
                time: 3,
                provider: "deepseek",
                model: &protected,
                kind: "chat",
                answered: true,
                counts: [None, Some(0), None],
                elapsed_ms: None,
                extra: detail::Extra::default(),
            },
        )
        .unwrap();
        append(
            &p,
            UsageRecord {
                time: 4,
                provider: "local",
                model: "<script>",
                kind: "embedding",
                answered: true,
                counts: [None; 3],
                elapsed_ms: None,
                extra: detail::Extra::default(),
            },
        )
        .unwrap();
        let disk = std::fs::read_to_string(&p).unwrap();
        assert!(!disk.contains("sk-test-") && !disk.contains("<script>"));
        let rows = aggregate(&p, 0).unwrap();
        let local = rows
            .get(&("local".into(), "test-model".into(), "chat".into()))
            .unwrap();
        assert_eq!(
            (local.calls, local.failed, local.total, local.incomplete),
            (2, 1, [Some(7), Some(3), Some(10)], 1)
        );
        assert_eq!(aggregate(&p, 3).unwrap().len(), 2);
        assert_eq!((local.timed_ms, local.timed_calls), (35, 1));
        assert!(render(&root, true).contains("DeepSeek") && render(&root, true).contains("—"));
        let _ = std::fs::remove_file(p);
        let _ = std::fs::remove_dir(root);
    }
}
