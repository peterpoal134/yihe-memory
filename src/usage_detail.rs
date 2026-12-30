use super::*;
use std::collections::VecDeque;
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Extra {
    pub hit: Option<u64>,
    pub miss: Option<u64>,
    pub reasoning: Option<u64>,
}
pub(super) fn extra(v: &Value, c: Counts) -> Extra {
    let Some(u) = v.get("usage") else {
        return Extra::default();
    };
    let h = number(u.get("prompt_cache_hit_tokens"))
        .or_else(|| {
            number(
                u.get("prompt_tokens_details")
                    .and_then(|d| d.get("cached_tokens")),
            )
        })
        .or_else(|| {
            number(
                u.get("input_tokens_details")
                    .and_then(|d| d.get("cached_tokens")),
            )
        });
    let m = number(u.get("prompt_cache_miss_tokens"));
    let (hit, miss) = match (c[0], h, m) {
        (Some(n), Some(h), Some(m)) if h.checked_add(m) == Some(n) => (Some(h), Some(m)),
        (Some(n), Some(h), None) if h <= n => (Some(h), Some(n - h)),
        (Some(n), None, Some(m)) if m <= n => (Some(n - m), Some(m)),
        (None, h, m) => (h, m),
        _ => (None, None),
    };
    let reasoning = number(
        u.get("completion_tokens_details")
            .and_then(|x| x.get("reasoning_tokens")),
    )
    .or_else(|| {
        number(
            u.get("output_tokens_details")
                .and_then(|x| x.get("reasoning_tokens")),
        )
    })
    .filter(|r| c[1].is_none_or(|n| *r <= n));
    Extra {
        hit,
        miss,
        reasoning,
    }
}
struct Row {
    at: u64,
    p: String,
    m: String,
    k: String,
    ok: bool,
    c: Counts,
    ms: Option<u64>,
    x: Extra,
}
fn recent(path: &Path, since: u64) -> std::io::Result<VecDeque<Row>> {
    let file = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(VecDeque::new()),
        Err(e) => return Err(e),
    };
    if file.metadata()?.len() > CAP {
        return Err(std::io::Error::other("usage capacity exceeded"));
    }
    let mut out = VecDeque::with_capacity(120);
    for line in BufReader::new(file).lines() {
        let line = line?;
        let mut f = line.split('\t');
        let (Some(t), Some(p), Some(m), Some(k), Some(s)) =
            (f.next(), f.next(), f.next(), f.next(), f.next())
        else {
            continue;
        };
        let Ok(at) = t.parse::<u64>() else { continue };
        if at < since || !matches!(s, "response" | "failed") {
            continue;
        }
        let mut next = || f.next().and_then(|x| x.parse::<u64>().ok());
        let c = [next(), next(), next()];
        let ms = next();
        let x = Extra {
            hit: next(),
            miss: next(),
            reasoning: next(),
        };
        if out.len() == 120 {
            out.pop_front();
        }
        out.push_back(Row {
            at,
            p: provider(p).into(),
            m: model(m).into(),
            k: kind(k).into(),
            ok: s == "response",
            c,
            ms,
            x,
        });
    }
    Ok(out)
}
fn date(at: u64) -> String {
    if at > 253_402_271_999 {
        return "—".into();
    }
    let t = at + 28_800;
    let z = t as i64 / 86400 + 719468;
    let era = z / 146097;
    let doe = z - era * 146097;
    let y = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let dy = doe - (365 * y + y / 4 - y / 100);
    let mp = (5 * dy + 2) / 153;
    let d = dy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let y = y + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        (t / 3600) % 24,
        (t / 60) % 60,
        t % 60
    )
}
fn money(n: u128) -> String {
    let fraction = format!("{:09}", n % 1_000_000_000);
    let keep = fraction.trim_end_matches('0').len().max(2);
    format!("¥{}.{}", n / 1_000_000_000, &fraction[..keep])
}
fn off_peak(r: &Row) -> Option<u128> {
    if !r.ok || r.p != "deepseek" || r.k != "chat" {
        return None;
    }
    let (h, m, o) = match r.m.as_str() {
        "deepseek-flash" => (20, 1000, 4000),
        "deepseek-v4-pro" => (150, 4500, 13500),
        _ => return None,
    };
    let (input, hit, miss, out) = (r.c[0]?, r.x.hit?, r.x.miss?, r.c[1]?);
    if hit.checked_add(miss) != Some(input) {
        return None;
    }
    let n = u128::from(hit) * h + u128::from(miss) * m + u128::from(out) * o;
    Some(n)
}
fn rate(r: &Row) -> String {
    match (r.c[0], r.x.hit, r.x.miss) {
        (Some(n), Some(h), Some(m)) if n != 0 && h.checked_add(m) == Some(n) => {
            let p = u128::from(h) * 1000 / u128::from(n);
            format!("{}.{}%", p / 10, p % 10)
        }
        _ => "—".into(),
    }
}
pub(super) fn html(path: &Path, since: u64) -> String {
    let mut out = String::from(
        r#"<h2 id="calls">逐轮调用</h2><p>最多 120 次，最新在前（北京时间）。缓存指模型输入缓存，不是忆核记忆召回。「未上报」不是 0。费用按 <a href="https://api-docs.deepseek.com/zh-cn/quick_start/pricing/">2026-12-18 核对的 DeepSeek 人民币价表</a>显示空闲～高峰估算。实扣以 <a href="https://platform.deepseek.com/">DeepSeek 开放平台</a>为准。</p>"#,
    );
    let rows = match recent(path, since) {
        Ok(r) if !r.is_empty() => r,
        Ok(_) => {
            out.push_str("<p>暂无调用明细</p>");
            return out;
        }
        Err(_) => {
            out.push_str("<p>暂时无法读取逐轮记录</p>");
            return out;
        }
    };
    let (count, total) = rows
        .iter()
        .filter_map(off_peak)
        .fold((0u64, 0u128), |(c, acc), n| (c + 1, acc + n));
    if count != 0 {
        out.push_str(&format!(
            "<p><strong>本表可估算 {count} 笔：</strong>{} ～ {}（不含其他记录）</p>",
            money(total),
            money(total * 2)
        ));
    }
    out.push_str(r#"<div style="overflow:auto"><table><thead><tr><th>时间</th><th>服务</th><th>模型</th><th>类型</th><th>状态</th><th>输入</th><th>输出</th><th>合计</th><th>思考（含在输出）</th><th>缓存命中</th><th>未命中</th><th>命中率</th><th>耗时</th><th>预估费用（CNY）</th></tr></thead><tbody>"#);
    for r in rows.into_iter().rev() {
        let p = match r.p.as_str() {
            "local" => "本机",
            "deepseek" => "DeepSeek",
            _ => "未知",
        };
        let k = match r.k.as_str() {
            "chat" => "对话 / 推理",
            "embedding" => "向量",
            "summary" => "会话摘要",
            _ => "未知",
        };
        let cost = if r.p == "local" {
            "不走在线 API".to_owned()
        } else {
            off_peak(&r)
                .map(|n| format!("{} ～ {}", money(n), money(n * 2)))
                .unwrap_or_else(|| "不可估算".into())
        };
        out.push_str(&format!("<tr><td>{}</td><td>{p}</td><td>{}</td><td>{k}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{cost}</td></tr>",
  date(r.at),r.m,if r.ok{"收到响应"}else{"失败"},value(r.c[0],"未上报"),value(r.c[1],"未上报"),value(r.c[2],"未上报"),value(r.x.reasoning,"未上报"),
  value(r.x.hit,"未上报"),value(r.x.miss,"未上报"),rate(&r),r.ms.map_or_else(||"—".into(),|n|format!("{n} ms"))));
    }
    out.push_str("</tbody></table></div>");
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_rows_and_price() {
        let p = std::env::temp_dir().join(format!(
            "yihe-detail-{}-{}",
            std::process::id(),
            super::super::now()
        ));
        std::fs::write(&p,"1797592650\tlocal\told-model\tchat\tresponse\t13\t2\t15\t1\n1797592651\tdeepseek\tdeepseek-flash\tchat\tresponse\t1000000\t1000000\t2000000\t2\t500000\t500000\t25\n").unwrap();
        let f = html(&p, 0);
        assert!(f.find("deepseek-flash").unwrap() < f.find("old-model").unwrap());
        assert!(f.contains("¥4.51 ～ ¥9.02") && f.contains("50.0%") && f.contains("未上报"));
        assert!(!html(&p, 1797592651).contains("old-model"));
        assert_eq!(date(0), "1970-01-01 08:00:00");
        let _ = std::fs::remove_file(p);
    }
    #[test]
    fn zero_missing_invalid() {
        let a = json::parse(r#"{"usage":{"prompt_tokens":13,"completion_tokens":0}}"#).unwrap();
        assert_eq!(extra(&a, counts(&a)), Extra::default());
        let b = json::parse(
            r#"{"usage":{"prompt_tokens":13,"prompt_tokens_details":{"cached_tokens":0}}}"#,
        )
        .unwrap();
        assert_eq!(
            extra(&b, counts(&b)),
            Extra {
                hit: Some(0),
                miss: Some(13),
                reasoning: None
            }
        );
        let c=json::parse(r#"{"usage":{"prompt_tokens":13,"prompt_cache_hit_tokens":5,"prompt_cache_miss_tokens":2}}"#).unwrap();
        assert_eq!(extra(&c, counts(&c)), Extra::default());
    }
}
