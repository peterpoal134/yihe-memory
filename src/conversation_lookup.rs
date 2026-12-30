//! Local owner queries. Calendar lookups consult the existing chronological
//! index. A follow-up is bound to the last committed exchange, never a global
//! "last search". Only source ids survive in the bounded proof ledger.
use super::*;
#[path = "recall_precision.rs"]
mod precision;
pub(crate) use precision::Precision;
pub(super) use precision::abstains;

const LIMIT: usize = 4096;
const MAX_QUOTE: usize = 160;
const ASK_MORE: &str = "我没核对到能对应这句话的原文，能再给我一个关键词吗？";

fn miss() -> Direct {
    direct("no_proof", ASK_MORE)
}

fn compact(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

// A previous copy of this question cannot establish the answer. This
// also applies when a digest reintroduces text outside the recent window.
pub(crate) fn echo(q: &str, t: &str) -> bool {
    if t.len() > 1024 || q.len() > 1024 {
        return false;
    }
    let key = compact(q);
    if key.is_empty() {
        return false;
    }
    let old = compact(t);
    key == old
        || (is_question(q)
            && is_question(t)
            && key.trim_end_matches(['呢', '嘛', '啊', '吗', '呀'])
                == old.trim_end_matches(['呢', '嘛', '啊', '吗', '呀']))
}
fn clue(s: &str) -> bool {
    any(
        s,
        &[
            "还记得",
            "记不记得",
            "记不记着",
            "我当时",
            "我说过",
            "我提过",
            "我告诉过",
            "我告诉你",
            "我问过",
            "我之前",
            "我以前",
            "我上次",
            "我曾经",
            "我说",
            "我的原话",
            "我说了",
            "我说的",
            "我讲过",
            "我聊过",
            "我聊了",
            "我要求过",
            "我反馈过",
            "我当初",
            "我刚才",
            "我跟你提",
            "我那天",
        ],
    )
}

// In a narrative such as "我跟你说过", 你 is the recipient, not
// the speaker. Resolve the indirect object before testing the viewpoint.
fn viewpoint(q: &str) -> std::borrow::Cow<'_, str> {
    if any(q, &["跟你", "对你", "和你", "给你", "向你"]) {
        return std::borrow::Cow::Owned(
            ["跟你说", "对你说", "和你说", "给你说", "向你说"]
                .iter()
                .fold(q.to_owned(), |v, word| v.replace(word, "说")),
        );
    }
    std::borrow::Cow::Borrowed(q)
}
pub(crate) fn user_history(q: &str) -> bool {
    let view = viewpoint(q);
    let q = view.as_ref();
    !group(q)
        && !any(
            q,
            &[
                "你自己说",
                "你上次说",
                "你怎么答",
                "你说过",
                "你回答了",
                "你的原话",
                "你当时说",
                "你回了",
                "你回复",
                "你之前说",
                "你怎么回",
                "你说了什么",
                "你的回答",
                "假如你",
                "写一段",
                "帮我写",
                "翻译",
                "假设你",
            ],
        )
        && (clue(q)
            || any(
                q,
                &[
                    "之前我们",
                    "以前我们",
                    "之前咱们",
                    "以前咱们",
                    "我先前",
                    "我那时候",
                    "原话",
                    "我问你",
                    "我发的第一",
                    "我发的最后",
                    "我讲了",
                    "我提到",
                    "我那时",
                    "我的第一句",
                    "我说啥",
                    "我说什么",
                    "我聊的",
                    "我和你聊",
                    "跟你聊过",
                    "我曾说",
                    "我有说",
                    "我是不是说",
                    "我最早",
                    "我给你发过",
                    "我之前发",
                    "我昨天",
                    "我今天说",
                ],
            ))
}

fn disallowed(q: &str) -> bool {
    let view = viewpoint(q);
    let q = view.as_ref();
    group(q)
        || any(
            q,
            &[
                "你说过",
                "你回复",
                "你发的",
                "你回答",
                "你当时说",
                "你说的第一",
                "你跟我说",
                "你对我说",
                "你问我",
                "你今天问",
                "你今天说",
                "你说了",
                "你自己",
                "发给他",
                "发给她",
                "给别人",
                "转发",
                "别复述",
                "不要复述",
                "不要引用",
                "不要原话",
                "不要说",
                "不要展示",
                "不许复述",
                "不许引用",
                "不用原话",
                "假如",
                "假设",
                "如果",
                "比如",
                "翻译",
                "编个",
                "写一段",
                "抄写",
                "修改",
                "删除",
                "忘掉",
                "别记",
                "不要记",
                "其他人",
                "另一个人",
                "他问",
                "她问",
                "他发",
                "她发",
                "她说",
                "他说",
                "别人的",
                "同事说",
                "朋友说",
                "群里",
                "公开",
                "密码",
                "口令",
                "暗号",
                "密钥",
                "验证码",
                "软件里",
                "平台上",
                "DSH",
                "dsh",
                "外部",
                "其他窗口",
            ],
        )
}
fn printable(r: &Original) -> bool {
    !r.text.contains(['\r', '\n'])
        && !r.text.chars().any(char::is_control)
        && r.text.chars().count() <= MAX_QUOTE
        && !r.text.is_empty()
        && !any(
            &r.text,
            &[
                "请勿",
                "不许复述",
                "不要提",
                "不要复述",
                "别复述",
                "别记",
                "不许说",
                "地址是",
                "电话号码",
                "手机号",
                "我的账号",
                "转账",
                "私钥",
                "账号是",
            ],
        )
        && !r
            .text
            .split(|c: char| !c.is_ascii_digit())
            .any(|v| v.len() >= 7)
        && crate::reply_view::visible(&r.text, "") == r.text
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Follow {
    Literal,
    Show,
    Number(usize),
    Reason,
    Place,
    Next,
    Date,
}
fn follow(s: &str) -> Option<Follow> {
    if s.chars().count() > 42 || disallowed(s) {
        return None;
    }
    let t = compact(s);
    let t = t.trim_end_matches([
        '呀', '呢', '吗', '嘛', '啊', '呗', '吧', '哦', '啦', '哈', '了',
    ]);
    let t = t.strip_prefix("那").unwrap_or(t);
    let t = t.strip_prefix("请").unwrap_or(t);
    match t {
        "为什么"
        | "为啥"
        | "为何"
        | "原因"
        | "什么原因"
        | "当时为什么"
        | "当时是为什么"
        | "理由"
        | "为什么这么说"
        | "我为什么这么说"
        | "原因是什么"
        | "当时的原因" => return Some(Follow::Reason),
        "在哪" | "哪里" | "在哪儿" | "在哪里" | "什么地方" | "哪个地方" | "当时在哪"
        | "当时在哪里" | "地点" | "放哪" | "放在哪里" => return Some(Follow::Place),
        "后来" | "接着" | "然后" | "再后来" | "之后" | "最后" | "后来怎么样" => {
            return Some(Follow::Next);
        }
        "时间" | "具体时间" | "哪一天" | "哪天" | "几点" | "什么时候" | "哪天说的"
        | "我哪天说的" | "什么时候说的" | "什么时间说的" => {
            return Some(Follow::Date);
        }
        _ => {}
    }
    if matches!(
        t,
        "我看看"
            | "让我看看"
            | "给我看"
            | "给我看看"
            | "我想看看"
            | "我想看下"
            | "我看一下"
            | "给我瞅瞅"
            | "你发给我"
            | "发给我"
            | "发来看看"
            | "给我看一下"
            | "再说一遍"
            | "哪一句"
            | "哪句"
            | "给我复述一下"
            | "原文发我"
            | "发我看看"
    ) {
        return Some(Follow::Show);
    }
    if let Some((n, tail)) = ordinal_token(t)
        && matches!(
            tail,
            "" | "发我"
                | "发给我"
                | "你发给我"
                | "给我看看"
                | "让我看下"
                | "让我看看"
                | "发来看看"
                | "再说一遍"
                | "原话"
                | "是什么"
                | "说什么"
                | "说的啥"
        )
    {
        return Some(Follow::Number(n));
    }
    // Consume a request grammar in full. A named topic is a fresh question.
    let mut rest = t;
    for _ in 0..18 {
        let Some(x) = [
            "还记不记得",
            "还记得",
            "记不记得",
            "能不能",
            "是什么",
            "是怎么",
            "怎么",
            "说的",
            "说了",
            "说过",
            "说",
            "跟你",
            "对你",
            "给你",
            "告诉你",
            "跟我",
            "和你",
            "的",
            "有",
            "有没有",
            "记得",
            "复述",
            "再来",
            "再发",
            "一遍",
            "一下",
            "当时",
            "之前",
            "刚才",
            "那时",
            "时候",
            "句话",
            "这句",
            "这段",
            "那句",
            "这一句",
            "完整",
            "具体",
            "一字不差",
            "原话",
            "原文",
            "原句",
            "原消息",
            "到底",
            "当初",
            "发的",
            "再",
            "你",
            "我",
            "是",
            "什么",
            "啥",
            "发给我",
            "给我看",
            "给我",
            "看看",
            "可以",
            "能",
            "吗",
            "嘛",
            "还",
            "就",
            "这",
        ]
        .iter()
        .filter_map(|x| rest.strip_prefix(x))
        .min_by_key(|v| v.len()) else {
            break;
        };
        rest = x;
    }
    (rest.is_empty()
        && (any(t, &["原话", "原文", "原句", "原消息"])
            || any(
                t,
                &[
                    "我是怎么",
                    "我当时是怎么",
                    "我怎么说",
                    "我刚才怎么说",
                    "我当时怎么说",
                    "怎么跟你说",
                    "我怎么给你说",
                ],
            )))
    .then_some(Follow::Literal)
}
fn ordinal_token(t: &str) -> Option<(usize, &str)> {
    let tail = t.strip_prefix('第')?;
    let at = tail.find(['条', '句', '个'])?;
    let n = match &tail[..at] {
        "一" => 1,
        "两" | "二" => 2,
        "三" => 3,
        "四" => 4,
        "五" => 5,
        "六" => 6,
        "七" => 7,
        "八" => 8,
        "九" => 9,
        "十" => 10,
        digits => digits.parse::<usize>().ok()?,
    };
    if !(1..=99).contains(&n) {
        return None;
    }
    let rest = &tail[at..];
    Some((
        n,
        rest.strip_prefix("个问题")
            .or_else(|| rest.strip_prefix("个消息"))
            .or_else(|| rest.strip_prefix('条'))
            .or_else(|| rest.strip_prefix('句'))?,
    ))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Position {
    FromStart(usize),
    Last,
}
fn position(t: &str) -> Option<Position> {
    if any(
        t,
        &[
            "最后一条",
            "最后一句",
            "最后一个问题",
            "最后说了",
            "最后问了",
        ],
    ) {
        return Some(Position::Last);
    }
    if any(
        t,
        &[
            "第一句话",
            "第一次跟你说",
            "第一次和你说",
            "第一次问你",
            "最早问",
            "最早发",
            "最早说",
            "一开始问",
            "一开始说",
            "最开始说",
            "开头说",
            "开头问",
        ],
    ) {
        return Some(Position::FromStart(1));
    }
    let ix = t.find('第')?;
    ordinal_token(&t[ix..]).map(|v| Position::FromStart(v.0))
}

// Compare the calendar labels used by the console, including its timezone.
// The lower bound is recalculated for each day, so DST cannot shift "yesterday".
fn day_at(ms: u64) -> String {
    display_time(ms)[..10].to_owned()
}
fn boundary(target: &str, now: u64, after: bool) -> u64 {
    let mut lo = 0;
    let mut hi = now.saturating_add(1);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let day = day_at(mid);
        if day.as_str() < target || after && day == target {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    lo
}
fn date_named(q: &str, now: u64) -> Option<String> {
    let today = day_at(now);
    let mut named = None;
    for (names, offset) in [
        (&["今天", "今日", "今早", "今晚", "今儿"][..], 0),
        (&["昨天", "昨日", "昨晚", "昨早"][..], 1),
        (&["前天", "前晚"][..], 2),
    ] {
        if any(q, names) {
            if named.is_some() {
                return None;
            }
            let mut day = today.clone();
            let mut at = now;
            for _ in 0..offset {
                at = boundary(&day, at, false).checked_sub(1)?;
                day = day_at(at);
            }
            named = Some(day)
        }
    }
    if named.is_some() {
        return named;
    }
    let year = today[..4].parse::<u32>().ok()?;
    let digits_before =
        |x: &str| -> Option<u32> { x.rsplit(|c: char| !c.is_ascii_digit()).next()?.parse().ok() };
    let year_opt = q.split_once('年').and_then(|(x, _)| digits_before(x));
    let fixed = year_opt
        .or_else(|| q.contains("去年").then_some(year - 1))
        .or_else(|| q.contains("今年").then_some(year));
    let (m, d) = if any(q, &["双十一", "双11"]) {
        (11, 11)
    } else if any(q, &["双十二", "双12"]) {
        (12, 12)
    } else if let Some((p, rest)) = q.split_once('月') {
        (
            digits_before(p)?,
            rest.split_once(['日', '号'])?.0.parse().ok()?,
        )
    } else {
        let iso = q.as_bytes().windows(10).find(|x| {
            x[4] == b'-'
                && x[7] == b'-'
                && x.iter()
                    .enumerate()
                    .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
        })?;
        return Some(std::str::from_utf8(iso).ok()?.to_owned());
    };
    let suffix = format!("-{m:02}-{d:02}");
    let y = fixed.unwrap_or(year - u32::from(suffix.as_str() > &today[4..]));
    Some(format!("{y:04}{suffix}"))
}

fn period(s: &str) -> (u8, u8) {
    if any(s, &["凌晨"]) {
        (0, 6)
    } else if any(s, &["早上", "早晨", "一早", "今早", "昨早", "清晨"]) {
        (5, 10)
    } else if s.contains("上午") {
        (5, 12)
    } else if s.contains("中午") {
        (11, 14)
    } else if s.contains("下午") {
        (12, 18)
    } else if any(s, &["晚上", "今晚", "昨晚", "前晚", "那晚", "夜里", "傍晚"]) {
        (17, 24)
    } else {
        (0, 24)
    }
}

// Require a topic in the user's own words. Time of day, pronouns and the
// recall request itself carry no weight. Count distinct adjacent characters.
fn terms(q: &str) -> HashSet<(char, char)> {
    let text = q
        .split_once(['，', ','])
        .filter(|(a, b)| {
            a.chars().count() <= 5 && !a.contains('我') && (clue(b) || b.starts_with("还记"))
        })
        .map_or(q, |(_, b)| b);
    let mut t = text.to_lowercase();
    for filler in [
        "告诉过你",
        "告诉过",
        "告诉你",
        "吃了",
        "喝了",
        "买了",
        "穿了",
        "选了",
        "用了",
        "去了",
        "做了",
        "见了",
        "听了",
        "还记不记得",
        "还记得",
        "记不记得",
        "记得",
        "我当时",
        "双十一",
        "双十二",
        "双11",
        "双12",
        "今天",
        "昨日",
        "昨天",
        "前天",
        "那天",
        "当天",
        "那晚",
        "晚上",
        "早上",
        "早晨",
        "下午",
        "上午",
        "中午",
        "凌晨",
        "昨晚",
        "今晚",
        "时候",
        "我跟你",
        "我和你",
        "跟你",
        "和你",
        "给你",
        "告诉你",
        "我之前",
        "以前",
        "我刚才",
        "我问你",
        "我说",
        "说过",
        "提过",
        "当时",
        "之前",
        "你说",
        "什么",
        "怎么",
        "多少",
        "哪个",
        "那次",
        "后来",
        "一下",
        "这个",
        "那个",
        "原话",
        "原文",
        "我在",
        "我有",
        "有没有",
        "我们",
        "了一",
        "有个",
        "的是",
        "说了",
        "过的",
        "什么样",
        "你还",
    ] {
        t = t.replace(filler, " ");
    }
    let cs = t.chars().collect::<Vec<_>>();
    cs.windows(2)
        .filter(|a| {
            a.iter().all(|c| {
                c.is_alphanumeric()
                    && !c.is_ascii_digit()
                    && !"你我说的了嘛吗呢呀啊号年月日".contains(*c)
            })
        })
        .map(|a| (a[0], a[1]))
        .collect()
}

fn is_question(t: &str) -> bool {
    t.ends_with(['？', '?', '吗', '嘛', '没'])
        || any(
            t,
            &[
                "还记得",
                "记不记得",
                "什么",
                "为什么",
                "怎么",
                "多少",
                "哪天",
                "哪一个",
                "啥",
                "有没有",
                "能不能",
                "是不是",
                "对不对",
                "你知道",
                "我问你",
                "假如",
                "假设",
                "如果",
            ],
        )
}

fn quote(r: &Original, lead: &str, kind: &'static str) -> Direct {
    let mut out = direct(kind, format!("{lead}“{}”", r.text));
    out.ids.push(r.id.clone());
    out
}

impl Admin {
    // Recover an explicitly first-person preference. A recipient is not a
    // speaker. Do not infer this from neutral advice or a third-party quote.
    fn preference_quote(&self, sender: &str, cur: &Original, q: &str) -> Option<Direct> {
        const WISH: &[&str] = &[
            "我希望",
            "我期望",
            "我的期望",
            "我想要的",
            "我的要求",
            "我的愿望",
            "我的偏好",
        ];
        if !any(q, WISH)
            || disallowed(q)
            || !any(
                q,
                &[
                    "什么",
                    "怎样",
                    "怎么样",
                    "哪种",
                    "哪些",
                    "如何",
                    "啥",
                    "哪样",
                ],
            )
            || any(
                q,
                &[
                    "有人问",
                    "别人问",
                    "对方问",
                    "有人说",
                    "有人希望",
                    "网友说",
                    "网友问",
                    "大家问",
                    "别人说",
                    "回复",
                    "帮我",
                    "替我",
                    "请你",
                    "告诉大家",
                    "请问",
                    "建议我",
                    "我希望你",
                    "转述",
                    "你觉得",
                    "你认为",
                    "你建议",
                    "你怎么看",
                    "问一下",
                    "如何做",
                    "怎么做",
                    "怎么实现",
                    "转告",
                    "私信",
                    "说给",
                    "怎么写",
                    "我不希望",
                    "我不想",
                    "不要",
                    "不再",
                    "“",
                    "”",
                    "「",
                    "」",
                    "\"",
                ],
            )
            || date_named(q, cur.recorded_at_ms).is_some()
        {
            return None;
        }
        let idx = self.sources.get(OWNER_CHAT_SCOPE)?;
        let mut subject = terms(q);
        for word in WISH {
            let ignore = terms(word);
            subject.retain(|p| !ignore.contains(p))
        }
        if subject.len() < 4 {
            return None;
        }
        let phrases = subject.iter().map(|(a, b)| format!("{a}{b}")).collect();
        let mut slots = idx.postings.dialogue_slots(&phrases);
        let end = cur.archive_order as usize;
        slots.extend(end.saturating_sub(128)..end);
        slots.sort_unstable();
        slots.dedup();
        let mut block = self.history_restricted_sources(OWNER_CHAT_SCOPE, q);
        block.extend(self.history_restricted_sources(OWNER_CHAT_SCOPE, ""));
        let mut found: Option<Original> = None;
        for n in slots.into_iter().rev().filter(|i| *i < end) {
            let id = idx.order.get(n)?;
            let Some(r) = self.checked_owner(id, sender, q, cur, &block) else {
                continue;
            };
            if !printable(&r)
                || !any(&r.text, WISH)
                || group(&r.text)
                || echo(q, &r.text)
                || any(
                    &r.text,
                    &[
                        "不希望",
                        "不再",
                        "如果",
                        "假如",
                        "假设",
                        "有人问",
                        "他问",
                        "她说",
                        "转述",
                        "“",
                        "”",
                        "「",
                        "」",
                        "\"",
                    ],
                )
            {
                continue;
            }
            let at = WISH.iter().filter_map(|word| r.text.rfind(word)).max()?;
            if is_question(&r.text[at..]) {
                continue;
            }
            let hits = subject.intersection(&terms(&r.text)).count();
            if hits < 4 || hits * 2 < subject.len() {
                continue;
            }
            if found.as_ref().is_some_and(|v| v.text != r.text) {
                return Some(miss());
            }
            found = Some(r);
        }
        found.as_ref().map(|r| quote(r, "你之前提到的是", "quoted"))
    }

    // Only exact chronological requests may use a positional result. An
    // unavailable target must not silently become the next visible row.
    fn chronological_reply(&self, sender: &str, cur: &Original, q: &str) -> Option<Direct> {
        if disallowed(q)
            || !q.contains('我')
            || !any(
                q,
                &[
                    "说", "问", "发", "消息", "告诉", "原话", "记得", "提过", "讲", "聊", "第",
                    "一句", "一条",
                ],
            )
        {
            return None;
        }
        let pos = position(q);
        if pos.is_some() {
            if !any(
                q,
                &[
                    "啥",
                    "什么",
                    "哪",
                    "怎么",
                    "记得",
                    "原话",
                    "原文",
                    "看看",
                    "发我",
                    "发给我",
                    "吗",
                    "嘛",
                    "？",
                    "?",
                ],
            ) || any(
                q,
                &[
                    "第一条建议",
                    "第一条规则",
                    "第一条规定",
                    "第一条要求",
                    "第一条任务",
                    "第一条新闻",
                    "第一条路",
                    "第二条路",
                    "第一个人",
                    "第一句话题",
                    "再给我",
                    "我来问",
                    "我想问",
                    "我问你个",
                    "我今天要",
                    "我今天想",
                ],
            ) {
                return None;
            }
        } else if !user_history(q)
            || !any(
                q,
                &[
                    "跟你说",
                    "和你说",
                    "告诉过",
                    "告诉你",
                    "给你说",
                    "跟你提",
                    "提过",
                    "说过",
                    "我说的",
                    "原话",
                    "我说了",
                    "聊过",
                    "我说我",
                ],
            )
        {
            return None;
        }
        let day = date_named(q, cur.recorded_at_ms)?;
        let group = cur.derivation_group()?;
        let idx = self.sources.get(OWNER_CHAT_SCOPE)?;
        let from = boundary(&day, cur.recorded_at_ms, false);
        let until = boundary(&day, cur.recorded_at_ms, true);
        if from >= until || day_at(from) != day {
            return Some(miss());
        }
        let hours = period(q);
        let mut block = self.history_restricted_sources(OWNER_CHAT_SCOPE, q);
        block.extend(self.history_restricted_sources(OWNER_CHAT_SCOPE, ""));
        let query = terms(q);
        if pos.is_none() && query.is_empty() {
            return Some(miss());
        }
        let mut count = 0;
        let mut selected: Option<Original> = None;
        let mut top = 0;
        let mut tied = false;
        let mut next = None;
        let mut inspected = 0;
        let range = idx.chronological.range((from, 0)..(until, 0));
        let it: Box<dyn Iterator<Item = &(u64, usize)>> = if pos == Some(Position::Last) {
            Box::new(range.rev())
        } else {
            Box::new(range)
        };
        for &(ms, slot) in it {
            inspected += 1;
            if inspected > LIMIT {
                return Some(miss());
            }
            if slot >= cur.archive_order as usize || ms > cur.recorded_at_ms {
                continue;
            }
            let id = idx.order.get(slot)?;
            let raw = idx.by_id.get(id)?;
            if raw.role != "用户" {
                continue;
            }
            if hours != (0, 24) {
                let h = display_time(ms)[11..13].parse::<u8>().ok()?;
                if h < hours.0 || h >= hours.1 {
                    continue;
                }
            }
            if let Some(place) = pos {
                if raw.channel != cur.channel || raw.derivation_group().as_deref() != Some(&group) {
                    continue;
                }
                count += 1;
                if let Position::FromStart(n) = place
                    && count < n
                {
                    continue;
                }
                let row = self
                    .checked_owner(id, sender, q, cur, &block)
                    .filter(|r| printable(r) && r.text == raw.text.trim());
                if selected.is_some() {
                    next = row.filter(|r| is_question(&r.text));
                    break;
                }
                let Some(r) = row else { return Some(miss()) };
                let salutation = place == Position::FromStart(1)
                    && q.contains('问')
                    && compact(&r.text).chars().count() <= 4
                    && !any(
                        &r.text,
                        &[
                            "谁", "什么", "吗", "嘛", "没", "几", "哪", "呢", "啥", "怎么", "了",
                            "在不",
                        ],
                    );
                selected = Some(r);
                if !salutation {
                    break;
                }
                continue;
            }
            // Dated subject lookup permits only already-authorized original
            // speech, including the existing confirmed migration lane.
            let Some(r) = self.checked_owner(id, sender, q, cur, &block) else {
                continue;
            };
            if !printable(&r) || is_question(&r.text) || super::group(&r.text) {
                continue;
            }
            let weight = query.intersection(&terms(&r.text)).count();
            if weight == 0 || weight * 2 < query.len() {
                continue;
            }
            if weight > top {
                selected = Some(r);
                top = weight;
                tied = false;
            } else if weight == top && selected.as_ref().is_some_and(|s| s.text != r.text) {
                tied = true
            }
        }
        if tied {
            return Some(direct(
                "no_proof",
                "那段时间有几条相近的原话，你想看哪件事？",
            ));
        }
        let Some(row) = selected else {
            return Some(miss());
        };
        let (lead, kind) = match pos {
            Some(Position::FromStart(1)) => ("你在这段时间发的第一句是", "first_quote"),
            Some(Position::FromStart(_)) | Some(Position::Last) => {
                ("查到你发的是", "ordered_quote")
            }
            None => ("你当时说的是", "dated_quote"),
        };
        let mut out = quote(&row, lead, kind);
        if let Some(extra) = next {
            out.text.push_str(&format!("，紧接着问了“{}”", extra.text))
        }
        Some(out)
    }

    pub(super) fn lookup_exchange(
        &self,
        sender: &str,
        cur: &Original,
        q: &str,
        turns: &[Original],
    ) -> Option<Direct> {
        if cur.role != "用户" || cur.text != q || cur.recorded_at_ms == 0 || group(q) {
            return None;
        }
        if let Some(out) = self
            .chronological_reply(sender, cur, q)
            .or_else(|| self.preference_quote(sender, cur, q))
        {
            return Some(out);
        }
        let request = follow(q)?;
        // Ordinary conversational questions keep their original route unless
        // the preceding, same-thread reply has specific verified evidence.
        let detail = matches!(
            request,
            Follow::Reason | Follow::Place | Follow::Next | Follow::Date
        );
        let no_context = || {
            if request == Follow::Literal {
                Some(miss())
            } else {
                None
            }
        };
        let [.., prior, reply] = turns else {
            return no_context();
        };
        if group(&prior.text) {
            return None;
        }
        if reply.role != "助手"
            || prior.role != "用户"
            || !self.adjacent(cur, prior, reply)
            || prior.recorded_at_ms > cur.recorded_at_ms
            || cur.recorded_at_ms.saturating_sub(prior.recorded_at_ms) > MAX_AGE
            || cur.recorded_at_ms.saturating_sub(reply.recorded_at_ms) > MAX_AGE
        {
            return no_context();
        }
        let Some(proof) = self
            .proofs
            .proofs
            .iter()
            .find(|p| p.question == prior.id && p.answer.trim() == reply.text.trim())
        else {
            return if user_history(&prior.text) {
                Some(miss())
            } else {
                no_context()
            };
        };
        if matches!(
            proof.kind,
            "group_scope" | "group_check" | "role" | "setting_checked" | "conflict"
        ) {
            return None;
        }
        if matches!(request, Follow::Number(_))
            && !matches!(proof.kind, "first_quote" | "ordered_quote")
        {
            return None;
        }
        if proof.kind == "other" {
            return no_context();
        }
        if detail && proof.refs.is_empty() {
            return None;
        }
        if proof.refs.len() != 1 {
            return Some(miss());
        }
        let mut block = self.history_restricted_sources(OWNER_CHAT_SCOPE, q);
        block.extend(self.history_restricted_sources(OWNER_CHAT_SCOPE, ""));
        if [prior, reply].iter().any(|r| {
            block.contains(&r.id)
                || !self.source_usable(OWNER_CHAT_SCOPE, &r.id, q)
                || !self.source_usable(OWNER_CHAT_SCOPE, &r.id, "")
        }) {
            return Some(miss());
        }
        let Some(row) = self
            .checked_owner(&proof.refs[0], sender, q, cur, &block)
            .filter(printable)
        else {
            return Some(miss());
        };
        if detail {
            let label = Self::source_label(&row);
            if request == Follow::Date {
                if row.recorded_at_ms == 0 {
                    return Some(miss());
                }
                return Some(quote(&row, &format!("{label}，当时你说"), "quoted"));
            }
            let markers: &[&str] = match request {
                Follow::Reason => &[
                    "因为", "所以", "为了", "原因", "导致", "免得", "以免", "方便", "说明", "不然",
                    "否则", "省得", "好处", "这样", "毕竟",
                ],
                Follow::Place => &[
                    "在", "里", "旁边", "边上", "附近", "楼上", "楼下", "左边", "右边", "位置",
                    "放到",
                ],
                Follow::Next => &[
                    "后来", "最后", "之后", "然后", "接着", "结果", "改成", "变成", "最终",
                ],
                _ => return None,
            };
            let lead = if any(&row.text, markers) {
                "你当时是这样说的"
            } else {
                "这句里没有明确交代这个细节，能核实的原话是"
            };
            return Some(quote(&row, lead, "quoted"));
        }
        if request == Follow::Literal && ask_proof(clean(q)) && proof.kind == "memory" {
            let label = Self::source_label(&row);
            return Some(quote(&row, &format!("{label}，你的原话是"), "quoted"));
        }
        if let Follow::Number(n) = request {
            if proof.kind == "first_quote" && n == 1 {
                return Some(quote(&row, "你的第一条原话是", "first_quote"));
            }
            // Reuse an ordinal only if it matches the last verified request.
            if let Some(pos) = position(&prior.text)
                && pos == Position::FromStart(n)
            {
                return Some(quote(&row, "你的原话是", "ordered_quote"));
            }
            return Some(direct("no_proof", "要找的是哪天的第几条消息？"));
        }
        Some(quote(
            &row,
            "你当时的原话是",
            if proof.kind == "first_quote" {
                "first_quote"
            } else {
                "quoted"
            },
        ))
    }
}

// Short answer fragments are usable only where both the question and
// a distinct part of the answer are grounded in ONE supplied user row.
fn quantities(s: &str) -> Vec<String> {
    // A scale suffix is part of a quantity, not evidence on its own.
    let lower = s.to_ascii_lowercase();
    let mut values = vec![];
    let mut text = lower.as_str();
    while let Some(start) = text.find(|c: char| c.is_ascii_digit()) {
        text = &text[start..];
        let end = text
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(text.len());
        let (number, tail) = text.split_at(end);
        let tail = tail.trim_start();
        let ten_k = tail.starts_with('万')
            || tail.strip_prefix('w').is_some_and(|x| {
                x.is_empty()
                    || x.starts_with("token")
                    || !x.starts_with(|c: char| c.is_ascii_alphanumeric())
            });
        values.push(if ten_k {
            format!("{number}万")
        } else {
            number.to_owned()
        });
        text = tail;
    }
    values
}
fn quantity_support(q: &str, answer: &str, source: &str) -> bool {
    if !any(
        q,
        &[
            "多少",
            "几轮",
            "几万",
            "多大",
            "几个",
            "几次",
            "多长",
            "几小时",
        ],
    ) {
        return false;
    }
    let a = quantities(answer);
    if a.len() != 1 || !a[0].ends_with('万') || !quantities(source).contains(&a[0]) {
        return false;
    }
    let mut query = terms(q);
    let mut raw = terms(source);
    query.retain(|(a, b)| !a.is_ascii() && !b.is_ascii());
    raw.retain(|(a, b)| !a.is_ascii() && !b.is_ascii());
    query.intersection(&raw).count() >= 2
}
pub(super) fn referenced_span(source: &Original, prior: &str, answer: &str) -> Option<String> {
    let matched = match_span(&source.text, answer);
    if printable(source)
        && source.text.chars().count() <= 96
        && (matched.is_some()
            || quantity_support(prior, answer, &source.text)
            || !is_question(&source.text)
                && (supports(prior, answer, &source.text)
                    || precision::grounded(prior, answer, &source.text)))
    {
        return Some(source.text.clone());
    }
    matched.filter(|span| span.chars().count() <= 48)
}
fn supports(q: &str, answer: &str, source: &str) -> bool {
    let shared = terms(source);
    let question = terms(q);
    if shared.is_disjoint(&question) {
        return false;
    }
    let outside = terms(answer);
    outside
        .intersection(&shared)
        .any(|pair| !question.contains(pair))
}
fn quotations(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some((i, start)) = rest
        .char_indices()
        .find(|(_, c)| matches!(c, '“' | '「' | '"' | '‘'))
    {
        let end = match start {
            '“' => '”',
            '「' => '」',
            '‘' => '’',
            _ => '"',
        };
        let Some((part, other)) = rest[i + start.len_utf8()..].split_once(end) else {
            break;
        };
        if part.chars().count() >= 2 {
            out.push(part)
        }
        rest = other;
    }
    out
}
pub(super) fn quoted_whole(answer: &str, raw: &str) -> bool {
    let source = raw.trim().trim_end_matches('。');
    !source.is_empty()
        && source.chars().count() <= MAX_QUOTE
        && quotations(answer)
            .iter()
            .any(|v| v.trim().trim_end_matches('。') == source)
}
fn unsupported_numbers(s: &str, rows: &[Original]) -> bool {
    quantities(s)
        .iter()
        .any(|n| !rows.iter().any(|r| quantities(&r.text).contains(n)))
}
impl Admin {
    // Inline validation only. No retry, new search, model call or journal write.
    pub(crate) fn validate_recall(
        &self,
        sender: &str,
        current: &str,
        q: &str,
        answer: &str,
        rows: &[Original],
        shared_match: bool,
    ) -> Option<String> {
        if !user_history(q) || disallowed(q) || answer.len() > 4096 {
            return None;
        }
        let cur = self.sources.get(OWNER_CHAT_SCOPE)?.get(current)?;
        let mut block = self.history_restricted_sources(OWNER_CHAT_SCOPE, q);
        block.extend(self.history_restricted_sources(OWNER_CHAT_SCOPE, ""));
        let mut valid = Vec::new();
        for x in rows.iter().take(36).filter(|r| r.role == "用户") {
            let Some(row) = self.checked_owner(&x.id, sender, q, cur, &block) else {
                continue;
            };
            if !echo(q, &row.text)
                && x.text.contains(&row.text)
                && !valid.iter().any(|r: &Original| r.id == row.id)
            {
                valid.push(row)
            }
        }
        if let Some(r) = precision::complete(q, answer, &valid) {
            return Some(format!("你当时说的是“{}”", r.text));
        }
        if abstains(answer) {
            return None;
        }
        let a = compact(answer);
        let copied = a.chars().count() >= 12
            && rows
                .iter()
                .any(|r| r.role == "助手" && compact(&r.text).contains(&a))
            && !valid.iter().any(|r| compact(&r.text).contains(&a));
        let quoted = quotations(answer);
        let literal = any(q, &["原话", "原句", "原文", "逐字"])
            || any(answer, &["原话", "原句", "原文", "一字不差"]);
        let attributed = any(
            answer,
            &[
                "你说过",
                "你说的",
                "你说你",
                "你曾经",
                "你之前说",
                "你当时",
                "你告诉过",
                "你提到",
                "你提过",
                "你问过",
                "你那时",
                "你跟我说",
                "你上次",
                "还记得",
                "记得啊",
                "记得呀",
                "你说“",
                "你说\"",
            ],
        );
        let mismatch = quoted
            .iter()
            .any(|x| !valid.iter().any(|r| r.text.contains(x)))
            && (literal || attributed);
        let focus = terms(q);
        let missing_subject =
            !focus.is_empty() && valid.iter().all(|r| terms(&r.text).is_disjoint(&focus));
        let ungrounded = (literal || attributed && !shared_match)
            && (valid.is_empty()
                || missing_subject && !valid.iter().any(|r| match_span(&r.text, answer).is_some()));
        let wrong_number = attributed
            && !source_question(q)
            && !answer.contains("年")
            && unsupported_numbers(answer, &valid);
        if !(copied || mismatch || ungrounded || wrong_number) {
            return None;
        }
        if let Some(r) = precision::unique_source(q, answer, &valid) {
            return Some(format!("我核对过了，原话是“{}”", r.text));
        }
        let qs = terms(q);
        let mut relevant = valid
            .iter()
            .filter(|r| printable(r) && !is_question(&r.text) && !terms(&r.text).is_disjoint(&qs));
        if let Some(r) = relevant.next()
            && relevant.next().is_none()
        {
            return Some(format!("我能核对到的是这句：“{}”", r.text));
        }
        Some(ASK_MORE.into())
    }
    pub(super) fn short_support(
        &self,
        sender: &str,
        cur: &Original,
        q: &str,
        answer: &str,
        rows: &[&Original],
        block: &HashSet<String>,
    ) -> Option<String> {
        if !user_history(q) || disallowed(q) || abstains(answer) {
            return None;
        }
        let mut hit = None;
        for d in rows.iter().filter(|x| x.role == "用户") {
            let Some(r) = self.checked_owner(&d.id, sender, q, cur, block) else {
                continue;
            };
            if echo(q, &r.text)
                || !printable(&r)
                || !(quantity_support(q, answer, &r.text)
                    || !is_question(&r.text)
                        && (precision::grounded(q, answer, &r.text)
                            || answer.chars().count() <= 12 && supports(q, answer, &r.text)))
            {
                continue;
            }
            if hit.as_ref().is_some_and(|id| id != &r.id) {
                return None;
            }
            hit = Some(r.id)
        }
        hit
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn calendar_edges() {
        let now = 1_735_732_800_000;
        let today = day_at(now);
        let midnight = boundary(&today, now, false);
        assert_eq!(day_at(midnight), today);
        assert_ne!(day_at(midnight - 1), today);
        assert_eq!(date_named("昨天", now), Some(day_at(midnight - 1)));
        assert_eq!(date_named("今天", now), Some(today));
        assert_eq!(date_named("昨天和今天", now), None);
        assert_eq!(
            date_named("去年4月9日", now),
            Some(format!(
                "{}-04-09",
                day_at(now)[..4].parse::<u32>().unwrap() - 1
            ))
        );
        assert_eq!(
            date_named("在2008-02-29那天", now).as_deref(),
            Some("2008-02-29")
        );
        assert_eq!(period("昨天上午"), (5, 12));
    }
    #[test]
    fn follow_grammar() {
        for q in [
            "那我当时是怎么跟你说的？还记得原话吗？",
            "原文呢",
            "我原话是怎么说的",
            "还记得我那句原话吗",
        ] {
            assert_eq!(follow(q), Some(Follow::Literal), "{q}")
        }
        assert_eq!(follow("发来看看"), Some(Follow::Show));
        assert_eq!(follow("第一条，发给我"), Some(Follow::Number(1)));
        for q in [
            "我看看别的",
            "他当时怎么说的",
            "那次关于西瓜的原话",
            "第一条建议是什么",
            "上回的邮件发给我",
            "给我看看群里的原话",
            "不要复述原话",
            "我想换个话题",
            "我看看这张图片",
        ] {
            assert_eq!(follow(q), None, "{q}")
        }
        assert!(quantity_support(
            "我以前提过图书馆藏书有多少？",
            "约3万",
            "图书馆藏书大概3w"
        ));
        assert!(!quantity_support(
            "我以前提过图书馆藏书有多少？",
            "约3万",
            "展馆标本3万"
        ));
        assert_ne!(quantities("14万"), quantities("14"));
        assert_eq!(position("昨天的第十二条"), None);
        assert_eq!(
            position("我昨天第3句问你什么"),
            Some(Position::FromStart(3))
        );
    }
    #[test]
    fn evidence_not_echo() {
        assert!(supports(
            "还记得我午餐吃了什么",
            "你说吃的是面条",
            "午餐吃了面条"
        ));
        assert!(!supports(
            "还记得我午餐吃了什么",
            "还记得你的午餐",
            "午餐吃了面条"
        ));
        assert!(!supports(
            "还记得我午餐吃了什么",
            "我猜你吃了面条",
            "今天早餐吃了面条"
        ));
        assert_eq!(quotations("“纸鹤”与「飞鸟」"), vec!["纸鹤", "飞鸟"]);
        assert!(user_history("昨天我跟你说过什么事？"));
        assert!(!disallowed("昨天我对你说过什么话？"));
        assert!(!user_history("你之前说过什么？"));
        assert!(echo("以前提过哪些景点？", "以前提过哪些景点"));
        assert!(!echo("告诉我几轮", "有三轮"));
        assert!(disallowed("昨天你对我说过什么？"));
        assert!(!user_history("群里的朋友以前说过什么"));
    }
}
