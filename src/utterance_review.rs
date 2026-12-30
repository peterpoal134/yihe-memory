//! Read-only checks on utterances already approved for this answer.
//! Quoted characters stay in the source speaker's perspective. Only
//! unquoted indirect speech can change perspective. No model calls or I/O.
use super::{Focus, Original, any, direct, history_question, subject_binding};
use std::ops::Range;

const SEP: &[char] = &['。', '!', '！', '；', ';', '，', ',', '？', '?', '\n'];
fn flat(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}
fn unambiguous(s: &str) -> bool {
    !any(
        s,
        &[
            "如果",
            "要是",
            "假如",
            "假设",
            "据说",
            "举例",
            "比如",
            "听说",
            "以为",
            "他说",
            "她说",
            "别人说",
            "转述",
            "扮演",
            "角色互换",
            "引用",
            "可能是",
            "没法确认",
            "不确定",
            "他让我",
            "她让我",
            "你们",
            "我们",
            "我俩",
            "他叫你",
            "她叫你",
            "咱们",
            "想象",
        ],
    )
}
fn eligible(q: &str) -> bool {
    q.len() <= 480
        && history_question(q)
        && unambiguous(q)
        && !Focus::new(q).public()
        && !any(
            q,
            &[
                "原封",
                "一字不",
                "复述",
                "照抄",
                "翻译",
                "分角色",
                "对比",
                "先后顺序",
                "分别是",
                "你当时怎么回",
                "你怎么答",
                "你回答的",
                "你说过什么",
                "你的原话",
            ],
        )
}
/// Half-open byte ranges encompassing matched quotation marks. An unclosed
/// quote, nested quotations or a code sample inhibits all edits.
fn quotes(s: &str) -> Option<Vec<Range<usize>>> {
    let mut open = None;
    let mut ranges = Vec::new();
    for (i, c) in s.char_indices() {
        if let Some((start, closing)) = open
            && c == closing
        {
            ranges.push(start..i + c.len_utf8());
            if ranges.len() > 6 {
                return None;
            }
            open = None;
            continue;
        }
        let closing = match c {
            '“' => '”',
            '「' => '」',
            '『' => '』',
            '‘' => '’',
            '"' => '"',
            '\'' => '\'',
            '”' | '」' | '』' | '’' | '\u{60}' => return None,
            _ => continue,
        };
        if open.is_some() {
            return None;
        }
        open = Some((i, closing));
    }
    open.is_none().then_some(ranges)
}
fn keypair(a: char, b: char) -> bool {
    [a,b].iter().all(|c|c.is_alphanumeric()&&!"我你他她它的了是这那呀呢吧嘛吗么哪谁什么怎当为又给就曾没之前以前说过还要让会得也或在着个后去啦和有想问记".contains(*c))
}
/// Score distinct content in the same record, never construct a fact by
/// joining one person's pronoun to a different person's action.
fn overlap(a: &str, b: &str) -> usize {
    let mut k = 0;
    let mut last = None;
    for (i, c) in a.char_indices().take(128) {
        if let Some((j, p)) = last
            && keypair(p, c)
            && b.contains(&a[j..i + c.len_utf8()])
        {
            k += 1;
            if k == 4 {
                break;
            }
        }
        last = Some((i, c))
    }
    k
}
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
enum Slot {
    Possessor,
    Doer,
}
struct Mention<'a> {
    at: usize,
    who: char,
    kind: Slot,
    predicate: &'a str,
    explicit: bool,
    asked: bool,
}
fn mentions(s: &str) -> impl Iterator<Item = Mention<'_>> {
    s.char_indices().filter_map(move |(at, who)| {
        if !matches!(who, '我' | '你') {
            return None;
        }
        let left = &s[..at];
        let right = &s[at + who.len_utf8()..];
        if right.is_empty()
            || right.starts_with(['们', '爸', '妈', '姐', '弟', '哥', '妹', '家', '俩'])
            || left.ends_with(['他', '她'])
        {
            return None;
        }
        let (kind, stem, explicit) = if let Some(t) = right.strip_prefix('的') {
            (Slot::Possessor, t, true)
        } else {
            let directive = [
                "让",
                "请",
                "催",
                "要",
                "叫",
                "建议",
                "希望",
                "提醒",
                "拜托",
                "交给",
                "要求",
                "嘱咐",
                "叮嘱",
                "麻烦",
                "问",
                "劝",
                "安排",
                "托",
                "需要",
                "看到",
                "看见",
                "发现",
                "目睹",
                "留意到",
                "注意到",
            ]
            .iter()
            .any(|p| left.ends_with(p));
            if !directive
                && !left.is_empty()
                && ![
                    "你说",
                    "你说过",
                    "你当时说",
                    "当时",
                    "之前",
                    "然后",
                    "接着",
                    "原来",
                    "后来",
                    "这次",
                    "所以",
                    "当初",
                    "当时是",
                    "那次",
                    "是",
                    "那就",
                    "还是",
                ]
                .iter()
                .any(|p| left.ends_with(p))
            {
                return None;
            }
            let mut tail = right;
            for _ in 0..4 {
                if let Some(word) = [
                    "先去", "先把", "记得", "亲自", "赶快", "马上", "应该", "可以", "继续", "赶紧",
                    "不要", "不用", "最好", "先", "去", "再", "来", "把", "要", "就", "该", "别",
                ]
                .iter()
                .find(|v| tail.starts_with(**v))
                {
                    tail = &tail[word.len()..]
                } else {
                    break;
                }
            }
            if tail.starts_with([
                '你', '我', '他', '她', '谁', '们', '的', '是', '说', '问', '让', '想', '不', '没',
            ]) {
                return None;
            }
            (Slot::Doer, tail, directive)
        };
        let end = stem
            .find(|c: char| !c.is_alphanumeric() || "你我他她了嘛呢吗呀吧".contains(c))
            .unwrap_or(stem.len());
        let pred = &stem[..end];
        if pred.is_empty() || (kind == Slot::Possessor && pred.chars().count() < 2) {
            return None;
        }
        Some(Mention {
            at,
            who,
            kind,
            predicate: pred,
            explicit,
            asked: left.ends_with('问'),
        })
    })
}
fn align(a: &Mention<'_>, b: &Mention<'_>) -> usize {
    if a.kind != b.kind && !(a.asked && b.asked) {
        return 0;
    }
    // With an explicit addressee, the connectors before a companion
    // describe the same position. Do not collapse unrelated predicates.
    let together = |s: &str| s.starts_with(['跟', '和', '同']) && s.chars().count() >= 3;
    let offset =
        usize::from(a.explicit && b.explicit && together(a.predicate) && together(b.predicate));
    let n = a
        .predicate
        .chars()
        .skip(offset)
        .zip(b.predicate.chars().skip(offset))
        .take_while(|(x, y)| x == y)
        .count();
    if n >= 2 && (a.kind == Slot::Possessor || a.explicit || b.explicit) {
        return n.min(6);
    }
    if n >= 3
        && a.kind == Slot::Doer
        && a.predicate == b.predicate
        && !any(
            a.predicate,
            &[
                "觉得", "理解", "认为", "知道", "记得", "也", "同样", "一起", "好像",
            ],
        )
    {
        return n.min(6);
    }
    // A one-character verb requires a shared topic in both the question
    // and answer and an explicit assignment outside the quotation.
    if n == 1
        && a.explicit
        && a.kind == Slot::Doer
        && (a.predicate.chars().count() == 1 || b.predicate.chars().count() == 1)
    {
        1
    } else {
        0
    }
}
fn other(who: char) -> char {
    if who == '你' { '我' } else { '你' }
}
fn align_part(part: &str, records: &[String], question: &str, answer: &str) -> String {
    if !unambiguous(part)
        || part.contains(['?', '？'])
        || any(
            part,
            &[
                "没说",
                "没提",
                "没让",
                "不是让",
                "没有让",
                "原句里",
                "这句话里",
                "现在",
                "这回",
                "这次",
                "另外",
                "其实我也",
                "你的意思",
                "我的意思",
                "要不要",
                "你也",
                "我也",
                "一起",
                "之前没",
            ],
        )
    {
        return part.to_owned();
    }
    let mut edits = vec![];
    for target in mentions(part).take(5) {
        let mut owner = None;
        let mut ambiguous = false;
        for text in records {
            let query_hits = overlap(question, text);
            let reply_hits = overlap(answer, text);
            if query_hits == 0 && reply_hits < 2 {
                continue;
            }
            for source in text
                .split(SEP)
                .filter(|s| {
                    !s.ends_with(['吗', '么', '嘛', '呢'])
                        && !any(
                            s,
                            &[
                                "是不是",
                                "能不能",
                                "要不要",
                                "有没有",
                                "还是",
                                "好不好",
                                "对不对",
                                "猜猜",
                                "也要",
                                "一起",
                            ],
                        )
                })
                .flat_map(mentions)
            {
                // The listener in a reporting clause is distinct from
                // the subject of the reported event. A matched verb below
                // the reporting verb cannot change its addressee.
                if target.asked && !source.asked {
                    continue;
                }
                let strength = align(&target, &source);
                if strength == 0
                    || (strength == 1
                        && (query_hits == 0
                            || reply_hits == 0
                            || !question.chars().any(|c| {
                                target.predicate.starts_with(c) && source.predicate.starts_with(c)
                            })))
                {
                    continue;
                }
                if owner.is_some_and(|p| p != source.who) {
                    ambiguous = true;
                    break;
                }
                owner = Some(source.who);
            }
        }
        if !ambiguous && owner == Some(target.who) {
            let left = &part[..target.at];
            let same = other(target.who);
            if [
                "问", "让", "催", "叫", "请", "提醒", "建议", "拜托", "嘱咐", "希望", "告诉",
            ]
            .iter()
            .any(|p| {
                left.strip_suffix(p)
                    .is_some_and(|head| head.ends_with(same))
            }) {
                continue;
            }
            edits.push((target.at, target.who))
        }
    }
    let mut fixed = part.to_owned();
    for (at, who) in edits.into_iter().rev() {
        fixed.replace_range(at..at + who.len_utf8(), &other(who).to_string());
    }
    fixed
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Detail {
    Place,
    Time,
    Person,
    Count,
    Reason,
}
fn field(s: &str) -> Option<Detail> {
    if any(s, &["原因", "为什么", "为何", "为啥", "理由"]) {
        Some(Detail::Reason)
    } else if any(
        s,
        &["哪天", "时间", "几点", "什么时候", "何时", "多久", "日期"],
    ) {
        Some(Detail::Time)
    } else if any(s, &["谁", "人名", "名字", "哪位", "哪个人"]) {
        Some(Detail::Person)
    } else if any(s, &["多少", "数量", "金额", "几份", "几次", "几个"]) {
        Some(Detail::Count)
    } else if any(
        s,
        &[
            "哪儿",
            "哪里",
            "地方",
            "何处",
            "地点",
            "在哪",
            "从哪",
            "到哪",
            "来源",
            "途径",
            "哪个平台",
            "哪个渠道",
            "哪一站",
        ],
    ) {
        Some(Detail::Place)
    } else {
        None
    }
}
// Keep the value with its unit or locative suffix. A shared topic alone is
// insufficient to remove a qualification ("three days" vs "three weeks").
fn has_detail(f: Detail, source: &str, reported: Option<&str>) -> bool {
    for part in source.split(SEP) {
        if part.is_empty()
            || any(
                part,
                &[
                    "没说",
                    "没提",
                    "不知道",
                    "不确定",
                    "不在",
                    "没在",
                    "不是",
                    "不清楚",
                    "不记得",
                    "不方便",
                    "没有说",
                    "没有提",
                    "未定",
                    "哪些",
                    "哪儿",
                    "哪天",
                    "哪里",
                    "哪个",
                    "什么地方",
                    "为什么",
                    "几时",
                    "几号",
                    "几点",
                    "几个",
                    "是否因为",
                    "是不是因为",
                ],
            )
        {
            continue;
        }
        let same = |term: &str| reported.is_none_or(|line| line.contains(term));
        if matches!(f, Detail::Reason | Detail::Person) {
            let signals: &[&str] = if f == Detail::Reason {
                &["因为", "原因是", "由于", "是为了"]
            } else {
                &["名字是", "叫做", "名叫", "负责人是"]
            };
            if signals.iter().any(|k| {
                part.split_once(k).is_some_and(|(_, v)| {
                    v.chars().count() >= 2
                        && !any(
                            v,
                            &[
                                "谁",
                                "什么",
                                "不知道",
                                "没确定",
                                "不详",
                                "不明",
                                "没有说",
                                "没提",
                            ],
                        )
                        && same(v)
                })
            }) {
                return true;
            }
            continue;
        }
        for (i, c) in part.char_indices() {
            let left = &part[..i];
            let end = i + c.len_utf8();
            if f == Detail::Place {
                if !"上里站市省县区馆场厅室店镇村园楼路港".contains(c) {
                    continue;
                }
                let start = left
                    .char_indices()
                    .rev()
                    .take_while(|(_, x)| {
                        x.is_alphanumeric()
                            && !"我你他她它在从去到哪这那的问说往于自经把给".contains(*x)
                    })
                    .last()
                    .map_or(i, |(j, _)| j);
                let word = &left[start..];
                if word.is_empty() || word.chars().count() > 16 {
                    continue;
                }
                let marked = any(
                    &left[..start],
                    &[
                        "从", "在", "到", "去", "来自", "寄往", "源自", "发往", "经由", "送往",
                        "取自", "位于",
                    ],
                );
                let concrete = if word.is_ascii() {
                    word.len() >= 2 && word.chars().any(|x| x.is_ascii_alphabetic())
                } else {
                    marked && (word.chars().count() >= 2 || !"上里".contains(c))
                };
                if concrete && same(&part[start..end]) {
                    return true;
                }
            } else {
                let units = if f == Detail::Time {
                    "年月日号点时分秒"
                } else {
                    "个次份张页元箱辆杯本条台件袋封天米斤盏"
                };
                if !units.contains(c) {
                    continue;
                }
                let number =
                    |p: char| p.is_ascii_digit() || "零一二三四五六七八九十百千万两".contains(p);
                if let Some((j, _)) = left
                    .char_indices()
                    .rev()
                    .take_while(|(_, p)| number(*p))
                    .last()
                    && reported.is_none_or(|line| {
                        line.match_indices(&part[j..end])
                            .any(|(k, _)| !line[..k].ends_with(number))
                    })
                {
                    return true;
                }
            }
        }
    }
    false
}
fn contradicts(part: &str, q: &str, verified: &[&str], records: &[String], before: &str) -> bool {
    if part.contains(['?', '？']) || !unambiguous(part) || part.chars().count() > 32 {
        return false;
    }
    let Some(f) = field(part) else { return false };
    if field(q) != Some(f)
        || !any(
            part,
            &[
                "没提",
                "没有提",
                "没说",
                "没有说",
                "没给出",
                "没写",
                "没有写",
                "没讲",
                "没交代",
                "没有交代",
                "未提",
                "没告诉",
                "没指明",
                "没问",
                "未说",
            ],
        )
    {
        return false;
    }
    if any(
        part,
        &[
            "具体",
            "详细",
            "门牌",
            "准确",
            "确切",
            "姓什么",
            "全名",
            "哪一天",
            "为什么没",
            "怎么没",
            "没说错",
            "没说清",
            "是否",
            "到底有没有",
            "其他",
            "另外",
            "别的",
            "第二",
            "下一",
            "这次",
            "后来",
            "后来又",
            "还有谁",
            "更早",
            "还没",
            "只字未提的是",
            "你没说过吗",
        ],
    ) {
        return false;
    }
    // A missing detail about a second event is compatible with this
    // answer. Keep event qualifiers instead of deleting an entire clause.
    if any(
        part,
        &[
            "但也",
            "只是",
            "不过",
            "几点到",
            "几点走",
            "费用",
            "单价",
            "多少人",
            "几个人",
            "下车",
            "上车",
            "返回",
            "出发",
            "结束",
            "开始",
            "上次",
            "下次",
            "以及",
            "还有",
            "另外",
            "之后",
            "之前",
            "其他人",
            "还是",
            "只问",
            "而是",
        ],
    ) {
        return false;
    }
    if verified.iter().any(|t| has_detail(f, t, None)) {
        return true;
    }
    if before.contains(['“', '”', '「', '」', '『', '』', '"', '\'', '‘', '’']) {
        return false;
    }
    let line = flat(
        before
            .trim_end_matches(SEP)
            .rsplit(['。', '?', '？', '！', '!', '；', ';', '\n'])
            .next()
            .unwrap_or(""),
    );
    if line.len() > 512
        || !unambiguous(&line)
        || any(
            &line,
            &[
                "没提",
                "没说",
                "不确定",
                "可能",
                "不在",
                "没在",
                "不是",
                "猜",
                "记错",
                "推测",
            ],
        )
    {
        return false;
    }
    records
        .iter()
        .any(|t| overlap(q, t) > 0 && overlap(&line, t) > 0 && has_detail(f, t, Some(&line)))
}
fn unsupported_contrast(part: &str, before: &str, q: &str, records: &[String]) -> bool {
    let s = part.trim().trim_end_matches(SEP);
    let Some(label) = s.strip_prefix("不是").or_else(|| s.strip_prefix("并非")) else {
        return false;
    };
    // "what kind of <category>?" is not evidence that the answer is
    // excluded from that category. Preserve an actual contrast in the source.
    if !(1..=8).contains(&label.chars().count())
        || !label.chars().all(char::is_alphabetic)
        || before.trim().is_empty()
        || !["什么", "哪种", "哪类", "哪一种", "啥", "哪个", "哪款"]
            .iter()
            .any(|t| q.contains(&format!("{t}{label}")))
    {
        return false;
    }
    let Some(value) = before
        .trim_end_matches(SEP)
        .split(SEP)
        .next_back()
        .map(str::trim)
    else {
        return false;
    };
    let pair = value
        .chars()
        .rev()
        .take(2)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<String>();
    pair.chars().count() == 2
        && records.iter().any(|v| v.contains(&pair))
        && !records
            .iter()
            .any(|v| v.contains(s) || v.contains("而是") || v.contains("并非"))
}

fn repair_name(part: &str, binding: Option<(char, &str)>) -> String {
    let Some((speaker, label)) = binding else {
        return part.to_owned();
    };
    let t = part.trim_start();
    let rest = [
        "你当时说",
        "你之前说",
        "你说的是",
        "你说过",
        "你说",
        "那时",
        "当时",
        "以前",
        "之前",
        "当初",
        "所以",
        "其实",
        "也就是说",
    ]
    .iter()
    .find_map(|p| t.strip_prefix(p))
    .unwrap_or(t)
    .trim_start();
    let mut folded = flat(rest);
    if let Some(tail) = folded.strip_prefix(speaker)
        && let Some(claim) = ["这边", "那边", "这方", "那方", "本人", "自己"]
            .iter()
            .find_map(|s| tail.strip_prefix(s))
    {
        folded = format!("{speaker}{claim}");
    }
    if [
        "是",
        "叫",
        "使用",
        "用的是",
        "使用的是",
        "在用",
        "用",
        "负责",
        "属于",
    ]
    .iter()
    .any(|v| {
        folded
            .strip_prefix(&format!("{speaker}{v}{label}"))
            .is_some_and(|r| {
                !label.is_ascii() || !r.starts_with(|c: char| c.is_ascii_alphanumeric())
            })
    }) {
        let i = part.len() - rest.len();
        if part[i..].starts_with(speaker) {
            let mut fixed = part.to_owned();
            fixed.replace_range(i..i + speaker.len_utf8(), &other(speaker).to_string());
            return fixed;
        }
    }
    part.to_owned()
}
fn named(q: &str, rows: &[&str]) -> Option<(char, String)> {
    if !any(q, &["谁", "哪位", "哪个人"])
        || any(
            q,
            &[
                "谁说",
                "谁问",
                "最早",
                "后来",
                "几次",
                "我和你",
                "你和我",
                "现在谁",
                "以前和",
            ],
        )
    {
        return None;
    }
    let mut resolved = None;
    for body in rows {
        if let Some(binding) = subject_binding(body, q) {
            if resolved.as_ref().is_some_and(|x| x != &binding) {
                return None;
            }
            resolved = Some(binding);
        }
    }
    resolved
}
// A restatement of the very same positive or negative predicate cannot
// reverse its polarity. Do not infer anything from a different event.
fn inverted(part: &str, quoted: &[&str]) -> bool {
    let s = part.trim().trim_end_matches(SEP);
    if s.len() > 180
        || quoted.is_empty()
        || !unambiguous(s)
        || any(
            s,
            &[
                "是不是",
                "有没有",
                "是否",
                "也许",
                "可能",
                "还没",
                "并不是说",
                "并不代表",
                "不能确定",
                "打算",
                "想要",
                "但后来",
                "现在",
                "反而",
                "不一定",
                "以前",
                "并不是没",
                "并非没",
            ],
        )
    {
        return false;
    }
    let s = [
        "也就是说",
        "所以",
        "意思是",
        "也就是",
        "那就是",
        "可见",
        "说明",
        "等于",
        "因此",
    ]
    .iter()
    .find_map(|p| s.strip_prefix(p))
    .unwrap_or(s);
    for (pos, _) in s.char_indices() {
        let head = &s[..pos];
        if head.chars().count() < 2 {
            continue;
        }
        let tail = &s[pos..];
        for neg in ["没有", "并非", "并没", "不是", "没", "不"] {
            let stem = tail.strip_prefix(neg).unwrap_or(tail);
            if stem.chars().count() < 2 || stem.starts_with(['不', '没']) {
                continue;
            }
            let mut yes = false;
            let mut no = false;
            for t in quoted.iter().flat_map(|x| x.split(SEP)) {
                if t.ends_with(['吗', '么']) || !unambiguous(t) {
                    continue;
                }
                yes |= t == s;
                no |= if tail == stem {
                    t == format!("{head}{neg}{stem}")
                } else {
                    t == format!("{head}{stem}")
                };
            }
            if no && !yes {
                return true;
            }
        }
    }
    false
}
fn review(q: &str, rows: &[&str], answer: &str) -> Option<String> {
    if answer.len() > 4096 || rows.is_empty() || !eligible(q) {
        return None;
    }
    let ranges = quotes(answer)?;
    let question = flat(q);
    let response = flat(answer);
    let names = named(&question, rows);
    let binding = names.as_ref().map(|(c, label)| (*c, label.as_str()));
    // Keep the row-level authorization, disclosure and reporting guards.
    // A plural subject in a separate sentence is local to that sentence.
    // Never salvage a clause inside a role play, example or second-hand story.
    let mut records = Vec::new();
    for &r in rows.iter().take(32) {
        if r.len() > 1024 || !direct(r) || r.contains(['“', '”', '「', '」', '"', '『', '』', '\''])
        {
            continue;
        }
        if unambiguous(r) {
            records.push(flat(r));
        } else if unambiguous(
            &["我们", "你们", "咱们", "我俩"]
                .iter()
                .fold(r.to_owned(), |s, p| s.replace(p, "")),
        ) {
            records.extend(
                r.split_inclusive(['。', '！', '？', '!', '?', '；', ';', '\n'])
                    .filter(|s| unambiguous(s) && s.chars().count() >= 4)
                    .take(8)
                    .map(flat),
            );
        }
    }
    if records.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(answer.len());
    let quote_at = |span: &Range<usize>| -> Option<&str> {
        let q = &answer[span.clone()];
        let raw = &q[q.chars().next()?.len_utf8()..q.len() - q.chars().next_back()?.len_utf8()];
        let body = raw.trim().trim_end_matches(SEP);
        (body.chars().count() >= 4
            && body.len() <= 512
            && unambiguous(body)
            && !any(
                body,
                &["不知道", "没说", "没提", "没写", "说不准", "没有提到"],
            )
            && records.iter().any(|r| r.contains(&flat(body))))
        .then_some(body)
    };
    let mut verified = Vec::new();
    let only = if ranges.len() == 1 {
        quote_at(&ranges[0])
    } else {
        None
    };
    let mut cursor = 0;
    let mut removed = false;
    for scope in ranges.iter().map(Some).chain([None]) {
        let stop = scope.map_or(answer.len(), |x| x.start);
        let surface = &answer[cursor..stop];
        for part in surface.split_inclusive(SEP) {
            let plain = part.trim_end_matches(SEP).trim();
            let tail = part.ends_with(['?', '？']);
            if scope.is_some()
                && !tail
                && out.trim().is_empty()
                && !plain.is_empty()
                && part.ends_with(SEP)
                && plain.chars().count() <= 18
                && !any(
                    plain,
                    &["没问", "不是问", "但", "没说过", "问了", "只是", "应该"],
                )
                && let Some(t) = only
                && contradicts(plain, &question, &[t], &records, "")
            {
                continue;
            }
            if !tail
                && !out.trim().is_empty()
                && !plain.is_empty()
                && scope.is_none()
                && (contradicts(plain, &question, &verified, &records, &out)
                    || inverted(plain, &verified)
                    || unsupported_contrast(plain, &out, &question, &records))
            {
                removed = true;
                continue;
            }
            if removed && !plain.is_empty() {
                if !out.ends_with(SEP) {
                    out.push('。')
                }
                removed = false;
            }
            let mut p = part.to_string();
            if !tail && !plain.is_empty() && !part.ends_with(['说', '问']) {
                p = repair_name(part, binding);
                p = directed(&p, &records, &question)
                    .unwrap_or_else(|| align_part(&p, &records, &question, &response));
            }
            out.push_str(&p);
        }
        if let Some(span) = scope {
            let quote = &answer[span.clone()];
            if let Some(body) = quote_at(span) {
                verified.push(body)
            }
            out.push_str(quote);
            cursor = span.end;
        }
    }
    if removed {
        let keep = out
            .trim_end_matches(['，', ',', '；', ';', ' ', '\n', '、'])
            .len();
        out.truncate(keep);
        if !out.ends_with(SEP) {
            out.push('。')
        }
    }
    (out != answer && out.chars().any(char::is_alphanumeric) && out.len() <= 4096).then_some(out)
}
pub(crate) fn check_subject(q: &str, shown: &[Original], answer: &mut String) {
    let rows = shown
        .iter()
        .filter(|r| r.role == "用户" && !r.text.is_empty() && r.text.len() <= 1024)
        .take(32)
        .map(|r| r.text.as_str())
        .collect::<Vec<_>>();
    if let Some(s) = review(q, &rows, answer) {
        *answer = s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run(q: &str, texts: &[&str], answer: &str) -> String {
        review(q, texts, answer).unwrap_or_else(|| answer.to_string())
    }
    #[test]
    fn keep_quotes_and_change_only_the_explanation() {
        let q = "我上次说排练室的钥匙放在哪个抽屉？";
        for (open, close) in [
            ('“', '”'),
            ('「', '」'),
            ('『', '』'),
            ('\'', '\''),
            ('"', '"'),
        ] {
            for (a, b) in [('我', '你'), ('你', '我')] {
                let v = format!("排练室的钥匙在{a}的抽屉里");
                let reply = format!("你说{open}{v}{close}，就是在{a}的抽屉里。");
                let correct = format!("你说{open}{v}{close}，就是在{b}的抽屉里。");
                assert_eq!(run(q, &[&v], &reply), correct);
                assert_eq!(run(q, &[&v], &correct), correct);
            }
        }
    }
    #[test]
    fn anchored_declarative_and_different_events() {
        let q = "之前说谁校对总目录？";
        let t = "我校对总目录";
        assert_eq!(
            run(q, &[t], "你说“我校对总目录”，所以我校对总目录。"),
            "你说“我校对总目录”，所以你校对总目录。"
        );
        for answer in [
            "我校对附录。",
            "你说“我校对总目录”，这次我校对总目录。",
            "我也校对总目录。",
            "你校对总目录。",
        ] {
            assert_eq!(run(q, &[t], answer), answer);
        }
        assert_eq!(
            run(q, &[t, "你校对总目录"], "我校对总目录。"),
            "我校对总目录。"
        );
    }
    #[test]
    fn do_not_convert_a_question_into_an_assignment() {
        for s in [
            "你整理表格吗？",
            "他说你整理表格",
            "一起整理表格",
            "你能不能整理表格",
        ] {
            let a = "你上次让我整理表格。";
            assert_eq!(run("上次表格我让谁整理？", &[s], a), a);
        }
    }
    #[test]
    fn distinguish_request_recipient() {
        let q = "上次彩带到了该由谁整理？";
        for (a, b) in [('你', '我'), ('我', '你')] {
            let t = format!("彩带到了，让{a}先整理好");
            assert_eq!(
                run(q, &[&t], &format!("彩带到了，让{a}整理。")),
                format!("彩带到了，让{b}整理。")
            );
            assert_eq!(
                run(q, &[&t], &format!("彩带到了，让{b}整理。")),
                format!("彩带到了，让{b}整理。")
            );
        }
    }
    #[test]
    fn hearing_a_quote_does_not_change_the_speaker() {
        let a = "我负责物料，她负责接待";
        let q = "之前说谁负责物料？";
        assert_eq!(
            run(q, &[a], "“我负责物料，她负责接待”，所以我负责物料。"),
            "“我负责物料，她负责接待”，所以你负责物料。"
        );
        assert_eq!(
            run(q, &[a], "你说“我负责物料，她负责接待”。"),
            "你说“我负责物料，她负责接待”。"
        );
    }
    #[test]
    fn only_remove_a_directly_disproved_denial() {
        for (q, t, d) in [
            ("上次我说手册在哪儿领？", "在北站领手册", "没提在哪儿领"),
            ("我之前说开幕几点？", "开幕是九点", "没说几点"),
            ("舞台灯以前订了多少盏？", "订了十二个舞台灯", "没给出数量"),
            ("之前说课改期是什么原因？", "改期是因为大雨", "没交代原因"),
        ] {
            let keep = format!("你当时说“{t}”。");
            assert_eq!(run(q, &[t], &format!("你当时说“{t}”，{d}。")), keep);
            let unverified = format!("你当时说“{t}”，{d}。");
            assert_eq!(run(q, &["那天空气很好"], &unverified), unverified);
        }
    }
    #[test]
    fn confirmed_paraphrases_match_the_same_detail() {
        let q = "我上次问从哪儿找的场刊？";
        let t = "场刊你从星海馆找到的么";
        let good = "你问的是我有没有从星海馆找到场刊";
        assert_eq!(
            run(q, &[t], &format!("{good}，没有提到从哪儿找。")),
            format!("{good}。")
        );
        for answer in [
            "你问的是我有没有从石林馆找到场刊，没提从哪儿找。",
            "你说去星海馆找场刊，没提具体在哪儿找。",
            "你说“去星海馆找场刊”，没说从哪儿找。",
        ] {
            assert_eq!(run(q, &[t], answer), answer);
        }
        let q = "上次说开幕几点？";
        let t = "开幕是九点";
        for s in ["你说开幕是十九点，没说几点。", "你说开幕时间，没说几点。"]
        {
            assert_eq!(run(q, &[t], s), s);
        }
        assert_eq!(run(q, &[t], "开幕是九点，没说几点。"), "开幕是九点。");
    }
    #[test]
    fn preserve_scope_and_specificity() {
        let x = "包裹在松林镇";
        for m in [
            "你说“包裹在松林镇”，没说具体地址。",
            "你说“包裹在松林镇”，没说几点。",
            "你说“包裹在松林镇”，没说为什么。",
            "你说“包裹在松林镇，没提在哪。",
            "你说“包裹在松林镇”，有说在哪吗？",
        ] {
            assert_eq!(run("包裹上次在哪？", &[x], m), m);
        }
        let x = "资料在我的书柜里。";
        assert_eq!(
            run(
                "资料上次在哪？",
                &["资料在我的书柜里", "资料在你的书柜里"],
                x
            ),
            x
        );
        assert_eq!(run("资料上次在哪？", &["他说资料在我的书柜里"], x), x);
        assert_eq!(
            run(
                "资料上次在哪？",
                &["资料在我的书柜里"],
                "你说“我说‘资料在我的书柜里’”。"
            ),
            "你说“我说‘资料在我的书柜里’”。"
        );
    }
    #[test]
    fn evidence_can_reject_a_spurious_polarity() {
        let q = "以前你记得我说过广场开放吗？";
        assert_eq!(
            run(q, &["广场没有开放"], "你说“广场没有开放”，所以广场开放。"),
            "你说“广场没有开放”。"
        );
        assert_eq!(
            run(q, &["广场没有开放"], "你说“广场没有开放”，现在广场开放。"),
            "你说“广场没有开放”，现在广场开放。"
        );
    }
    #[test]
    fn category_is_not_the_opposite_of_its_member() {
        assert_eq!(
            run(
                "上次我带了哪种饮料？",
                &["我带了酸梅汤"],
                "你带的是酸梅汤，不是饮料。"
            ),
            "你带的是酸梅汤。"
        );
        assert_eq!(
            run(
                "上次我带了哪种饮料？",
                &["我带了酸梅汤，不是饮料"],
                "你带的是酸梅汤，不是饮料。"
            ),
            "你带的是酸梅汤，不是饮料。"
        );
    }
}

// A self-contained history question with a strong match does not need
// names from the unrelated preceding conversation. Leave continuations,
// comparisons, recent matches and weak evidence to the existing selector.
pub(crate) fn independent<'a>(
    q: &str,
    original: impl Iterator<Item = &'a str>,
    recent: impl Iterator<Item = &'a str>,
) -> bool {
    if q.chars().count() < 11
        || !eligible(q)
        || any(
            q,
            &[
                "刚才",
                "刚刚",
                "前面",
                "上面",
                "上一句",
                "上一条",
                "上个问题",
                "接着",
                "那个人",
                "它的",
                "他当时",
                "她当时",
                "对比",
                "分别",
                "几次",
                "第一次",
                "最后一次",
                "先后",
                "这些",
                "最近",
                "最早",
                "顺序",
                "之前那句",
                "上次那句",
                "这两",
                "说的那",
                "那条",
                "那件事",
            ],
        )
    {
        return false;
    }
    let query = flat(q);
    let Some(anchor) = original
        .filter(|t| t.len() <= 1024 && direct(t) && unambiguous(t))
        .map(flat)
        .find(|t| overlap(&query, t) >= 2)
    else {
        return false;
    };
    !recent
        .map(flat)
        .any(|s| overlap(&query, &s) > 0 || overlap(&anchor, &s) >= 2)
}

// Distinguish the two roles in a directed action. Match the relationship
// and predicate within ONE clause; do not use bare pronoun frequency.
struct Pair<'a> {
    agent: Option<(usize, char)>,
    to: (usize, char),
    rel: &'a str,
    verb: &'a str,
}
fn pair(part: &str) -> Option<Pair<'_>> {
    if !unambiguous(part)
        || any(
            part,
            &[
                "自己",
                "一起",
                "说的是谁",
                "怎么",
                "别人",
                "他们",
                "她们",
                "没帮",
                "没给",
                "不是",
                "互相",
                "没替",
                "我和你",
                "你和我",
                "是不是",
                "如果",
                "不让",
                "还是",
                "也能",
                "也要",
                "只是举例",
            ],
        )
    {
        return None;
    }
    let (i, r) = part
        .match_indices(['替', '帮', '为', '给', '向', '把', '将'])
        .find(|(i, r)| part[i + r.len()..].starts_with(['我', '你']))?;
    let to_at = i + r.len();
    let tail = &part[to_at..];
    let who = tail.chars().next()?;
    if !matches!(who, '我' | '你') {
        return None;
    }
    let tail = &tail[who.len_utf8()..];
    if tail.starts_with([
        '们', '的', '俩', '爸', '姐', '妈', '弟', '妹', '哥', '家', '自',
    ]) {
        return None;
    }
    let stem = tail.strip_prefix('去').unwrap_or(tail);
    let end = stem
        .find(|x: char| !x.is_alphanumeric() || "我你他她吗嘛呢了呀啊吧".contains(x))
        .unwrap_or(stem.len());
    let verb = &stem[..end];
    if verb.is_empty() {
        return None;
    }
    let leading = &part[..i];
    let agent = leading
        .char_indices()
        .rev()
        .find(|(_, x)| matches!(x, '我' | '你'))
        .filter(|(j, c)| {
            let middle = &leading[j + c.len_utf8()..];
            [
                "",
                "可以",
                "想",
                "正在",
                "准备",
                "先",
                "愿意",
                "会",
                "要",
                "想要",
                "希望",
                "说想",
                "得",
                "还得",
                "还要",
                "必须",
                "需要",
                "应该",
                "记得",
                "要记得",
                "打算",
                "来",
                "当时",
                "去",
                "能",
            ]
            .contains(&middle)
        });
    if agent.is_none()
        && ![
            "",
            "你说",
            "你当时说",
            "你说过",
            "你说可以",
            "可以",
            "应该",
            "你当时说可以",
            "你说要",
            "想",
            "让",
            "当时想",
            "当时说想",
            "说想",
            "得",
            "还得",
            "还要",
            "必须",
            "需要",
            "记得",
            "你当时想",
            "当时说要",
        ]
        .contains(&leading.trim())
    {
        return None;
    }
    Some(Pair {
        agent,
        to: (to_at, who),
        rel: r,
        verb,
    })
}
// Match colloquial short repetitions of an action (A, AA, A一A, ABAB).
// Require a common action and object or an independently anchored topic.
fn reduced(verb: &str) -> &str {
    let Some(c) = verb.chars().next() else {
        return verb;
    };
    if c.is_ascii() {
        return verb;
    }
    let tail = &verb[c.len_utf8()..];
    if tail.starts_with(c) {
        return tail;
    }
    if let Some(v) = tail.strip_prefix('一')
        && v.starts_with(c)
    {
        return v;
    }
    if let Some((i, _)) = verb.char_indices().nth(2)
        && verb[i..].starts_with(&verb[..i])
    {
        return &verb[i..];
    }
    verb
}
fn directed(part: &str, records: &[String], q: &str) -> Option<String> {
    let t = pair(part)?;
    let mut choice = None;
    for record in records {
        let topical = overlap(q, record) > 0;
        let mut previous = "";
        for (pos, c) in record
            .char_indices()
            .filter(|(_, c)| SEP.contains(c))
            .chain([(record.len(), '。')])
        {
            let head = &record[..pos];
            let line = head.rsplit(SEP).next().unwrap_or("");
            let last = previous;
            previous = if matches!(c, '，' | ',') { line } else { "" };
            let Some(source) = pair(line) else { continue };
            // An omitted subject can only carry across one comma when
            // both clauses share a modal verb, with a unique explicit actor.
            let inherited = || {
                let aux = ["还得", "还要", "得", "要", "需要", "必须", "应该", "记得"]
                    .into_iter()
                    .find(|k| line.starts_with(k))?;
                let a = last.chars().next()?;
                if !matches!(a, '你' | '我')
                    || last.matches(['你', '我']).count() != 1
                    || any(last, &["不", "没", "谁", "或", "别", "如果"])
                {
                    return None;
                }
                last[a.len_utf8()..]
                    .trim_start_matches('还')
                    .starts_with(aux.trim_start_matches('还'))
                    .then_some(a)
            };
            let Some(agent) = source.agent.map(|(_, c)| c).or_else(inherited) else {
                continue;
            };
            if source.rel != t.rel
                || source.to.1 == agent
                || line.ends_with(['吗', '么', '呢', '吧'])
            {
                continue;
            }
            let (left, right) = (reduced(source.verb), reduced(t.verb));
            // Content bigrams can all be function words in a short
            // question. A quoted relation, addressee and verb plus a
            // matching full action is independent evidence in that case.
            if !topical
                && !(left == right
                    && left.chars().count() >= 2
                    && left.chars().next().is_some_and(|v| {
                        q.contains(&format!("{}{}{}", source.rel, source.to.1, v))
                    }))
            {
                continue;
            }
            let m = left
                .chars()
                .zip(right.chars())
                .take_while(|(a, b)| a == b)
                .count();
            if m < 2 && !(m == 1 && left == right && overlap(q, record) >= 2) {
                continue;
            }
            if choice.is_some_and(|c| c != agent) {
                return None;
            }
            choice = Some(agent);
        }
    }
    let agent = choice?;
    // A compound edit cannot turn a valid pair into a reflexive action.
    let mut s = part.to_owned();
    if t.to.1 != agent {
        s.replace_range(t.to.0..t.to.0 + t.to.1.len_utf8(), &agent.to_string())
    }
    if let Some((i, c)) = t.agent
        && c == agent
    {
        s.replace_range(i..i + c.len_utf8(), &other(c).to_string())
    }
    Some(s)
}

#[cfg(test)]
mod independent_checks {
    use super::*;
    #[test]
    fn ignore_an_unrelated_previous_topic_only_with_own_anchor() {
        let q = "上次我说窗帘的花纹选了哪款？";
        let old = "窗帘的花纹选了蓝色波浪";
        assert!(independent(
            q,
            [old].into_iter(),
            ["薄荷茶想喝吗", "想喝呀"].into_iter()
        ));
        assert!(!independent(
            q,
            [old].into_iter(),
            ["当时的窗帘怎么样"].into_iter()
        ));
        assert!(!independent(
            "刚才说窗帘的花纹选了哪款？",
            [old].into_iter(),
            ["薄荷茶想喝吗"].into_iter()
        ));
        assert!(!independent(
            q,
            ["买了浅绿色餐垫"].into_iter(),
            ["薄荷茶想喝吗"].into_iter()
        ));
    }
    #[test]
    fn both_arguments_follow_the_original_speaker() {
        let q = "上次我说谁可以帮谁寄送样册？";
        for (a, b) in [('你', '我'), ('我', '你')] {
            let t = format!("{a}可以帮{b}寄送样册");
            let good = format!("你说{b}可以帮{a}寄送样册。");
            assert_eq!(
                review(q, &[&t], &format!("你说{t}。")).as_deref(),
                Some(good.as_str())
            );
            assert!(review(q, &[&t], &good).is_none());
            let conflict = format!("{b}可以帮{a}寄送样册");
            assert!(review(q, &[&t, &conflict], &format!("你说{t}。")).is_none());
            assert!(review(q, &[&t], &format!("你说{a}可以帮{b}制作样册。")).is_none());
        }
        assert_eq!(
            review(q, &["我可以帮你寄送样册"], "你说可以帮你寄送样册。").as_deref(),
            Some("你说可以帮我寄送样册。")
        );
    }
    #[test]
    fn normalize_colloquial_repetitions_in_both_directions() {
        for (before, after) in [
            ("擦擦架子", "擦架子"),
            ("洗一洗茶具", "洗茶具"),
            ("整理整理资料", "整理资料"),
            ("扫院子", "扫一扫院子"),
        ] {
            for (a, b) in [('你', '我'), ('我', '你')] {
                let text = format!("{a}可以帮{b}{before}");
                let q = format!("我上次说可以帮忙{before}，是谁去做？");
                let wrong = format!("是{b}去帮{b}{after}。");
                let good = format!("是{b}去帮{a}{after}。");
                assert_eq!(
                    review(&q, &[&text], &wrong).as_deref(),
                    Some(good.as_str()),
                    "{wrong}"
                );
                assert!(review(&q, &[&text], &good).is_none());
            }
        }
    }
    #[test]
    fn contradiction_before_quote_and_other_event() {
        let q = "上次我说接驳车在哪里上车？";
        let t = "在北湖站坐接驳车";
        let good = "原话是“在北湖站坐接驳车”。";
        assert_eq!(
            review(q, &[t], "你没提地点，原话是“在北湖站坐接驳车”。").as_deref(),
            Some(good)
        );
        for s in [
            "原话是“在北湖站坐接驳车”，没有说在哪儿下车。",
            "你没提地点，原话是“在芦溪站坐接驳车”。",
            "你没提具体地址，原话是“在北湖站坐接驳车”。",
        ] {
            assert!(review(q, &[t], s).is_none());
        }
    }
    #[test]
    fn plural_in_another_sentence_but_never_inside_a_report() {
        for (a, b) in [('我', '你'), ('你', '我')] {
            for (verb, object) in [("抬", "箱子"), ("借", "雨伞"), ("洗", "床单")] {
                let source = format!("我们明天出门。天气很不错，{a}可以帮{b}{verb}{verb}{object}");
                let q = format!("以前说{a}可以帮{b}{verb}{verb}，是谁去{verb}，{verb}什么？");
                let answer = format!("按你当时的原话，是{b}去帮{b}{verb}{object}。");
                let good = format!("按你当时的原话，是{b}去帮{a}{verb}{object}。");
                assert_eq!(
                    review(&q, &[&source], &answer).as_deref(),
                    Some(good.as_str())
                );
                assert!(review(&q, &[&source], &good).is_none());
                for p in ["她说", "举例", "扮演", "听说", "假如", "别人问"] {
                    assert!(review(&q, &[&format!("{p}{source}")], &answer).is_none());
                }
            }
        }
    }
    #[test]
    fn a_function_word_is_not_a_topic_but_an_exact_pair_still_counts() {
        for (a, b) in [('我', '你'), ('你', '我')] {
            for (v, noun) in [("说", "好话"), ("拿", "报告"), ("写", "总结")] {
                let t = format!("大家都同意。{a}会帮{b}{v}{v}{noun}");
                let q = format!("以前说{a}会帮{b}{v}{v}，谁去{v}？");
                let good = format!("是{b}去帮{a}{v}{noun}。");
                let wrong = format!("是{b}去帮{b}{v}{noun}。");
                assert_eq!(
                    review(&q, &[&t], &wrong).as_deref(),
                    Some(good.as_str()),
                    "{wrong}"
                );
                assert!(review("之前说谁去做？", &[&t], &wrong).is_none());
            }
        }
    }
    #[test]
    fn complementary_connectors_and_optional_particle() {
        let t = "星期一让你和编辑对稿";
        let q = "之前说星期一让谁去对稿？";
        assert_eq!(
            review(q, &[t], "你说让你跟编辑对稿。").as_deref(),
            Some("你说让我跟编辑对稿。")
        );
        assert!(review(q, &[t], "你说让你跟导演彩排。").is_none());
        assert_eq!(
            review(
                "以前我说问你看法还是发布结果？",
                &["我想问问你的看法"],
                "是问你看法。"
            )
            .as_deref(),
            Some("是问我看法。")
        );
    }
    #[test]
    fn omitted_subject_needs_the_same_directive() {
        let q = "之前说备份资料时要怎么做？";
        let t = "备份资料时你先看清楚。你还得记住，得替我装订";
        let a = "你还得替我装订。";
        assert_eq!(review(q, &[t], a).as_deref(), Some("我还得替你装订。"));
        for other in [
            "备份资料。得替我装订",
            "备份资料时你刚回来，得替我装订",
            "备份资料你和我都得记住，得替我装订",
        ] {
            assert!(review(q, &[other], a).is_none());
        }
    }
    #[test]
    fn perception_does_not_swap_the_observer() {
        let t = "我看到你有两本画册";
        let q = "之前我看到谁有两本画册？";
        assert_eq!(
            review(q, &[t], "你看到你有两本画册。").as_deref(),
            Some("你看到我有两本画册。")
        );
        assert!(review(q, &[t], "你看到我有两本画册。").is_none());
    }
    #[test]
    fn addressee_of_report_is_not_the_speaker_in_the_inner_clause() {
        for (a, b) in [('我', '你'), ('你', '我')] {
            for word in ["发现", "看到", "留意到"] {
                let t = format!("{a}{word}{b}有蓝色钢笔");
                let q = "之前有人发现了什么颜色的钢笔？";
                let ok = format!("{b}问{a}{word}有蓝色钢笔没有。");
                assert!(review(q, &[&t], &ok).is_none());
                let mistaken = format!("{b}问{a}{word}{b}有蓝色钢笔没有。");
                let good = format!("{b}问{a}{word}{a}有蓝色钢笔没有。");
                assert_eq!(review(q, &[&t], &mistaken).as_deref(), Some(good.as_str()));
            }
        }
    }
    #[test]
    fn qualified_side_names_are_not_third_parties() {
        let q = "我以前说谁负责设计组？";
        let t = "你负责设计组";
        let a = "你说你这边负责设计组。";
        assert_eq!(
            review(q, &[t], a).as_deref(),
            Some("你说我这边负责设计组。")
        );
        assert!(review(q, &[t], "你说我这边负责设计组。").is_none());
        assert!(review(q, &[t], "你说她那边负责设计组。").is_none());
    }
    #[test]
    fn explicitly_unspecified_source_and_narrower_subquestion() {
        let q = "我之前提到手工纸是从哪里订的？";
        let t = "手工纸是从东山店订的";
        let good = "你说“手工纸是从东山店订的”。";
        assert_eq!(
            review(q, &[t], "你说“手工纸是从东山店订的”，但没说从哪里订。").as_deref(),
            Some(good)
        );
        assert!(
            review(
                q,
                &[t],
                "你说“手工纸是从东山店订的”，但没说店里具体哪里领。"
            )
            .is_none()
        );
        assert!(review(q, &[t], "你说“手工纸是从东山店订的”，没提下一批从哪里订。").is_none());
    }
}
