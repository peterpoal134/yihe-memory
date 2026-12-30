//! Evidence resolution at read time. Never expands authority or mutates a source.
//! Parse the question separately from the evidence. Reorder only already admitted
//! messages. No model calls, additional data sources, or persisted projections.
use super::{Kind, kind};
use crate::admin::Original;

fn has(s: &str, words: &[&str]) -> bool {
    words.iter().any(|w| s.contains(w))
}
fn skip<'a>(mut s: &'a str, words: &[&str]) -> &'a str {
    for _ in 0..4 {
        let Some(next) = words.iter().find_map(|w| s.strip_prefix(w)) else {
            break;
        };
        s = next;
    }
    s
}
fn compact(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}
const INITIAL: &[&str] = &[
    "最开始",
    "一开始",
    "最初",
    "原本",
    "起初",
    "原先",
    "原定",
    "最早",
    "当初",
    "起先",
    "原来的",
    "原来",
    "初始",
    "第一版",
    "最早一版",
    "初版",
];
const PREVIOUS: &[&str] = &[
    "上一个版本",
    "上一次",
    "上个版本",
    "前一个版本",
    "上回",
    "上一版",
    "上一任",
    "前一次",
    "前一版",
    "上次",
    "前一任",
    "上版",
    "前一轮",
    "调整前",
    "更正前",
    "修改前",
    "变更前",
    "更新前",
    "改动前",
    "改版前",
    "改之前",
    "改前",
];
const CURRENT: &[&str] = &[
    "更正以后",
    "更正后",
    "调整后",
    "现在",
    "当前",
    "目前",
    "如今",
    "现行",
    "最新",
    "最终",
    "后来",
    "最后",
    "现有",
    "现任",
    "改后",
    "最近",
    "现阶段",
    "现时",
    "现下",
    "新一版",
    "现行版",
    "这次",
    "这版",
    "截至目前",
];
const REVISIONS: &[&str] = &[
    "更正为",
    "更正成",
    "修订为",
    "修改为",
    "更改为",
    "调整到",
    "调整为",
    "变更为",
    "改为了",
    "改成了",
    "改到了",
    "换成了",
    "变成了",
    "改回了",
    "改为",
    "改成",
    "改到",
    "改回",
    "改至",
    "换成",
    "换为",
    "换到",
    "调到",
    "转到",
    "调成",
    "调整成",
    "上调至",
    "下调至",
    "变成",
    "定为",
    "定在",
];
const INTRO: &[&str] = &[
    "请问一下",
    "请问",
    "我想知道",
    "帮我查一下",
    "帮我查查",
    "帮我看看",
    "查一下",
    "你还记得",
    "你记得",
    "还记得",
    "记得",
    "我说过",
    "那个",
    "这个",
    "关于",
];
const LINKERS: &[&str] = &[
    "应该是",
    "确定是",
    "确定为",
    "一共是",
    "一共有",
    "叫做",
    "定的是",
    "安排在",
    "设置为",
    "就是",
    "标为",
    "设为",
    "等于",
    "是",
    "为",
    "叫",
    "有",
    "在",
    "：",
    ":",
];
const ASK: &[&str] = &[
    "叫什么名字",
    "叫什么",
    "是多少",
    "有多少",
    "几位",
    "多少",
    "几条",
    "在哪里",
    "在哪儿",
    "在哪",
    "是什么",
    "什么",
    "哪位",
    "谁",
    "哪天",
    "几点",
    "哪个",
    "几号",
    "几时",
    "多长",
    "多久",
    "多高",
    "几元",
    "多大",
    "几人",
    "几名",
    "几份",
];
fn markers() -> impl Iterator<Item = &'static str> {
    INITIAL.iter().chain(PREVIOUS).chain(CURRENT).copied()
}
fn strip_time(s: &str) -> &str {
    for word in markers() {
        if let Some(rest) = s.strip_suffix(word) {
            let rest = rest.trim_end_matches('的');
            if rest.chars().count() >= 2 && !rest.ends_with(['《', '「', '“', '【']) {
                return rest;
            }
        }
    }
    s
}
/// A time adverb at a possessive boundary is not normally a component of
/// the owner. Quoted names retain both delimiters for the exact matching pass.
pub(crate) fn object(s: &str) -> &str {
    let s = s.trim_end_matches(['的', '是']);
    strip_time(s)
}
fn top_level(s: &str, at: usize) -> bool {
    let prefix = &s[..at];
    [
        ('《', '》'),
        ('“', '”'),
        ('「', '」'),
        ('【', '】'),
        ('『', '』'),
    ]
    .iter()
    .all(|(l, r)| prefix.matches(*l).count() == prefix.matches(*r).count())
}
fn first<'a>(s: &str, words: &'a [&str]) -> Option<(usize, &'a str)> {
    words
        .iter()
        .filter_map(|w| s.find(w).map(|i| (i, *w)))
        .min_by_key(|(i, w)| (*i, std::cmp::Reverse(w.len())))
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Point {
    Initial,
    Current,
    Previous,
    Default,
}
#[derive(Clone, Debug)]
struct Slot {
    as_of: Option<u32>,
    owner: String,
    field: String,
    point: Point,
    anchor: Option<String>,
    named: bool,
}
fn question(s: &str) -> &str {
    s.trim_end_matches([
        '?', '？', '!', '！', '。', '呀', '啊', '吗', '呢', '来', '着', '吧',
    ])
}
fn framed(s: &str) -> bool {
    !has(
        s,
        &[
            "原话",
            "原文",
            "是否说",
            "怎么说",
            "谁说",
            "提过",
            "说过吗",
            "有没有",
            "还是",
            "分别",
            "各是",
            "为什么",
            "原因",
            "如果",
            "假设",
            "建议",
            "要不要",
            "帮我改",
            "改一下",
            "哪个更",
            "和谁",
            "能否",
            "是不是",
        ],
    )
}
fn clean_subject(s: &str) -> &str {
    let s = skip(s, INTRO);
    s.trim_matches(['《', '》', '“', '”', '「', '」', '【', '】', '『', '』'])
}
fn statements(s: &str) -> impl Iterator<Item = &str> {
    s.split(['。', '！', '!', '；', ';', '\n', '，', ','])
        .map(str::trim)
        .filter(|s| !s.is_empty())
}
fn uncertain(s: &str) -> bool {
    s.ends_with(['?', '？'])
        || has(
            s,
            &[
                "可能",
                "没定",
                "没决定",
                "暂未",
                "未定",
                "不一定",
                "未确认",
                "我猜",
                "也许",
                "似乎",
                "好像",
                "假如",
                "如果",
                "打算",
                "准备",
                "建议",
                "计划要",
                "希望",
                "是否",
                "是不是",
                "听说",
                "据说",
                "假设",
                "想改",
                "考虑",
                "预计要",
                "算不算",
                "能不能",
                "不知道",
                "待定",
                "没说",
                "暂不清楚",
                "不清楚",
            ],
        )
}
#[derive(Clone, Debug)]
struct Value<'a> {
    row: &'a Original,
    value: String,
    changed: bool,
    dates: Dates,
}
impl Slot {
    fn parse(q: &str) -> Option<Self> {
        if q.len() > 512 || !framed(q) {
            return None;
        }
        let q = question(q);
        let mut as_of = None;
        let mut dated = String::new();
        let q = if let Some((pre, day, after)) = days(q).next()
            && !after.is_empty()
            && !after.starts_with("之前")
            && days(q).count() == 1
        {
            as_of = Some(day);
            dated.push_str(
                pre.trim_end_matches(['在', '到', '于', '，', ','])
                    .trim_end_matches("截至"),
            );
            dated.push_str(skip(after, &["当天", "那天", "时", "起", "，", ",", "的"]));
            dated.as_str()
        } else {
            q
        };
        let (ask, what) = ASK
            .iter()
            .filter_map(|w| q.match_indices(w).find(|(i, _)| top_level(q, *i)))
            .min_by_key(|(i, w)| (*i, std::cmp::Reverse(w.len())))?;
        if has(
            &q[ask + what.len()..],
            &[
                "，", ",", "和", "还有", "与", "以及", "、", "多少", "几个", "分别", "什么",
                "哪天", "哪里", "是谁",
            ],
        ) {
            return None;
        }
        if ask < 2 {
            return None;
        }
        let mut prefix = &q[..ask];
        let mut anchor = None;
        let mut point = Point::Default;
        if let Some((left, right)) = prefix
            .split_once("之前")
            .or_else(|| prefix.split_once("以前"))
            && let Some((i, verb)) = first(left, REVISIONS)
            && top_level(left, i)
        {
            let name = left[i + verb.len()..].trim_end_matches(['的', '那', '次']);
            if !name.is_empty() && name.chars().count() <= 32 {
                anchor = Some(name.to_owned());
            }
            point = Point::Previous;
            let head = left[..i].trim_end_matches(['在', '，', ',']);
            let right = right.trim_start_matches(['，', ',']);
            if !head.contains('的')
                && !right.trim_start_matches('的').is_empty()
                && !right.contains("之前")
                && !right.contains("以前")
            {
                let clean = skip(right, PREVIOUS).trim_start_matches('的');
                if !head.is_empty() && !clean.is_empty() && !clean.contains('的') {
                    let stitched = format!("{head}的{clean}{what}");
                    let mut slot = Self::parse(&stitched)?;
                    slot.anchor = anchor;
                    slot.point = Point::Previous;
                    return Some(slot);
                }
            }
            prefix = if head.chars().count() >= 2 {
                head
            } else {
                right
            };
        }
        let base = skip(prefix, INTRO).trim_end_matches(['的', '，', ',']);
        let mut stem = if REVISIONS.iter().any(|v| base.ends_with(v)) {
            base
        } else {
            base.trim_end_matches(['是', '有', '为', '的', '叫'])
        }
        .to_owned();
        for (words, p) in [
            (PREVIOUS, Point::Previous),
            (INITIAL, Point::Initial),
            (CURRENT, Point::Current),
        ] {
            if let Some((i, w)) = words
                .iter()
                .filter_map(|w| stem.match_indices(w).find(|(i, _)| top_level(&stem, *i)))
                .min_by_key(|(i, w)| (*i, std::cmp::Reverse(w.len())))
            {
                let after = &stem[i + w.len()..];
                if i == 0
                    && !after.starts_with('的')
                    && after.contains('的')
                    && !after.starts_with(['《', '“', '「'])
                {
                    // Retain this spelling for a primary match. Only permit the
                    // adverb interpretation if no exact subject is supported.
                    continue;
                }
                if point == Point::Default {
                    point = p
                }
                stem.replace_range(i..i + w.len(), "");
                break;
            }
        }
        let mut stem = stem
            .trim_start_matches(['的', '是', '为', '有'])
            .trim_end_matches('的');
        if let Some((i, v)) = first(stem, REVISIONS)
            && i + v.len() == stem.len()
        {
            stem = &stem[..i];
            if point == Point::Default {
                point = Point::Current
            }
        }
        let stem = stem.trim_end_matches(['的', '是', '叫']);
        let (o, f) = if let Some((o, f)) = stem.rsplit_once('的') {
            (o.trim_end_matches('的'), f)
        } else {
            let f = super::answer_field::attribute_suffix(stem)?;
            (stem.strip_suffix(f)?, f)
        };
        let owner = clean_subject(o);
        let field = f.trim_matches('的');
        if !(2..=32).contains(&owner.chars().count())
            || !(2..=10).contains(&field.chars().count())
            || owner.contains(['，', ',', '？', '?', '、'])
            || field.contains(['，', ','])
            || has(
                field,
                &[
                    "和", "与", "、", "给", "让", "要我", "想要", "喜欢", "说了", "应该", "还是",
                    "记得", "之前", "以后",
                ],
            )
        {
            return None;
        }
        let named = matches!(what, "叫什么名字" | "叫什么" | "谁" | "哪位")
            && !has(
                owner,
                &[
                    "推荐",
                    "喜欢",
                    "告诉",
                    "帮我",
                    "给我",
                    "送我",
                    "发我",
                    "交给",
                    "分享",
                    "那位",
                    "请问",
                    "问过",
                    "我给",
                    "我和",
                    "刚才",
                    "上次",
                    "有个",
                    "我认识",
                    "我想",
                    "的那个",
                ],
            )
            && triple(owner).is_none()
            && !has(
                field,
                &["关系", "名字", "称呼", "名称", "称谓", "朋友", "家人"],
            );
        Some(Self {
            as_of,
            owner: owner.into(),
            field: field.into(),
            point,
            anchor,
            named,
        })
    }
    fn accepts(&self, s: &str) -> bool {
        if !self.named {
            return true;
        }
        // Do not treat a mention of the same subject or the question itself as a name.
        statements(s).any(|c| {
            !uncertain(c)
                && c.contains(&self.field)
                && !has(
                    c,
                    &[
                        "叫什么",
                        "是谁",
                        "是哪位",
                        "名字未知",
                        "尚不清楚",
                        "没有写",
                        "还没选",
                        "未公布",
                    ],
                )
        })
    }
    fn project<'a>(&self, row: &'a Original) -> Option<Value<'a>> {
        if row.role != "用户"
            || row.text.len() > 2048
            || matches!(kind(row), Kind::Uncertain | Kind::Secondary)
            || row.text.trim_end().ends_with(['?', '？'])
        {
            return None;
        }
        let text = compact(&row.text);
        if matches!(
            speech(&text),
            Speech::Question | Speech::Conditional | Speech::Proposed
        ) {
            return None;
        }
        let dates = Dates::from(&text);
        if dates.ambiguous {
            return None;
        }
        let mut found = None;
        for c in statements(&text) {
            if unresolved(c)
                || has(
                    c,
                    &[
                        "不是",
                        "并非",
                        "并不",
                        "不再",
                        "不要",
                        "别改",
                        "取消",
                        "不同意",
                        "不等于",
                        "尚未",
                        "不算",
                        "不改",
                        "不确定",
                        "或者",
                        "还是",
                    ],
                )
            {
                continue;
            }
            let Some((before, after)) = c.split_once(&self.owner) else {
                continue;
            };
            if !before.is_empty()
                && date_at(before.trim_start_matches(['从', '自', '在'])).is_none()
                && !before.ends_with(['《', '“', '「', '【', '『'])
                && !has(
                    before,
                    &[
                        "更正", "变更", "确定", "最初", "现在", "当初", "原定", "目前", "原先",
                        "之前", "最终", "起初", "改口", "后来", "关于",
                    ],
                )
            {
                continue;
            }
            let tail = after.trim_start_matches(['》', '”', '」', '】', '』', '的']);
            let tail = markers()
                .find_map(|m| tail.strip_prefix(m))
                .unwrap_or(tail)
                .trim_start_matches('的');
            let Some(rest) = tail.strip_prefix(&self.field) else {
                continue;
            };
            let rest = skip(
                rest,
                &[
                    "已经", "现在", "之前", "原来", "后来", "最初", "目前", "最终", "原定", "原本",
                    "刚刚", "最后", "正式", "确认", "确定", "最新", "又", "再", "现", "暂时",
                ],
            );
            let change = REVISIONS.iter().find_map(|w| rest.strip_prefix(w));
            let Some(v) = change.or_else(|| LINKERS.iter().find_map(|w| rest.strip_prefix(w)))
            else {
                continue;
            };
            let v = v.trim_matches(['：', ':', ' ', '。', '了', '！', '!', '“', '”', '《', '》']);
            if v.is_empty()
                || v.chars().count() > 40
                || has(
                    v,
                    &[
                        "什么",
                        "多少",
                        "哪里",
                        "是谁",
                        "不详",
                        "不清楚",
                        "还没",
                        "不确定",
                        "尚未",
                        "不对",
                        "错了",
                        "不是",
                        "作废",
                        "待确认",
                    ],
                )
            {
                continue;
            }
            if found.is_some() {
                return None;
            }
            found = Some(Value {
                row,
                dates,
                value: v.to_owned(),
                changed: change.is_some() || kind(row) == Kind::Update,
            })
        }
        found
    }
    fn select<'a>(&self, rows: &[&'a Original]) -> Option<Value<'a>> {
        let mut values: Vec<_> = rows.iter().filter_map(|r| self.project(r)).collect();
        if values.is_empty() {
            return None;
        }
        values.sort_by_key(|v| (v.row.recorded_at_ms, v.row.archive_order));
        let first = values[0].row;
        let group = first.derivation_group();
        if values
            .iter()
            .any(|v| v.row.channel != first.channel || v.row.derivation_group() != group)
        {
            return None;
        }
        values.dedup_by_key(|v| v.row.id.as_str());
        let ranged = values
            .iter()
            .any(|v| v.dates.start.is_some() || v.dates.end.is_some());
        if ranged {
            if self.point != Point::Initial {
                let (lo, hi) = if let Some(day) = self.as_of {
                    (day, day)
                } else {
                    today()?
                };
                if values
                    .iter()
                    .any(|v| v.dates.allows(lo) != v.dates.allows(hi))
                {
                    return None;
                }
                if self.point == Point::Previous {
                    values.retain(|v| v.dates.start.is_none_or(|d| d <= lo));
                } else {
                    values.retain(|v| v.dates.allows(lo));
                }
            }
            if values.is_empty() {
                return None;
            }
            if values.iter().all(|v| v.dates.start.is_some()) {
                values.sort_by_key(|v| v.dates.start);
            } else if values.len() > 1 {
                return None;
            }
        } else if let Some(day) = self.as_of {
            values.retain(|v| v.dates.event == Some(day));
            if values.is_empty() {
                return None;
            }
        }
        let mut index = values.len() - 1;
        match self.point {
            Point::Initial => index = 0,
            Point::Previous => {
                if let Some(key) = &self.anchor {
                    index = values.iter().rposition(|v| v.value == *key)?;
                }
                let value = &values[index].value;
                index = (0..index).rev().find(|i| values[*i].value != *value)?;
            }
            Point::Current | Point::Default => {
                if !values[index].changed
                    && values[..index].iter().any(|v| {
                        v.value != values[index].value && v.dates.start == values[index].dates.start
                    })
                    && (index == 0 || values[index - 1].value != values[index].value)
                {
                    return None;
                }
            }
        }
        Some(values.swap_remove(index))
    }
}

// Two independently matched arguments plus an action are required. An isolated
// name, shared noun or speaker label must never be enough to reverse a relation.
const FRONT: &[&str] = &[
    "当时", "上次", "昨天", "今天", "那次", "之前", "最初", "曾经", "后来", "刚才", "原来", "曾",
    "又", "刚",
];
const CASES: &[&str] = &[
    "转交给",
    "交还给",
    "送给",
    "寄给",
    "交给",
    "发给",
    "递给",
    "借给",
    "还给",
    "给",
    "向",
    "对",
    "替",
    "帮",
    "为",
    "请",
    "让",
    "从",
    "被",
];
fn actor(s: &str) -> bool {
    !s.is_empty()
        && s.chars().count() <= 8
        && s.chars().all(|c| c.is_alphanumeric() || c == '·')
        && !has(
            s,
            &[
                "什么", "哪个", "谁", "还是", "和", "没有", "不是", "可能", "别", "不要", "已经",
                "需要", "打算", "从来", "吗", "怎么", "想要", "问过", "想让", "是否", "我们",
                "你们", "他们",
            ],
        )
}
#[derive(Clone, Debug)]
struct Relation {
    left: String,
    right: String,
    action: String,
    reverse: bool,
    case: String,
}
fn triple(s: &str) -> Option<(&str, &str, &str)> {
    let s = skip(skip(s, INTRO), FRONT);
    let (i, word) = first(s, CASES)?;
    let a = s[..i]
        .split(['把', '将'])
        .next()?
        .trim_end_matches(['曾', '刚', '又']);
    if !actor(a) {
        return None;
    }
    Some((a, word, &s[i + word.len()..]))
}
fn verb(s: &str) -> &str {
    s.split([
        '的', '了', '过', '哪', '谁', '啥', '什', '，', '。', '《', '“', '？', '?', '着',
    ])
    .next()
    .unwrap_or("")
}
impl Relation {
    fn parse(q: &str) -> Option<Self> {
        if q.contains("分别")
            || q.contains(['，', ',', '、'])
            || !framed(q)
            || q.len() > 320
            || !has(
                q,
                &[
                    "什么",
                    "哪个",
                    "哪本",
                    "哪部",
                    "哪份",
                    "哪张",
                    "哪条",
                    "哪件",
                    "哪把",
                    "哪种",
                    "哪一",
                    "哪封",
                    "哪首",
                    "啥",
                    "叫什么",
                    "哪块",
                    "哪套",
                    "哪门",
                ],
            )
        {
            return None;
        }
        let (a, case, tail) = triple(q)?;
        let tail = tail.strip_prefix('了').unwrap_or(tail);
        let head = verb(tail);
        // Split unknown names by comparing against candidate argument boundaries later.
        if head.is_empty() || head.chars().count() > 18 {
            return None;
        }
        let mut right = String::new();
        let mut action = String::new();
        if head.starts_with(['我', '你', '他', '她']) && !head.starts_with("我们") {
            let n = head.chars().next()?.len_utf8();
            right = head[..n].into();
            action = head[n..].into();
        }
        Some(Self {
            left: a.into(),
            right,
            action,
            reverse: matches!(case, "从" | "被"),
            case: case.into(),
        })
    }
    fn score(&self, q: &str, row: &Original) -> i8 {
        if row.role != "用户"
            || row.text.len() > 1200
            || matches!(kind(row), Kind::Secondary | Kind::Uncertain)
        {
            return 0;
        }
        let Some((_, _, tail)) = triple(q) else {
            return 0;
        };
        let tail = tail.strip_prefix('了').unwrap_or(tail);
        let qhead = verb(tail);
        let transfer = self.case.ends_with('给')
            && actor(qhead)
            && tail
                .strip_prefix(qhead)
                .is_some_and(|after| after.starts_with(['的', '哪', '什', '是', '啥', '？', '?']));
        let mut score = 0;
        for c in statements(&compact(&row.text)) {
            if unresolved(c)
                || has(
                    c,
                    &[
                        "没", "并非", "不是", "不曾", "未曾", "不让", "不许", "不帮", "不能",
                        "没能", "只想",
                    ],
                )
            {
                continue;
            }
            let Some((a, case, rest)) = triple(c) else {
                continue;
            };
            if transfer
                && case.ends_with('给')
                && (case == self.case || self.case == "给" || case == "给")
            {
                let dest = rest.strip_prefix('了').unwrap_or(rest);
                let same = a == self.left
                    && dest.strip_prefix(qhead).is_some_and(|s| {
                        s.is_empty() || s.starts_with(['的', '是', '了', '《', '“', '一'])
                    });
                let opposite = a == qhead
                    && dest.strip_prefix(&self.left).is_some_and(|s| {
                        s.is_empty() || s.starts_with(['的', '是', '了', '《', '“', '一'])
                    });
                if same != opposite {
                    let v = if same { 1 } else { -1 };
                    if score != 0 && score != v {
                        return 0;
                    }
                    score = v;
                    continue;
                }
            }
            let polarity = matches!(case, "从" | "被") != self.reverse;
            if self.case != case
                && !(matches!(case, "向" | "给" | "对")
                    && matches!(self.case.as_str(), "向" | "给" | "对"))
                && !polarity
            {
                continue;
            }
            let other = verb(rest);
            for (i, ch) in qhead.char_indices().take(8) {
                let n = i + ch.len_utf8();
                let b = &qhead[..n];
                let op = &qhead[n..];
                if (!self.right.is_empty() && (self.right != b || self.action != op))
                    || !actor(b)
                    || b == self.left
                    || op.is_empty()
                    || op.chars().count() > 6
                {
                    continue;
                }
                let matches = |who: &str| {
                    other
                        .strip_prefix(who)
                        .is_some_and(|s| s == op || (op.chars().count() >= 2 && s.starts_with(op)))
                };
                let same = a == self.left && matches(b);
                let flipped = a == b && matches(&self.left);
                if same == flipped {
                    continue;
                }
                let v = if same != polarity { 1 } else { -1 };
                if score != 0 && v != score {
                    return 0;
                }
                score = v;
            }
        }
        score
    }
}

pub(super) fn leading_adverb(s: &str) -> Option<&str> {
    markers()
        .find_map(|w| s.strip_prefix(w))
        .filter(|s| s.chars().count() >= 2)
}
pub(super) fn named_field(q: &str) -> Option<(String, String)> {
    Slot::parse(q)
        .filter(|s| s.named)
        .map(|s| (s.owner, s.field))
}
pub(super) fn supports_name(s: &str, field: &str) -> bool {
    !uncertain(s)
        && s.contains(field)
        && !has(
            s,
            &[
                "叫什么",
                "是谁",
                "是哪位",
                "名字未知",
                "尚不清楚",
                "没有写",
                "还没选",
                "未公布",
                "还没决定",
                "没选定",
                "没定",
                "未选",
                "没写",
                "不详",
            ],
        )
}
pub(crate) struct Frame {
    q: String,
    slot: Option<Slot>,
    rel: Option<Relation>,
}
impl Frame {
    pub(crate) fn new(q: &str) -> Self {
        let q = if q.len() <= 768 {
            compact(q)
        } else {
            String::new()
        };
        Self {
            slot: Slot::parse(&q),
            rel: Relation::parse(&q),
            q,
        }
    }
    pub(crate) fn permits(&self, text: &str) -> bool {
        self.slot.as_ref().is_none_or(|s| s.accepts(text))
    }

    fn choose<'a>(&self, rows: &[&'a Original]) -> Option<&'a Original> {
        if let Some(rel) = &self.rel {
            let mut direct = rows.iter().copied().filter(|r| rel.score(&self.q, r) > 0);
            if let Some(first) = direct.next()
                && direct.all(|r| r.id == first.id)
            {
                return Some(first);
            }
        }
        let slot = self.slot.as_ref()?;
        if let Some(v) = slot.select(rows) {
            return Some(v.row);
        }
        let rest = leading_adverb(&slot.owner)?;
        if rows
            .iter()
            .any(|r| r.text.len() <= 2048 && compact(&r.text).contains(&slot.owner))
        {
            return None;
        }
        let mut alt = slot.clone();
        alt.owner = rest.to_owned();
        if slot.point == Point::Default {
            let pre = slot.owner.strip_suffix(rest)?;
            alt.point = if INITIAL.contains(&pre) {
                Point::Initial
            } else if PREVIOUS.contains(&pre) {
                Point::Previous
            } else {
                Point::Current
            };
        }
        alt.select(rows).map(|v| v.row)
    }
    pub(crate) fn prioritize(&self, rows: &mut [&Original]) {
        if rows.len() < 2 {
            return;
        }
        if let Some(best) = self.choose(rows)
            && let Some(i) = rows.iter().position(|r| r.id == best.id)
        {
            rows[..=i].rotate_right(1);
        }
    }
    pub(crate) fn pin<'a>(&self, rows: impl Iterator<Item = &'a Original>) -> Option<Original> {
        if self.slot.is_none() && self.rel.is_none() || pair(&self.q).is_some() {
            return None;
        }
        let pool: Vec<_> = rows.collect();
        let r = self.choose(&pool)?;
        if r.text.len() > 460 || r.text.contains(['\n', '\r']) || !self.permits(&r.text) {
            return None;
        }
        Some(r.clone())
    }
}

// The journal already owns the original and its recorded timestamp. Project
// temporal facts from it on read, never backfill a missing event date with
// a message date. Full, comparable civil dates only. End is exclusive.
#[derive(Default, Debug, Clone, Copy)]
struct Dates {
    event: Option<u32>,
    start: Option<u32>,
    end: Option<u32>,
    ambiguous: bool,
}
fn date_at(text: &str) -> Option<(u32, &str)> {
    fn digits(t: &str, min: usize, max: usize) -> Option<(u32, &str)> {
        let n = t.bytes().take_while(u8::is_ascii_digit).count();
        if !(min..=max).contains(&n) {
            return None;
        }
        Some((t[..n].parse().ok()?, &t[n..]))
    }
    let (y, rest) = digits(text, 4, 4)?;
    let (sep, other) = match rest.chars().next()? {
        '年' => ('年', '月'),
        '-' => ('-', '-'),
        '/' => ('/', '/'),
        _ => return None,
    };
    let (m, rest) = digits(rest.strip_prefix(sep)?, 1, 2)?;
    let (d, rest) = digits(rest.strip_prefix(other)?, 1, 2)?;
    let rest = if sep == '年' {
        rest.strip_prefix(['日', '号'])?
    } else {
        rest
    };
    let max = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if y % 400 == 0 || y % 4 == 0 && y % 100 != 0 => 29,
        2 => 28,
        _ => return None,
    };
    (y > 0 && d > 0 && d <= max).then_some((y * 10000 + m * 100 + d, rest))
}
fn days(text: &str) -> impl Iterator<Item = (&str, u32, &str)> {
    text.char_indices().filter_map(|(i, c)| {
        if !c.is_ascii_digit()
            || text[..i].ends_with(|x: char| x.is_ascii_digit())
            || !top_level(text, i)
        {
            return None;
        }
        let (d, rest) = date_at(&text[i..])?;
        Some((&text[..i], d, rest))
    })
}
impl Dates {
    fn from(text: &str) -> Self {
        let mut out = Self::default();
        for (pre, d, rest) in days(text) {
            let target = if rest.starts_with("失效")
                || rest.starts_with("作废")
                || rest.starts_with("停用")
            {
                &mut out.end
            } else if pre.ends_with("截至") || pre.ends_with("有效至") || rest.starts_with("到期")
            {
                if out.end.replace(d + 1).is_some() {
                    out.ambiguous = true
                }
                continue;
            } else if [
                "生效",
                "起生效",
                "开始执行",
                "起执行",
                "开始生效",
                "起适用",
                "起算",
                "启用",
                "起，",
                "起,",
                "开始适用",
            ]
            .iter()
            .any(|w| rest.starts_with(w))
                || pre.ends_with("生效日为")
            {
                &mut out.start
            } else {
                &mut out.event
            };
            if target.replace(d).is_some_and(|old| old != d) {
                out.ambiguous = true
            }
        }
        if matches!((out.start,out.end),(Some(a),Some(b)) if b<=a) {
            out.ambiguous = true
        }
        out
    }
    fn allows(self, at: u32) -> bool {
        self.start.is_none_or(|d| d <= at) && self.end.is_none_or(|d| d > at)
    }
}
// Share the same civil-date parser with the relation index. The graph never
// treats an archive clock, a duration, or an unqualified event as a validity date.
pub(crate) fn relation_window(s: &str) -> Option<(Option<u32>, Option<u32>)> {
    fn following(d: u32) -> Option<u32> {
        let y = d / 10000;
        let m = d / 100 % 100;
        if date_at(&format!("{y:04}-{m:02}-{:02}", d % 100 + 1)).is_some() {
            Some(d + 1)
        } else if m < 12 {
            Some(y * 10000 + (m + 1) * 100 + 1)
        } else if y < 9999 {
            Some((y + 1) * 10000 + 101)
        } else {
            None
        }
    }
    let list: Vec<_> = days(s).collect();
    if list.len() == 2 && !uncertain(s) {
        let middle = list[0].2.strip_suffix(s.get(list[1].0.len()..)?)?;
        if matches!(middle.trim(), "至" | "到" | "—" | "~" | "～") {
            if list[0].1 > list[1].1 {
                return None;
            }
            return Some((Some(list[0].1), Some(following(list[1].1)?)));
        }
    }
    let mut dates = Dates::from(s);
    if let Some(end) = dates.end
        && list.iter().any(|(_, d, _)| d + 1 == end)
    {
        dates.end = Some(following(end - 1)?)
    }
    if dates.ambiguous || dates.event.is_some() || uncertain(s) {
        return None;
    }
    Some((dates.start, dates.end))
}
pub(crate) fn query_days(q: &str) -> Option<(u32, u32)> {
    let mut it = days(q);
    if let Some((_, day, _)) = it.next() {
        return it.next().is_none().then_some((day, day));
    }
    if q.as_bytes()
        .windows(5)
        .any(|w| w[..4].iter().all(u8::is_ascii_digit) && matches!(w[4], b'-' | b'/' | 0xe5))
    {
        return None;
    }
    today()
}
pub(super) fn measured_property(q: &str) -> Option<(String, String)> {
    let slot = Slot::parse(q)?;
    // A prior scalar in the query is a version anchor, not part of a key.
    if slot.named || !slot.field.chars().all(char::is_alphabetic) {
        return None;
    }
    // Reuse the same possessive boundary normalizer as the original family
    // of typed fields. Do not treat an adjacent temporal as part of the owner.
    Some((object(&slot.owner).to_owned(), slot.field))
}

fn today() -> Option<(u32, u32)> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs();
    // No local zone is part of this record. Decline a single-source decision
    // if any possible civil day would change the answer.
    let day = |t| date_at(&crate::memory_map::utc_day(t)).map(|(v, _)| v);
    Some((day(now.saturating_sub(12 * 3600))?, day(now + 14 * 3600)?))
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Speech {
    Question,
    Conditional,
    Proposed,
    Negative,
    Completed,
    Confirmed,
    Assertion,
}
fn speech(s: &str) -> Speech {
    if s.ends_with(['?', '？'])
        || has(
            s,
            &[
                "能不能",
                "有没有",
                "是不是",
                "是否",
                "要不要",
                "问一下",
                "问过能否",
            ],
        )
    {
        Speech::Question
    } else if has(
        s,
        &["如果", "假如", "只要", "一旦", "除非", "前提是", "倘若"],
    ) {
        Speech::Conditional
    } else if has(
        s,
        &[
            "尚未",
            "还没",
            "没做",
            "未做",
            "没完成",
            "并未",
            "没同意",
            "没答应",
            "没办",
            "未办",
            "没定",
            "没有完成",
            "暂未",
            "不曾",
            "未执行",
            "没有执行",
            "没发",
            "未交",
            "未寄",
            "没交",
            "没寄",
        ],
    ) {
        Speech::Negative
    } else if uncertain(s)
        || has(
            s,
            &[
                "考虑",
                "希望",
                "安排要",
                "计划",
                "提议",
                "先别",
                "待办",
                "答应要",
                "承诺要",
                "记得要",
                "可以试",
                "约好要",
                "会去",
                "将要",
                "还要",
                "想要",
                "拟于",
                "拟定",
            ],
        )
    {
        Speech::Proposed
    } else if completed(s) {
        Speech::Completed
    } else if has(
        s,
        &[
            "确认", "确定", "说定", "答应", "同意", "决定", "约定", "承诺",
        ],
    ) {
        Speech::Confirmed
    } else {
        Speech::Assertion
    }
}
fn unresolved(s: &str) -> bool {
    matches!(
        speech(s),
        Speech::Question | Speech::Conditional | Speech::Proposed | Speech::Negative
    )
}
// The exact numeric span and unit are deliberately kept together. A date,
// an identifier and a price are not interchangeable even in the same turn.
fn measurement(s: &str) -> Option<(&str, &str)> {
    let digit = |c: char| c.is_ascii_digit() || "零一二三四五六七八九十百千万亿两〇".contains(c);
    let pos = s.find(digit)?;
    let raw = &s[pos..];
    let n = raw
        .find(|c: char| !digit(c) && c != '.' && c != '点')
        .unwrap_or(raw.len());
    let unit = &raw[n..];
    let len = unit
        .char_indices()
        .take_while(|(_, c)| c.is_alphabetic() || "%％℃°".contains(*c))
        .take(5)
        .map(|(i, c)| i + c.len_utf8())
        .last()
        .unwrap_or(0);
    Some((&raw[..n], &unit[..len]))
}

// Resolve two coordinated fields against the same named subject. A single
// projected property is never sufficient to pin a two-part question.
pub(super) fn coordinated(q: &str) -> bool {
    pair(q).is_some()
}
fn pair(q: &str) -> Option<(Slot, Slot)> {
    let prefix = question(q);
    let (subject, rhs) = prefix.split_once('的')?;
    let (i, join) = first(rhs, &["以及", "还有", "和", "与", "、"])?;
    let (j, ask) = first(&rhs[i + join.len()..], ASK)?;
    let left = rhs[..i].trim_end_matches(['各', '是']);
    let right = rhs[i + join.len()..i + join.len() + j]
        .trim_end_matches("分别")
        .trim_end_matches("各自")
        .trim_end_matches(['是', '各', '都'])
        .trim_end_matches("分别");
    if left == right || has(left, ASK) || has(right, ASK) {
        return None;
    }
    let read = |field: &str| Slot::parse(&format!("{subject}的{field}{ask}"));
    Some((read(left)?, read(right)?))
}
fn has_conflict(slot: &Slot, rows: &[&Original]) -> bool {
    if slot.as_of.is_some() || matches!(slot.point, Point::Initial | Point::Previous) {
        return false;
    }
    let mut versions: Vec<_> = rows.iter().filter_map(|r| slot.project(r)).collect();
    versions.sort_by_key(|v| (v.row.recorded_at_ms, v.row.archive_order));
    versions.dedup_by_key(|v| v.row.id.as_str());
    if versions.len() < 2
        || versions
            .iter()
            .any(|v| v.dates.start.is_some() || v.dates.end.is_some())
    {
        return false;
    }
    let last = versions.last().unwrap();
    !last.changed
        && versions
            .last_chunk::<2>()
            .is_some_and(|[a, b]| a.value != b.value)
        && versions.iter().all(|v| {
            v.row.channel == last.row.channel
                && v.row.derivation_group() == last.row.derivation_group()
        })
}
fn changed_unit(value: &str, answer: &str) -> bool {
    let Some((num, u)) = measurement(value) else {
        return false;
    };
    let Some((n, v)) = measurement(answer) else {
        return false;
    };
    // Unit substitution is actionable only if the number itself was kept.
    let known = [
        "千克",
        "公斤",
        "克",
        "毫米",
        "厘米",
        "公里",
        "米",
        "平方厘米",
        "平方米",
        "毫升",
        "升",
        "分钟",
        "小时",
        "毫秒",
        "秒",
        "元",
        "万元",
        "千瓦",
        "瓦",
        "度",
        "度电",
        "伏",
        "安",
        "件",
        "条",
        "份",
        "台",
        "张",
        "个",
        "人",
        "位",
        "套",
        "箱",
        "页",
        "本",
        "只",
        "%",
        "％",
    ];
    let other = known
        .iter()
        .find(|unit| v.starts_with(**unit))
        .copied()
        .unwrap_or("");
    known.contains(&u)
        && !other.is_empty()
        && n == num
        && u != other
        && !matches!(
            (u, other),
            ("千克", "公斤")
                | ("公斤", "千克")
                | ("人", "位")
                | ("位", "人")
                | ("%", "％")
                | ("％", "%")
        )
}
fn embellishment(t: &str, raw: &str) -> bool {
    [
        &[
            "更好",
            "更适合",
            "更喜欢",
            "更便宜",
            "更贵",
            "更快",
            "更慢",
            "更方便",
            "相比",
            "比之前",
            "比原来",
            "比以前",
            "比上次",
            "要好得多",
        ][..],
        &[
            "高兴", "开心", "难过", "害怕", "担心", "失望", "不安", "紧张", "兴奋", "伤心", "满意",
            "焦虑", "生气", "激动", "感动",
        ][..],
    ]
    .iter()
    .any(|terms| has(t, terms) && !has(raw, terms))
}
fn result_question(q: &str) -> bool {
    has(
        q,
        &[
            "了吗",
            "了么",
            "过吗",
            "了没",
            "做完",
            "是否",
            "确定",
            "有没有",
            "完成",
            "结果",
            "兑现",
            "进度",
            "办好",
            "成功",
            "了嘛",
            "确认过",
            "成了吗",
        ],
    )
}
fn completion_claim(s: &str) -> bool {
    completed(s)
        || has(
            s,
            &[
                "已办",
                "已发",
                "已交",
                "已寄",
                "已付",
                "已签",
                "已送",
                "已转",
                "已到",
                "已处理",
                "办妥",
                "发了",
                "做了",
                "交了",
                "寄了",
                "签了",
                "交付过",
                "弄完了",
                "做过了",
                "做完啦",
                "办成了",
                "安排好了",
                "发出去了",
                "确认完成",
                "确实做过",
                "确实办过",
            ],
        )
}
fn denies(s: &str) -> bool {
    uncertain_response(s)
        || has(
            s,
            &[
                "没有",
                "没法",
                "未",
                "不能",
                "不代表",
                "不等于",
                "没说",
                "无法",
                "还没",
                "不一定",
                "并非",
                "是不是",
                "是否",
                "没做",
                "没有证据",
                "说过要",
                "问过",
                "问的是",
                "说的是",
                "答应了要",
                "答应了会",
                "计划",
                "打算",
                "如果",
                "？",
                "?",
                "不算",
                "看不出",
                "没看到",
                "没查",
                "没办法",
                "暂时没",
                "没找到",
                "不清楚",
                "只能确认",
                "只提到",
                "只说了",
                "只是",
                "不能说",
                "没证据",
                "只提过",
            ],
        )
}
fn ungrounded_storage_claim(answer: &str) -> bool {
    has(
        answer,
        &[
            "没留存",
            "没有留存",
            "没保存",
            "已经删除",
            "没记下来",
            "从来没说",
            "从没说过",
            "没有留下记录",
            "没有保存",
            "从没提过",
            "从未提过",
            "从来没提",
            "从未说过",
            "没有记录过",
            "没有存过",
            "未曾提过",
            "从未告诉",
        ],
    )
}

// A predecessor is a relationship between evidence rows, never a property
// of one sentence. Keep every row used for the decision in the post-inference
// authorization check. Never expand a projected source or consult a new scope.
pub(crate) struct Sequence {
    pub(crate) target: Original,
    pub(crate) sources: Vec<Original>,
    pub(crate) note: Option<String>,
    pub(crate) literal: Option<String>,
}

// Decide evidential sufficiency BEFORE a single quotation or language model
// can discard a contradictory premise. The source list stays attached so that
// the normal final access check covers every basis for the decision.
fn evidence_limit(view: &Frame, pool: &[&Original]) -> Option<Sequence> {
    let mut unique = Vec::new();
    for &row in pool {
        if row.role == "用户" && !unique.iter().any(|r: &&Original| r.id == row.id) {
            unique.push(row)
        }
    }
    let same_origin = |rows: &[&Original]| {
        rows.first().is_some_and(|first| {
            rows.iter().all(|r| {
                r.channel == first.channel
                    && r.derivation_group() == first.derivation_group()
                    && r.text.len() <= 420
                    && !r.text.contains(['\n', '\r'])
            })
        })
    };
    let reject = |rows: Vec<&Original>, why: &str| {
        let first = rows.first()?;
        if rows.len() > 6 || !same_origin(&rows) {
            return None;
        }
        Some(Sequence {
            target: (**first).clone(),
            sources: rows.into_iter().cloned().collect(),
            note: Some("这些原话只支持有限的结论，不要代替用户选择、执行或确认结果。".to_owned()),
            literal: Some(why.to_owned()),
        })
    };
    if let Some(slot) = &view.slot
        && has_conflict(slot, &unique)
    {
        let mut matches: Vec<_> = unique
            .iter()
            .copied()
            .filter(|r| slot.project(r).is_some())
            .collect();
        matches.sort_by_key(|r| (r.recorded_at_ms, r.archive_order));
        return reject(matches, "我查到的说法不一致，还不能确定哪一个有效。");
    }
    let q = &view.q;
    if !result_question(q)
        || q.len() > 240
        || !has(
            q,
            &[
                "了没",
                "了吗",
                "了么",
                "了嘛",
                "有没有",
                "是否",
                "过吗",
                "做完",
                "完成",
                "兑现",
                "办好",
                "执行",
                "进度",
            ],
        )
        || has(
            q,
            &[
                "原话",
                "提过",
                "问过",
                "说过",
                "考虑过",
                "答应过",
                "想过",
                "记不记得",
                "说了",
                "打算",
                "准备",
                "计划",
                "想要",
                "答应",
                "记得吗",
                "同意",
                "意愿",
                "建议",
                "约好",
                "承诺",
                "有没有提",
                "决定",
                "确定吗",
                "当时",
                "为什么",
                "应该",
                "怎么办",
                "分别",
                "还有",
                "一起",
                "帮我查",
                "替我",
                "帮我做",
                "要不要",
                "你能",
                "可以吗",
                "有没有说",
                "资格",
                "时间",
                "几个",
                "哪里",
                "还是",
                "有没有空",
                "有没有人",
            ],
        )
    {
        return None;
    }
    // A result question must share a substantive phrase with every proposed
    // source. Never decide from a generic auxiliary, an unrelated recent turn,
    // an assistant guess, a mixed result/plan, or an isolated negation.
    if unique.is_empty() || unique.len() > 4 {
        return None;
    }
    let mut pending_only = false;
    for r in &unique {
        let t = compact(&r.text);
        if t.len() > 420
            || r.text.contains(['\n', '\r'])
            || t.contains(['“', '”', '「', '」', '"'])
            || kind(r) == Kind::Secondary
        {
            return None;
        }
        let modality = speech(&t);
        let commitment = has(&t, &["我答应", "承诺", "约好", "约定", "说好要"]);
        if !(unresolved(&t) || commitment)
            || modality == Speech::Proposed
                && !has(
                    &t,
                    &[
                        "提议", "建议", "打算", "考虑", "想要", "希望", "计划", "准备", "拟于",
                        "拟定", "约好", "承诺", "答应", "要去",
                    ],
                )
            || modality == Speech::Question
                && !has(
                    &t,
                    &[
                        "能不能",
                        "是否要",
                        "打算",
                        "问过",
                        "想要",
                        "要不要",
                        "考虑",
                        "有没有必要",
                    ],
                )
            || (modality == Speech::Negative
                && !has(
                    &t,
                    &[
                        "问过",
                        "能不能",
                        "打算",
                        "考虑",
                        "计划",
                        "还没去",
                        "还没做",
                        "还没寄",
                        "还没办",
                        "还没交",
                        "还没发",
                        "尚未完成",
                        "没有完成",
                        "未执行",
                    ],
                ))
            || has(
                &t,
                &[
                    "后来",
                    "已经",
                    "终于",
                    "最终",
                    "不过现在",
                    "但现在",
                    "完成了",
                    "办好了",
                    "做好了",
                    "结果是",
                    "已完成",
                    "已发",
                    "办妥",
                    "交付成功",
                    "收到了",
                    "搞定",
                    "取消了",
                    "不做了",
                    "放弃了",
                    "改主意",
                    "成功了",
                ],
            )
        {
            return None;
        }
        if statements(&t).count() > 1
            && !statements(&t)
                .all(|s| unresolved(s) || ["我就", "就", "再"].iter().any(|p| s.starts_with(*p)))
        {
            return None;
        }
        let overlap = q
            .split([
                '我', '你', '他', '她', '了', '呢', '吗', '？', '?', '，', ',', '的', '把', '将',
                '有', '没', '是', '否', '去', '过', '已', '经', '在', '还', '都', '请',
            ])
            .any(|s| {
                s.chars().count() >= 2
                    && t.contains(s)
                    && !has(
                        s,
                        &[
                            "今天", "明天", "昨天", "时候", "现在", "完成", "确认", "处理", "事情",
                            "这个", "那个", "之前", "刚才", "结果",
                        ],
                    )
            });
        let opening = q
            .split(['已', '还', '是', '有', '没', '，', ','])
            .next()
            .unwrap_or("")
            .trim_start_matches(['我', '把', '你']);
        if !overlap && !(opening.chars().count() >= 2 && t.contains(opening)) {
            return None;
        }
        pending_only |= modality == Speech::Negative
            && has(
                &t,
                &[
                    "还没去",
                    "还没做",
                    "还没寄",
                    "还没办",
                    "还没交",
                    "还没发",
                    "尚未完成",
                    "没有完成",
                    "未执行",
                ],
            );
    }
    reject(
        unique,
        if pending_only {
            "原话说的是当时还没办完。之后有没有办完，我这次没查到确认。"
        } else {
            "原话里没有确认执行结果，我还不能确定后来有没有办完。"
        },
    )
}

impl Frame {
    pub(crate) fn sequence<'a>(
        &self,
        rows: impl Iterator<Item = &'a Original>,
    ) -> Option<Sequence> {
        if self.slot.is_none() && self.rel.is_none() && !result_question(&self.q) {
            return None;
        }
        let pool: Vec<_> = rows.collect();
        if let Some(guard) = evidence_limit(self, &pool) {
            return Some(guard);
        }
        let target = self.pin(pool.iter().copied())?;
        let mut result = Sequence {
            sources: vec![target.clone()],
            target,
            note: None,
            literal: None,
        };
        let Some(slot) = &self.slot else {
            return Some(result);
        };
        let Some(value) = slot.select(&pool) else {
            return Some(result);
        };
        if value.row.id != result.target.id {
            return None;
        }
        let mut chain: Vec<_> = pool.iter().filter_map(|r| slot.project(r)).collect();
        chain.sort_by_key(|v| (v.row.recorded_at_ms, v.row.archive_order));
        chain.dedup_by_key(|v| v.row.id.as_str());
        if chain.len() > 6
            || chain
                .iter()
                .any(|v| v.row.text.len() > 370 || v.row.text.contains(['\r', '\n']))
        {
            return None;
        }
        if chain.len() < 2 {
            return Some(result);
        }
        let index = chain.iter().position(|v| v.row.id == result.target.id)?;
        let relation = if slot.as_of.is_some() {
            "适用所问日期"
        } else {
            match slot.point {
                Point::Initial => "最早有据的版本",
                Point::Previous => "所问变更之前最后一个不同的值",
                Point::Default | Point::Current => "最新有效的版本",
            }
        };
        result.note = Some(format!(
            "这些是同一对象的历次原话，按记录顺序排列。已核对到第{}条是{}。按这一条回答所问字段，其余只帮助核对先后和条件。无需说明条目序号。",
            index + 1,
            relation
        ));
        result.sources = chain.iter().map(|v| v.row.clone()).collect();
        // Exact, self-contained quantities can be copied without a generation.
        // Never expose a new field: the entire literal must exist verbatim in
        // the already projected sentence, in the same unit, without qualifiers.
        fn numeric(s: &str) -> Option<(&str, &str)> {
            measurement(s).filter(|(n, u)| {
                [
                    "毫米",
                    "厘米",
                    "分米",
                    "米",
                    "千米",
                    "公里",
                    "克",
                    "千克",
                    "公斤",
                    "吨",
                    "毫升",
                    "升",
                    "平方米",
                    "平方厘米",
                    "立方米",
                    "瓦",
                    "千瓦",
                    "伏",
                    "安",
                    "度电",
                    "度",
                    "元",
                    "万元",
                    "元钱",
                    "美元",
                    "秒",
                    "毫秒",
                    "分钟",
                    "小时",
                    "天",
                    "周",
                    "个月",
                    "岁",
                    "人",
                    "位",
                    "名",
                    "个",
                    "只",
                    "盒",
                    "包",
                    "条",
                    "台",
                    "套",
                    "件",
                    "页",
                    "张",
                    "册",
                    "本",
                    "箱",
                    "份",
                    "枚",
                    "瓶",
                    "次",
                    "组",
                    "辆",
                    "桶",
                    "批",
                    "盏",
                    "根",
                    "支",
                    "颗",
                    "张票",
                    "对",
                    "块",
                    "层",
                    "座",
                    "户",
                    "种",
                    "门",
                    "项",
                    "节",
                    "%",
                    "％",
                    "℃",
                ]
                .contains(u)
                    && n.len() + u.len() == s.len()
                    && u.chars().count() <= 4
                    && n.chars().count() <= 8
                    && !has(
                        u,
                        &[
                            "左右", "以上", "以下", "以内", "之外", "大约", "上下", "起", "到",
                            "至", "前", "后", "多", "少", "余", "超过", "不等", "暂定",
                        ],
                    )
            })
        }
        let simple = question(&self.q);
        if simple.ends_with("多少")
            && !self.q.contains(['，', ',', '；', ';', '、', '/', '\n'])
            && !has(
                simple,
                &[
                    "换算", "估算", "合计", "总共", "顺便", "还是", "还有", "和", "分别", "只说",
                    "解释", "差额", "相差", "列出",
                ],
            )
            && let Some((_, unit)) = numeric(&value.value)
            && chain.iter().all(|v| {
                numeric(&v.value).is_some_and(|(_, u)| u == unit)
                    && v.row.text.contains(&v.value)
                    && statements(&v.row.text).count() == 1
                    && !has(
                        &v.row.text,
                        &[
                            "按每",
                            "仅限",
                            "预计",
                            "至少",
                            "至多",
                            "不含",
                            "约为",
                            "大约",
                            "暂时",
                            "暂定",
                            "先按",
                            "最多",
                            "不超过",
                            "最低",
                            "需要",
                            "可能",
                            "保密",
                            "别告诉",
                            "不要说",
                            "不要记",
                            "勿记",
                            "暂按",
                            "初步",
                        ],
                    )
            })
            && !has(
                &slot.field,
                &[
                    "编号",
                    "证",
                    "手机",
                    "账号",
                    "电话",
                    "密码",
                    "口令",
                    "地址",
                    "密钥",
                    "号码",
                    "验证码",
                    "卡号",
                    "邮编",
                    "工号",
                    "邮箱",
                ],
            )
        {
            result.literal = Some(format!("{}。", value.value))
        }
        Some(result)
    }
}

fn partial_claim(s: &str) -> bool {
    has(
        s,
        &[
            "估计",
            "大约",
            "差不多",
            "左右",
            "大概",
            "估算",
            "大致",
            "粗略",
            "可能",
            "约莫",
            "上下",
        ],
    )
}
fn uncertain_response(s: &str) -> bool {
    has(
        s,
        &[
            "不能确认",
            "没法确认",
            "不确定",
            "暂时没",
            "没有找到",
            "没找到",
            "不清楚",
            "不知道",
            "没法判断",
            "无法确认",
            "不足以",
            "不能确定",
            "看不出",
            "没查到",
            "没提到",
        ],
    )
}
fn completed(s: &str) -> bool {
    has(
        s,
        &[
            "已经",
            "已完成",
            "做完了",
            "办好了",
            "确认了",
            "定下来了",
            "执行了",
            "交付了",
            "成功了",
            "搞定了",
            "完成了",
            "同意了",
            "答应了",
        ],
    )
}
fn precise_addition(s: &str) -> bool {
    has(
        s,
        &[
            "没数过",
            "没统计",
            "没有统计",
            "没精确",
            "没仔细数",
            "没有数过",
            "没具体",
            "没有具体",
            "从没统计",
            "没有精确",
            "精确到",
            "准确地说",
            "精确数字是",
        ],
    )
}
fn cause(s: &str) -> bool {
    has(
        s,
        &[
            "因为",
            "由于",
            "所以",
            "出于",
            "导致",
            "原因是",
            "为了",
            "是怕",
            "担心",
            "肯定是",
            "一定是",
        ],
    )
}
fn unsupported_tail(q: &str, raw: &str, answer: &str) -> Option<String> {
    if !has(q, ASK) && !result_question(q) {
        return None;
    }
    if answer.len() > 4096
        || answer.contains(['「', '“', '”', '"', '《', '》', '\n'])
        || has(
            q,
            &["为什么", "原因", "怎么回事", "原文", "原话", "为何", "理由"],
        )
    {
        return None;
    }
    for (i, sep) in answer
        .char_indices()
        .filter(|(_, c)| "。；，,！!".contains(*c))
    {
        let head = answer[..i].trim();
        let tail = answer[i + sep.len_utf8()..].trim();
        if head.chars().count() < 2 || tail.is_empty() || uncertain_response(head) {
            continue;
        }
        let unsupported = (partial_claim(raw) && precise_addition(tail) && !precise_addition(raw))
            || embellishment(tail, raw)
            || (cause(tail)
                && !cause(raw)
                && !raw.contains(tail.trim_end_matches(['。', '!', '！'])));
        if !unsupported {
            continue;
        }
        if head.contains(['？', '?'])
            || has(
                head,
                &[
                    "如果",
                    "虽然",
                    "但是",
                    "除了",
                    "除非",
                    "可能是因为",
                    "不是",
                    "没有",
                    "还没",
                    "至少要",
                    "也许会",
                ],
            )
        {
            continue;
        }
        let anchored = head
            .split(|c: char| !c.is_alphanumeric())
            .any(|part| part.chars().count() >= 2 && raw.contains(part))
            || head
                .split(|c: char| !c.is_ascii_digit())
                .any(|n| !n.is_empty() && raw.contains(n));
        if anchored {
            return Some(format!("{head}。"));
        }
    }
    None
}
/// Only evaluate evidence in the final authorized view. Never fetch extra
/// originals in this pass. A failed check can only shorten or abstain.
pub(crate) fn verify(q: &str, shown: &[Original], answer: &mut String) {
    if answer.is_empty()
        || q.len() > 768
        || answer.len() > 4096
        || q.contains("原话")
        || q.contains("逐字")
    {
        return;
    }
    let view = Frame::new(q);
    if view.q.is_empty()
        || shown.len() > 64
        || !framed(&view.q) && !result_question(q) && !q.contains("分别")
    {
        return;
    }
    let source: Vec<_> = shown
        .iter()
        .filter(|r| r.role == "用户" && r.text.len() <= 2048)
        .collect();
    if !source.is_empty()
        && let Some(decision) = evidence_limit(&view, &source)
        && let Some(s) = decision.literal
    {
        *answer = s;
        return;
    }
    if source.len() < 2
        && ungrounded_storage_claim(answer)
        && !source.iter().any(|r| ungrounded_storage_claim(&r.text))
        && has(q, ASK)
    {
        *answer = "我这次没查到足够的原话，不能确认这个细节。".into();
        return;
    }
    if source.is_empty() || source.len() != shown.iter().filter(|r| r.role == "用户").count() {
        return;
    }
    if let Some((a, b)) = pair(&view.q) {
        let (x, y) = (a.select(&source), b.select(&source));
        if let (Some(v), missing) = match (x, y) {
            (Some(v), None) => (Some(v), &b),
            (None, Some(v)) => (Some(v), &a),
            _ => return,
        } && !source.iter().any(|r| r.text.contains(&missing.field))
            && !denies(answer)
            && compact(answer).contains(&v.value)
            && v.value.chars().count() >= 2
        {
            let original = answer.clone();
            for clause in statements(&original) {
                if compact(clause).contains(&v.value)
                    && !clause.contains(&missing.field)
                    && !clause.contains(['“', '”', '"', '《', '》', '？', '?'])
                    && !has(
                        clause,
                        &[
                            "和", "以及", "分别", "与", "、", "不是", "没有", "如果", "可能",
                            "或者",
                        ],
                    )
                    && !cause(clause)
                    && !embellishment(clause, &v.row.text)
                    && clause.len() < 160
                {
                    *answer = format!("{clause}。另一项我还没查到能核对的原话。");
                    break;
                }
            }
        }
        return;
    }
    if let Some(slot) = &view.slot {
        if let Some(sequence) = view.sequence(source.iter().copied())
            && let Some(exact) = sequence.literal
            && sequence.sources.len() >= 2
            && !q.contains("原话")
        {
            *answer = exact;
            return;
        }
        if has_conflict(slot, &source)
            && !has(
                answer,
                &[
                    "冲突",
                    "矛盾",
                    "不同",
                    "两种",
                    "不一致",
                    "有出入",
                    "不确定",
                    "不能确认",
                ],
            )
        {
            *answer = "我查到的说法不一致，还不能确定哪一个有效。".into();
            return;
        }
        if source
            .iter()
            .filter_map(|r| slot.project(r))
            .any(|v| v.dates.start.is_some() || v.dates.end.is_some() || slot.as_of.is_some())
            && slot.select(&source).is_none()
            && !denies(answer)
        {
            *answer = "现有记录不足以确认那个时间有效的说法。".into();
            return;
        }
    }
    if result_question(q)
        && !denies(answer)
        && completion_claim(answer)
        && source
            .iter()
            .all(|r| unresolved(&r.text) || matches!(speech(&r.text), Speech::Confirmed))
    {
        *answer = "现有记录不足以确认这件事已经办完。".into();
        return;
    }
    let one = source[0];
    if one.text.len() > 460 || source.iter().any(|r| r.id != one.id) {
        return;
    }
    let raw = one.text.as_str();
    if has(
        answer,
        &[
            "没留存",
            "没有留存",
            "没保存",
            "已经删除",
            "没记下来",
            "从来没说",
            "从没说过",
            "没有留下记录",
            "没有保存",
        ],
    ) && !has(raw, &["没留存", "没保存", "删除", "没记下来", "没说过"])
    {
        *answer = "这次我没查到能核对的原文，不能确定当时的说法。".into();
        return;
    }
    if uncertain_response(answer) {
        return;
    }
    if let Some(v) = view.slot.as_ref().and_then(|s| s.project(one)) {
        let text = compact(answer);
        if !denies(answer)
            && !has(q, &["换算", "相当于", "等于多少"])
            && changed_unit(&v.value, &text)
            && !text.contains(&v.value)
        {
            *answer = "这个数的单位我还没核准。".into();
            return;
        }
        if text.contains(&v.value)
            && let Some((i, _)) = answer.char_indices().find(|(i, c)| {
                "。；，,！!".contains(*c) && compact(&answer[..*i]).contains(&v.value)
            })
        {
            let tail = &answer[i..];
            if ((cause(tail) && !cause(raw))
                || embellishment(tail, raw)
                || (precise_addition(tail) && !precise_addition(raw)))
                && !answer[..i].contains(['“', '”', '《', '》', '"', '？', '?'])
                && !has(&answer[..i], &["不是", "没有", "虽然", "如果"])
            {
                *answer = format!("{}。", &answer[..i]);
                return;
            }
        }
    }

    if let Some(short) = unsupported_tail(q, raw, answer) {
        *answer = short
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn time_is_not_inferred_from_a_title_or_an_invalid_day() {
        let a = Slot::parse("《现在与最初》的光圈是多少？").unwrap();
        assert_eq!(a.owner, "现在与最初");
        assert_eq!(a.point, Point::Default);
        assert!(date_at("2023-02-29").is_none());
        assert_eq!(date_at("2024年2月29日生效"), Some((20240229, "生效")));
        assert_eq!(Dates::from("《2023-12-04》").start, None);
        assert_eq!(Dates::from("要求照旧").event, None);
        assert_eq!(Dates::from("2023-11-05签到").event, Some(20231105));
    }
    #[test]
    fn claims_retain_modality_and_quantity() {
        for (s, expected) in [
            ("交了吗？", Speech::Question),
            ("如果同意就签字", Speech::Conditional),
            ("我还没办", Speech::Negative),
            ("我打算提交", Speech::Proposed),
            ("文档已经交付了", Speech::Completed),
            ("我们约定下午见", Speech::Confirmed),
        ] {
            assert_eq!(speech(s), expected)
        }
        assert_eq!(measurement("约12.6公斤"), Some(("12.6", "公斤")));
        assert!(!changed_unit("12千克", "12公斤"));
        assert!(changed_unit("12毫米", "12米"));
    }
}
