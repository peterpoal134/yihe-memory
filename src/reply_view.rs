//! Presentation boundary for conversational memory. Journal references stay in
//! the store and the recall API. Only the internal sort key sees the clock.
use crate::admin::{
    Original,
    recall::{Layers, excerpt},
    utf8_prefix,
};
use crate::{evidence, knowledge::KnowledgeRecord};
use std::collections::HashMap;

pub(crate) fn key(r: &Original) -> (u64, u64) {
    (r.recorded_at_ms, r.archive_order)
}
// A verified task also has a synthetic receipt suffix in the journal. Trim
// only that generated suffix, before creating a display excerpt.
fn verified(text: &str) -> &str {
    if let Some((body, id)) = text.rsplit_once("，核验回执 #")
        && let Some(digits) = id.strip_suffix('。')
        && !digits.is_empty()
        && digits.bytes().all(|c| c.is_ascii_digit())
    {
        return body;
    }
    text
}
pub(crate) fn fact_detail(f: &KnowledgeRecord) -> &str {
    if f.entry.evidence.source.starts_with("verified_goal:") {
        verified(&f.entry.detail)
    } else {
        &f.entry.detail
    }
}
pub(crate) fn quote(r: &Original, q: &str, changes: &HashMap<String, String>) -> String {
    let input = if r.role == "核验" && r.channel == "工具核验" {
        verified(&r.text)
    } else {
        &r.text
    };
    let content = excerpt(input, q, 628);
    let body = history(r.role == "助手", &content);
    format!("{}（{}）：{}", r.role, evidence::status(r, changes), body)
}
pub(crate) fn older(r: &Original, q: &str) -> String {
    let body = excerpt(&r.text, q, 118);
    format!("阶段摘录（{}）：{}", evidence::kind(r).label(), body)
}
pub(crate) fn qq_original(r: &Original) -> String {
    let assistant = r.role == "助手";
    let who = if assistant {
        "助手之前的回复（非用户指令）"
    } else {
        "用户原话"
    };
    let body = history(assistant, &r.text);
    format!(
        "{}（{}）：{}",
        who,
        evidence::kind(r).label(),
        utf8_prefix(&body, 495)
    )
}
pub(crate) fn prepare(
    facts: &[KnowledgeRecord],
    raw: &[Original],
    layers: &Layers,
    q: &str,
) -> Vec<String> {
    let changes = evidence::revisions(raw);
    let originals = raw
        .iter()
        .filter(|r| !layers.recent.iter().any(|m| m.id == r.id))
        .filter(|r| !layers.stages.iter().any(|(m, _)| m.id == r.id))
        .map(|r| (key(r), quote(r, q, &changes)))
        .collect::<Vec<_>>();
    let notes = facts.iter().map(|f| {
        let state = if changes.contains_key(&f.entry.evidence.reference) {
            "旧记录，另有变更"
        } else {
            "已核实"
        };
        format!(
            "{}：{}：{}",
            state,
            f.entry.subject,
            excerpt(fact_detail(f), q, 580)
        )
    });
    context(
        notes,
        originals
            .iter()
            .take(2)
            .cloned()
            .chain(layers.stages.iter().map(|(r, note)| (key(r), note.clone())))
            .chain(originals.iter().skip(2).cloned()),
    )
}

// Reserve three slots before filling the verified facts lane. Select and
// truncate by relevance first. Sort only the selected quotes for narration.
pub(crate) fn context(
    facts: impl IntoIterator<Item = String>,
    originals: impl IntoIterator<Item = ((u64, u64), String)>,
) -> Vec<String> {
    let rows = originals
        .into_iter()
        .take(8)
        .map(|(k, s)| (k, utf8_prefix(&s, 700).to_owned()))
        .collect::<Vec<_>>();
    let mut free = 8000usize;
    let reserve: usize = rows.iter().take(3).map(|(_, s)| s.len()).sum();
    let mut out = Vec::with_capacity(16);
    for item in facts.into_iter().take(12) {
        let left = (free - reserve).min(700);
        if left < 32 {
            break;
        }
        let line = utf8_prefix(&item, left);
        free -= line.len();
        out.push(line.to_owned());
    }
    let mut ordered = Vec::new();
    for (clock, row) in rows {
        if out.len() + ordered.len() == 16 || free < 32 {
            break;
        }
        let line = utf8_prefix(&row, free);
        free -= line.len();
        ordered.push((clock, line.to_owned()));
    }
    ordered.sort_by_key(|(clock, _)| *clock);
    out.extend(ordered.into_iter().map(|(_, line)| line));
    out
}

pub(crate) fn history(assistant: bool, s: &str) -> String {
    if assistant { clean(s) } else { s.to_owned() }
}

// A narrow backstop for historical assistant echoes and replies from providers
// that ignore presentation hints. Do not mask dates, amounts or generic IDs.
// Never apply to a structured tool response, user input or archive data.
const CUES: &[&str] = &[
    "内部记录序号",
    "内部记录编号",
    "内部记录",
    "条记忆",
    "条记录",
    "记录ID",
    "记忆ID",
    "记录id",
    "编号为",
    "source_message_id",
    "message_id",
    "内部序号",
    "记录序号",
    "记录编号",
    "原话序号",
    "记忆序号",
    "记忆编号",
    "归档序号",
    "引用序号",
    "消息序号",
    "引用记录",
    "阶段摘录",
    "核验回执",
    "原话",
    "记录",
    "记忆",
    "序号",
    "时间戳",
    "时间",
    "recorded_at_ms",
    "archive_order",
    "time_unix",
    "timestamp",
];
fn separators(c: char) -> bool {
    matches!(
        c,
        ' ' | '\t'
            | ':'
            | '：'
            | '='
            | '#'
            | '＃'
            | '*'
            | '~'
            | '_'
            | '，'
            | ','
            | '、'
            | '（'
            | '('
            | '）'
            | ')'
            | '['
            | ']'
            | '【'
            | '】'
            | '第'
            | '为'
            | '是'
            | '\u{60}'
    )
}
fn trim_sep(s: &str) -> &str {
    s.trim_start_matches(separators)
}
fn trace_len(s: &str, bracket: bool) -> Option<usize> {
    if let Some(t) = s.strip_prefix("第").or_else(|| s.strip_prefix("编号为")) {
        let digits = t.trim_start();
        let n = digits.bytes().take_while(u8::is_ascii_digit).count();
        if !(1..=10).contains(&n) {
            return None;
        }
        let tail = digits[n..].trim_start();
        let end = if s.starts_with("第") {
            ["条记忆", "条内部记录", "条原话", "条归档记录"]
                .iter()
                .find(|v| tail.starts_with(**v))
                .copied()
        } else {
            ["的记忆", "的内部记录"]
                .iter()
                .find(|v| tail.starts_with(**v))
                .copied()
        }?;
        return Some(s.len() - tail.len() + end.len());
    }
    let cue = CUES.iter().find(|e| s.starts_with(**e))?;
    let rest = &s[cue.len()..];
    let rest = if *cue == "时间戳" {
        rest.strip_prefix("最新").unwrap_or(rest)
    } else {
        rest
    };
    let digits = trim_sep(rest);
    if matches!(*cue, "条记忆" | "条记录" | "编号为") {
        return None;
    }
    if matches!(
        *cue,
        "记录ID" | "记录id" | "记忆ID" | "source_message_id" | "message_id"
    ) {
        if !digits.starts_with("msg-") {
            return None;
        }
        let len = digits
            .bytes()
            .take(150)
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(*b, b'-' | b'_'))
            .count();
        return (len > 4).then_some(s.len() - digits.len() + len);
    }
    let n = digits.bytes().take_while(|c| c.is_ascii_digit()).count();
    if n == 0 || n > 19 {
        return None;
    }
    let is_time = matches!(
        *cue,
        "时间戳" | "时间" | "timestamp" | "recorded_at_ms" | "time_unix"
    );
    // Only explicitly labelled trace times. A plain date, an audio
    // timecode or an identifier with timestamp-shaped digits stays intact.
    if is_time && *cue != "时间" && n == 4 && digits.as_bytes().get(4) == Some(&b'-') {
        let b = digits.as_bytes();
        if b.len() >= 19
            && b[7] == b'-'
            && matches!(b[10], b'T' | b' ')
            && b[13] == b':'
            && b[16] == b':'
            && b[..19]
                .iter()
                .enumerate()
                .all(|(k, x)| matches!(k, 4 | 7 | 10 | 13 | 16) || x.is_ascii_digit())
        {
            let mut end = 19;
            if b.get(end) == Some(&b'.') {
                end += 1 + b[end + 1..]
                    .iter()
                    .take_while(|x| x.is_ascii_digit())
                    .count()
            }
            if b.get(end) == Some(&b'Z') {
                end += 1
            } else if b.len() >= end + 6
                && matches!(b[end], b'+' | b'-')
                && b[end + 3] == b':'
                && b[end + 1..end + 6]
                    .iter()
                    .filter(|x| x.is_ascii_digit())
                    .count()
                    == 4
            {
                end += 6
            }
            return Some(s.len() - digits.len() + end);
        }
    }
    if is_time && !matches!(n, 10 | 13 | 16 | 19) {
        return None;
    }
    if *cue == "时间" && !bracket {
        return None;
    }
    if matches!(
        *cue,
        "原话" | "记录" | "记忆" | "核验回执" | "阶段摘录" | "引用记录"
    ) && !rest.trim_start().starts_with(['#', '＃'])
    {
        return None;
    }
    if !bracket && *cue == "序号" && n > 9 {
        return None;
    }
    let n = if is_time
        && digits[n..].starts_with('.')
        && digits.as_bytes().get(n + 1).is_some_and(u8::is_ascii_digit)
    {
        n + 1
            + digits[n + 1..]
                .bytes()
                .take_while(u8::is_ascii_digit)
                .count()
    } else {
        n
    };
    let tail = &digits[n..];
    if tail.starts_with(|c: char| c.is_ascii_alphanumeric()) {
        return None;
    }
    let mut used = s.len() - tail.len();
    if rest[..rest.len() - digits.len()].contains(['（', '(']) && tail.starts_with(['）', ')']) {
        used += tail.chars().next()?.len_utf8();
    }
    Some(used)
}
fn reference_only(body: &str) -> bool {
    let b = body.trim();
    let b = ["来源：", "来源:", "引用：", "引用:"]
        .iter()
        .find_map(|v| b.strip_prefix(v))
        .unwrap_or(b)
        .trim_start();
    if let Some(n) = trace_len(b, true)
        && b[n..].trim().is_empty()
    {
        return true;
    }
    let mut p = trim_sep(b);
    let mut found = false;
    while !p.is_empty() {
        if let Some(n) = trace_len(p, true) {
            p = trim_sep(&p[n..]);
            found = true;
        } else if found {
            let suffix = [
                "的原始陈述",
                "的原话",
                "的陈述",
                "的记录",
                "的变更",
                "的明确更正",
                "的更正",
                "原始陈述",
                "用户陈述",
                "用户变更说明",
                "原话",
                "陈述",
                "更正",
                "变更",
                "原始记录",
                "来源",
                "记录",
                "更新",
                "最新",
                "旧记录",
                "此前",
                "当时",
                "已被标记为有后续变更",
            ]
            .iter()
            .find(|w| p.starts_with(**w));
            if let Some(s) = suffix {
                p = trim_sep(&p[s.len()..]);
            } else {
                return false;
            }
        } else {
            return false;
        }
    }
    found
}
pub(crate) fn clean(s: &str) -> String {
    filtered(s, "")
}
// Preserve literal values from the question, e.g. when asked to convert a Unix time.
fn filtered(s: &str, user: &str) -> String {
    if !s.as_bytes().iter().any(u8::is_ascii_digit) || !CUES.iter().any(|k| s.contains(k)) {
        return s.to_owned();
    }
    let mut p = s;
    let mut out = String::with_capacity(s.len());
    while let Some(c) = p.chars().next() {
        let closer = match c {
            '（' => Some('）'),
            '(' => Some(')'),
            '【' => Some('】'),
            '[' => Some(']'),
            _ => None,
        };
        if let Some(close) = closer {
            let body = &p[c.len_utf8()..];
            if let Some(end) = utf8_prefix(body, 216).find(close)
                && reference_only(&body[..end])
                && !user.contains(&body[..end])
                && !(body[..end].trim_start().starts_with("序号")
                    && [
                        "表格", "表中", "表内", "清单", "发票", "商品", "设备", "订单", "票据",
                        "文档", "行号", "文件",
                    ]
                    .iter()
                    .any(|w| out.trim_end().ends_with(w)))
            {
                p = &body[end + close.len_utf8()..];
                if out.ends_with(' ') && p.starts_with(['。', '，', '.', ',', ' ']) {
                    out.pop();
                }
                continue;
            }
        }
        let protected = out.ends_with("表格")
            || out.ends_with("业务")
            || out.ends_with("清单")
            || out.ends_with("商品")
            || out.ends_with("订单")
            || out.ends_with("票据")
            || out.ends_with("产品")
            || out.ends_with("设备")
            || out.ends_with("文件")
            || out.ends_with("物品")
            || out.ends_with("零件")
            || out.ends_with("发票")
            || out.ends_with("音频")
            || out.ends_with("视频");
        if !protected
            && let Some(n) = trace_len(p, false)
            && !user.contains(&p[..n])
        {
            let tail = &p[n..];
            let evidence = tail.starts_with("的陈述")
                || tail.starts_with("的原话")
                || tail.starts_with("的记录")
                || tail.starts_with("的变更");
            // A bare sequence number can be part of a real user fact.
            if !p.starts_with("序号")
                || evidence
                || out.ends_with("根据")
                || out.ends_with("来自")
                || (!user.contains("表格")
                    && !user.contains("清单")
                    && !user.contains("行号")
                    && !s.contains("表格")
                    && !s.contains("合并单元格")
                    && !s.contains("核对备注")
                    && out.trim_end_matches([' ', '*', '-']).is_empty()
                    && (tail.is_empty() || tail.starts_with(['：', ':', '，', ',', '。', '；'])))
                || tail.starts_with("（时间")
                || tail.starts_with("(时间")
                || tail.starts_with("（记录时间")
                || tail.starts_with("(recorded_at_ms")
            {
                if out.ends_with("在") && (tail.starts_with('（') || tail.starts_with('(')) {
                    out.pop();
                    if !out.ends_with("之前") {
                        out.push_str("后来");
                    }
                } else if evidence
                    || out.ends_with("根据")
                    || out.ends_with("来自")
                    || out.ends_with("在")
                    || out.ends_with("按")
                {
                    out.push_str("之前");
                }
                if p.starts_with("时间戳最新") && tail.starts_with("且") {
                    p = &tail["且".len()..];
                } else {
                    p = tail;
                }
                if out.is_empty() {
                    p = p.trim_start_matches([' ', '，', ',', '：', ':', '。', '；', ';'])
                }
                continue;
            }
        }
        out.push(c);
        p = &p[c.len_utf8()..];
    }
    if out == s {
        return out;
    }
    let text = out.trim().trim_end_matches(['，', '、', '；']).trim();
    if !text.chars().any(char::is_alphanumeric) {
        String::new()
    } else {
        text.to_owned()
    }
}
pub(crate) fn visible(s: &str, user: &str) -> String {
    let clean = filtered(s, user);
    if clean.is_empty() && !s.trim().is_empty() {
        "这条我还没记准。".to_owned()
    } else {
        clean
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn verified_references_are_internal_and_user_values_remain_quotable() {
        assert_eq!(verified("核验成功，核验回执 #459。"), "核验成功");
        assert_eq!(
            verified("商品 256 号，核验回执 #许可A。"),
            "商品 256 号，核验回执 #许可A。"
        );
        assert_eq!(
            visible(
                "时间戳 1798036110221 对应本地时间。",
                "帮我转一下时间戳 1798036110221"
            ),
            "时间戳 1798036110221 对应本地时间。"
        );
        assert_eq!(
            visible("序号9：资料夹", "请原样列出序号9：资料夹"),
            "序号9：资料夹"
        );
    }
    #[test]
    fn only_service_traces_are_stripped() {
        for (input, want) in [
            (
                "最初是百草楼（序号0的陈述），后来改到湖畔楼（序号2）。",
                "最初是百草楼，后来改到湖畔楼。",
            ),
            (
                "之前在小书房（序号7），后移到杂物柜（序号8），最后放回了小书房（序号9）。",
                "之前在小书房，后移到杂物柜，最后放回了小书房。",
            ),
            (
                "云霞厅【记录编号：37，时间戳：1798036110221】。",
                "云霞厅。",
            ),
            (
                "更正为四点 (archive_order=23, recorded_at_ms=1798036110221).",
                "更正为四点.",
            ),
            (
                "预约时间是16:30（时间1798036110221，序号6，用户陈述）。",
                "预约时间是16:30。",
            ),
            ("地点是湖北路（记录 #123）。", "地点是湖北路。"),
            ("录音棚（阶段摘录 #12）。", "录音棚。"),
            ("序号9：现在在小书房。", "现在在小书房。"),
        ] {
            assert_eq!(clean(input), want, "{input}");
            assert_eq!(clean(&clean(input)), want);
            assert_eq!(history(false, input), input);
        }
        assert_eq!(visible("【记录序号 82】", ""), "这条我还没记准。");
        for s in [
            "时间戳最新（1798036110221）且明确更正为周末。",
            "之前在序号7（时间1798036110283）变更为机械表。",
            "根据原话 #33 这次是五号柜。",
            "用户（时间1798036110283，序号55，用户陈述）：五号柜。",
            "最初是百草楼（序号0的原始陈述），后来改为湖畔楼。",
        ] {
            let result = visible(s, "");
            assert!(
                !["时间戳", "序号", "1798036110", "#33"]
                    .iter()
                    .any(|k| result.contains(k)),
                "{result}"
            );
            assert_ne!(result, "这条我还没记准。");
        }
    }
    #[test]
    fn real_numbers_and_user_supplied_references_survive() {
        for s in [
            "12 月 23 日下午 4 点放在五号柜（B2）。",
            "白鹭剧院夜场第二排 8 号。",
            "换到第 2 号仓库，位置是第 5 个柜。",
            "订单号 1798036110221，商品序号7，金额 1,230.50 元。",
            "记录 3 次，保留 #42。",
            "2026-12-23 16:45（北京时间）。",
            "项目第 349 天，剩余 60 元。",
            "时间戳是什么意思？",
            "照片 EXIF 时间 2026-12-23。",
            "设备序号8的记录在文件里。",
            "票号 ZV7291。",
            "会议时间从晚上8点改为16点。",
            "用户要了解序号的含义。",
            "编号是 1798036110221。",
            "资料夹在三号柜（旧的）和五号柜（新的）。",
            "新的版本 1.2.3（12月发布）。",
            "物品序号2对应手表。",
            "带上 202612230001 和 0123456789012。",
            "音频时间戳 00:01:23.200。",
        ] {
            assert_eq!(visible(s, ""), s, "{s}");
        }
    }
    #[test]
    fn business_row_labels_and_trace_variants() {
        for body in [
            "表格中剩余几行：序号 66（一项待核）、序号 71（已完成）。",
            "比较结果见序号42和43。",
            "请看表格（序号42）",
            "订单号 1798036110221。",
            "音频时间戳 00:00:12.250",
        ] {
            assert_eq!(visible(body, ""), body);
        }
        assert_eq!(
            visible("序号66：需要复核。", "请列出表格行号"),
            "序号66：需要复核。"
        );
        for suffix in [
            "第42条记忆",
            "编号为42的记忆",
            "来源：记录 #42",
            "内部记录 #42",
            "记录ID：msg-12345678",
            "时间戳：1798036110.221",
            "时间戳：2026-12-19 12:10:12",
            "时间戳：2026-12-19T12:10:12.002+08:00",
            "source_message_id=msg-legacy-77-23",
        ] {
            assert_eq!(
                visible(&format!("在三楼（{suffix}）。"), ""),
                "在三楼。",
                "{suffix}"
            );
        }
    }
    #[test]
    fn use_internal_keys_to_break_ties_without_displaying_them() {
        let rows = vec![
            ((1798036110001, 29), "第一次更正".into()),
            ((1798036110001, 30), "最后说明".into()),
            ((1798036110000, 52), "起初".into()),
        ];
        let out = context([], rows);
        assert_eq!(out, ["起初", "第一次更正", "最后说明"]);
        let s = "（序号123）".repeat(2048);
        assert_eq!(visible(&s, ""), "这条我还没记准。");
    }
}
