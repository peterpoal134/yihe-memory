//! Closed speaker questions need evidence in ONE utterance. Keep the
//! chronology of the original messages independent of vector similarity,
//! summaries, role hints and how many excerpts fit in a prompt.
use super::*;

#[derive(Clone, Copy)]
enum Intent<'a> {
    // For "who asked first", an earlier remark about the noun is not enough.
    Ordered { first: bool, ask: bool },
    Brevity { first: bool },
    Addressed(&'a str),
    Demonstration(&'a str, &'a str),
    NextRequest(&'a str, &'a str),
    Quantity(&'a str, &'a str),
    PriorStep(&'a str, &'a str, &'a str),
    Subject,
    Appraisal(&'a str),
    Count(&'a str, &'a str, char),
    Completion(&'a str, &'a str),
    Reminder(&'a str, &'a str),
    Followup(&'a str),
    Alternatives(&'a str, &'a str, &'a str),
    Reflexive(&'a str),
    RepeatAction(&'a str),
    AskedTopic(&'a str),
    Storage(&'a str),
    Continuation(&'a str),
    Possession(&'a str),
}
struct Request<'a> {
    intent: Intent<'a>,
    terms: Vec<String>,
}

// Separate how much to say from the number or cadence of messages.
// Only a single direct instruction can settle a preference. Do not read
// advice quoted by somebody else, or infer it from a short reply.
fn verbosity(body: &str) -> Option<&'static str> {
    let body = [
        "我之前给你说过",
        "我之前跟你说过",
        "我给你说过",
        "我跟你说过",
    ]
    .into_iter()
    .find_map(|p| body.strip_prefix(p)?.strip_prefix(['，', ',']))
    .unwrap_or(body)
    .trim();
    let s = body.trim_end_matches(['。', '！', '!', '吧', '啊', '呀', '哦', '啦', '了']);
    if s.chars().count() > 52
        || s.contains(['?', '？', '\''])
        || !direct(s)
        || any(
            s,
            &[
                "不是",
                "并非",
                "没让",
                "没说",
                "不想",
                "别让",
                "不用",
                "不能",
                "不要你",
                "不希望",
                "撤回",
                "作废",
                "你说",
                "你让我",
                "你希望",
                "再也",
                "不要少",
                "不要多",
                "不用少",
                "她",
                "他",
                "别人",
                "别的",
                "有人",
                "朋友",
                "我想少",
                "我会",
                "我也",
                "应该我",
                "多发",
                "分开",
                "拆成",
                "气泡",
                "消息",
                "你别少",
                "千万别少",
                "没叫",
                "开玩笑",
            ],
        )
    {
        return None;
    }
    let clause = s.rsplit(['，', ',']).next()?.trim();
    let prefix = s.strip_suffix(clause)?.trim_end_matches(['，', ',']);
    if !prefix.is_empty()
        && ![
            "我之前给你说过",
            "我之前跟你说过",
            "我提醒过你",
            "我跟你说",
            "我给你说",
            "我再说一次",
            "我改主意了",
            "以后",
            "以后你",
            "记住",
            "注意",
        ]
        .contains(&prefix)
    {
        return None;
    }
    let mut c = clause;
    for word in [
        "我希望",
        "我想让",
        "我让",
        "麻烦",
        "请",
        "你",
        "以后",
        "尽量",
        "说话的时候",
        "说话时",
        "回答的时候",
        "回复时",
        "说话",
        "回答",
        "回复",
        "讲话",
        "要",
    ] {
        if let Some(t) = c.strip_prefix(word) {
            c = t;
        }
    }
    if c.is_empty() {
        return None;
    }
    if [
        "话不要太多",
        "话别太多",
        "话别那么多",
        "话少一点",
        "不要太多",
        "别太多",
        "别说那么多",
        "不要说太多",
        "别说太多",
        "不要讲太多",
        "别讲太多",
        "少说点",
        "少讲点",
        "少说一点",
        "少讲一点",
        "少说一些",
        "少讲一些",
        "短一点",
        "简短一些",
        "简短点",
        "简短一点",
        "短点",
        "简短",
        "简洁一点",
        "精简点",
        "简洁些",
    ]
    .contains(&c)
    {
        return Some("short");
    }
    if [
        "说详细点",
        "说详细一点",
        "多说点",
        "多讲点",
        "多说一点",
        "多讲一点",
        "多说一些",
        "多讲一些",
        "长点",
        "说长点",
        "说多点",
        "详细一点",
        "详细点",
        "详细些",
        "长一点",
        "展开讲讲",
    ]
    .contains(&c)
    {
        return Some("long");
    }
    None
}

// Only filter after all identity, time, visibility and withdrawal checks.
// A compound request needs several types of evidence: leave it to normal
// recall. For a simple one, do not let a high lexical or vector score for
// a different conversation preference crowd out its own evidence.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SpeechTopic {
    Amount,
    Split,
    Read,
    Units,
}
impl SpeechTopic {
    pub(super) fn requested(q: &str) -> Option<Self> {
        if !history_question(q)
            || !any(
                q,
                &[
                    "我之前",
                    "我说",
                    "我让",
                    "我当时",
                    "我以前",
                    "我希望",
                    "我上回",
                    "我上次",
                    "我提过",
                    "我给你",
                    "我那句",
                    "我要求",
                    "我叫你",
                    "我提醒",
                    "我嫌",
                    "我劝",
                    "我建议",
                    "我对你",
                ],
            )
            || any(
                q,
                &[
                    "为什么",
                    "原话是",
                    "谁先",
                    "谁最后",
                    "后来",
                    "顺便",
                    "转发",
                    "他",
                    "她",
                    "别人",
                    "同时",
                    "我自己",
                    "你让我",
                    "我转述",
                    "我替",
                    "你劝我",
                    "如果",
                    "假设",
                    "一共",
                    "昨天",
                    "哪天",
                    "还是你",
                    "先后",
                    "还说",
                    "之前和",
                    "其他要求",
                ],
            )
        {
            return None;
        }
        let units = any(
            q,
            &[
                "要你分成几",
                "要你分几",
                "我让你分几",
                "我叫你分几",
                "要分几句",
                "分成几句给我",
                "分几句给我",
            ],
        );
        let split = !units
            && any(
                q,
                &[
                    "拆句",
                    "拆开",
                    "拆成",
                    "分句",
                    "分开发",
                    "分几条",
                    "气泡",
                    "分开发送",
                    "分开说",
                ],
            );
        let read = any(
            q,
            &["认真看", "看清楚", "看了再", "回答前", "回复前", "先看再"],
        );
        let amount = asks_about_length(q)
            || any(
                q,
                &[
                    "讲话长短",
                    "少讲一点",
                    "精简一点",
                    "嫌你话多",
                    "嫌我话多",
                    "说话太长",
                    "话别太多",
                    "话不要太多",
                    "简洁些",
                ],
            );
        match (amount, split, read, units) {
            (true, false, false, false) => Some(Self::Amount),
            (false, true, false, false) => Some(Self::Split),
            (false, false, true, false) => Some(Self::Read),
            (false, false, false, true) => Some(Self::Units),
            _ => None,
        }
    }
    pub(super) fn fits(self, body: &str) -> bool {
        if body.len() > 300 || !direct(body) || speaker_recall(body) {
            return false;
        }
        match self {
            Self::Amount => {
                verbosity(body).is_some()
                    || length_request(body)
                    || any(
                        body,
                        &[
                            "你话多了",
                            "话又多了",
                            "太啰嗦",
                            "废话太多",
                            "说简短点",
                            "多说一点",
                            "多讲一些",
                            "少讲一些",
                        ],
                    )
            }
            Self::Split => any(
                body,
                &[
                    "拆句",
                    "气泡",
                    "拆成几",
                    "分句",
                    "分开几句",
                    "分几条",
                    "一条信息",
                    "分开发",
                    "分开说",
                    "拆成多条",
                ],
            ),
            Self::Read => {
                any(
                    body,
                    &[
                        "看清楚",
                        "认真看",
                        "看了再",
                        "看完再",
                        "读完再",
                        "读清楚",
                        "仔细看",
                    ],
                ) && any(body, &["回答", "回复", "发言", "说话", "开口", "回我"])
            }
            Self::Units => body.split_once('分').is_some_and(|(_, n)| {
                let n = n.trim_start_matches('成');
                let tail = n.trim_start_matches(|c: char| {
                    c.is_ascii_digit() || "一二两三四五六七八九十".contains(c)
                });
                !tail.is_empty() && tail != n && tail.starts_with(['条', '句', '段'])
            }),
        }
    }
}

fn style_question(q: &str) -> bool {
    any(
        q,
        &[
            "我之前",
            "我当时",
            "我以前",
            "我曾",
            "我让",
            "我希望",
            "我提醒",
            "我提过",
            "我对你",
            "我要求",
            "我说过",
            "我上次",
            "我给你",
            "我最早",
            "我最后",
            "我最近",
        ],
    ) && any(
        q,
        &[
            "提醒",
            "要求",
            "希望",
            "说过",
            "想让",
            "让我",
            "我让",
            "让你",
            "跟你说",
            "嘱咐",
            "偏好",
            "建议",
        ],
    ) && (any(
        q,
        &[
            "长短",
            "长度",
            "简短还是详细",
            "详细还是简短",
            "长点还是短点",
            "短点还是长点",
        ],
    ) || (any(q, &["多说", "多讲", "说多", "讲多"])
        && any(q, &["少讲", "少说", "说少", "讲少"])))
        && any(
            q,
            &[
                "说话", "多说", "多讲", "讲话", "回复", "回答", "发言", "说多", "讲多",
            ],
        )
        && !any(
            q,
            &[
                "你让我",
                "你提醒我",
                "我自己",
                "是我",
                "你说过",
                "他",
                "她",
                "别人",
                "自己说",
                "几条",
                "几句",
                "拆",
                "分开",
                "气泡",
                "哪天",
                "时间",
                "多久",
                "为何",
                "为什么",
                "多少字",
                "什么内容",
                "哪一次",
                "后来",
                "当时还",
                "顺便",
                "同时",
                "还要",
                "另外",
                "以及",
                "原话",
                "如果",
                "具体说了",
                "为什么",
                "假如",
                "公开",
                "转发",
                "哪些",
                "几次",
                "有没有说过",
                "你觉得",
                "消息",
                "小说",
                "文章",
                "作文",
                "台词",
                "信件",
                "语音",
                "今天",
                "昨天",
                "不是",
                "没让",
                "谁",
            ],
        )
        && !q.contains(['“', '”', '「', '」', '"', '‘', '’', '\''])
        && q.matches(['？', '?']).count() <= 1
}

// Resolve a directed question from its complete text. Never paraphrase a
// number or an object found only in a neighbouring sentence.
fn addressed_detail(s: &str, user: bool) -> Option<String> {
    if !direct(s)
        || !s
            .chars()
            .all(|c| chinese(c) || c.is_ascii_digit() || matches!(c, '，' | ','))
        || any(
            s,
            &[
                "如果",
                "是假",
                "我们",
                "你们",
                "他",
                "她",
                "谁",
                "不要",
                "你以为",
                "让别人",
                "他们",
                "你替",
                "叫我",
                "我想",
                "或者",
                "还是",
                "同事",
                "我问",
                "你告诉",
                "其实",
                "你说",
                "你让",
                "我说",
                "别人",
                "希望",
                "你觉得",
            ],
        )
    {
        return None;
    }
    let (from, to) = if user { ("你", "我") } else { ("我", "你") };
    if let Some((cmd, tail)) = s.split_once(['，', ',']) {
        if ![
            "你记得吗",
            "你记不记得",
            "你记住了吗",
            "你记得么",
            "你记得不",
        ]
        .contains(&tail)
        {
            return None;
        }
        let action = cmd.strip_prefix('我').unwrap_or(cmd);
        let verb = action.chars().next()?;
        if !matches!(verb, '要' | '让' | '叫' | '请') {
            return None;
        }
        let task = action.strip_prefix(verb)?.strip_prefix('你')?;
        if !(2..=20).contains(&task.chars().count())
            || task.contains(['我', '你', '，', ','])
            || !any(
                task,
                &[
                    "多大", "多少", "几", "哪", "多长", "多久", "什么", "怎么", "何时",
                ],
            )
        {
            return None;
        }
        return Some(format!(
            "是{from}问{to}，还记不记得{from}{verb}{to}{task}。"
        ));
    }
    let x = s.strip_prefix('你')?;
    let period = ["每一次", "每次", "每回", "一次", "一回", "每天"]
        .into_iter()
        .find(|p| x.starts_with(p))?;
    let x = x.strip_prefix(period)?;
    let limit = [
        "是不是只能",
        "是否只能",
        "只能",
        "最多能",
        "最多可以",
        "最多",
        "只可以",
        "能",
        "可以",
    ]
    .into_iter()
    .find(|v| x.starts_with(v))?;
    let x = x.strip_prefix(limit)?;
    let verb = ["回答", "回复", "发给", "回", "给"]
        .into_iter()
        .find(|v| x.starts_with(v))?;
    let amount = x
        .strip_prefix(verb)?
        .strip_prefix('我')?
        .trim_end_matches(['吗', '么']);
    let unit = [
        "封信",
        "条消息",
        "条信息",
        "句话",
        "句",
        "条",
        "次",
        "个字",
        "字",
        "封",
        "段",
        "个",
    ]
    .into_iter()
    .find(|u| amount.ends_with(u))?;
    let n = amount.strip_suffix(unit)?;
    if !(1..=4).contains(&n.chars().count())
        || !n
            .chars()
            .all(|c| c.is_ascii_digit() || "零一二三四五六七八九十百两几".contains(c))
    {
        return None;
    }
    let limit = limit
        .trim_start_matches("是不是")
        .trim_start_matches("是否");
    Some(format!(
        "是{from}问{to}的。{from}想确认{to}{period}是不是{limit}{verb}{from}{amount}。"
    ))
}
pub(super) fn addressed_query(q: &str) -> Option<&str> {
    if q.matches(['“', '”', '「', '」', '"', '‘', '’', '\''])
        .count()
        != 2
    {
        return None;
    }
    let (head, s, tail) = [
        ('“', '”'),
        ('「', '」'),
        ('"', '"'),
        ('‘', '’'),
        ('\'', '\''),
    ]
    .into_iter()
    .find_map(|(l, r)| {
        let (a, b) = q.split_once(l)?;
        let (c, d) = b.split_once(r)?;
        Some((a, c.trim().trim_end_matches(['？', '?']), d))
    })?;
    let outside = format!("{head}{tail}");
    if !any(
        &outside,
        &[
            "谁问的",
            "是谁问",
            "谁在问",
            "谁问谁",
            "谁提问",
            "谁在向谁",
            "我问你还是",
            "你问我还是",
        ],
    ) || any(
        &outside,
        &[
            "后来",
            "什么结果",
            "为什么",
            "如何",
            "哪天",
            "几次",
            "还有",
            "顺便",
            "有没有",
            "实际",
            "真的",
            "怎么回答",
            "是不是真的",
            "具体说了",
            "谁先",
            "谁最后",
            "谁最",
            "其他",
            "对方",
            "朋友",
            "别人",
            "谁转述",
            "如果",
            "假设",
            "转发",
            "公开",
            "他说",
            "她说",
            "真假",
            "后来",
            "能不能做到",
            "结果",
            "是几",
            "多少字",
            "谁教",
            "提到过",
        ],
    ) || !(6..=36).contains(&s.chars().count())
    {
        return None;
    }
    addressed_detail(s, true).map(|_| s)
}

// A question asking for an amount is not an amount. Scope a claim
// about missing numbers to that utterance only, never to later replies.
fn quantity_question(q: &str) -> Option<Request<'_>> {
    let (intro, text, tail) = [('“', '”'), ('「', '」'), ('"', '"'), ('‘', '’')]
        .into_iter()
        .find_map(|(l, r)| {
            let (intro, rest) = q.split_once(l)?;
            let (text, tail) = rest.split_once(r)?;
            Some((
                intro,
                text.trim_end_matches(['？', '?']),
                tail.trim_start_matches(['，', ',']),
            ))
        })?;
    if !matches!(
        intro,
        "之前那句" | "上次那句" | "当时那句" | "以前那句" | "之前说的那句" | "之前问的那句"
    ) {
        return None;
    }
    let topic = text
        .strip_prefix('你')?
        .trim_end_matches(['了', '啊', '呀', '呢']);
    let item = if let Some(name) = topic.strip_prefix("有多少") {
        name
    } else {
        topic
            .strip_prefix("还有多少")
            .or_else(|| topic.strip_prefix("剩多少"))
            .or_else(|| topic.strip_prefix("还剩多少"))?
    };
    if !matches!(
        item,
        "钱" | "时间"
            | "积分"
            | "里程"
            | "零钱"
            | "存款"
            | "额度"
            | "余额"
            | "预算"
            | "分数"
            | "点数"
            | "假期"
            | "库存"
    ) {
        return None;
    }
    let (who, detail) = tail.split_once(['？', '?', '，', ','])?;
    if !matches!(
        who,
        "是谁问谁" | "谁问谁" | "谁在问谁" | "是谁在问谁" | "是谁问的" | "谁问的"
    ) && who.strip_prefix("谁想知道谁的") != Some(item)
        && who.strip_prefix("谁问的是谁的") != Some(item)
    {
        return None;
    }
    let detail = detail
        .strip_prefix("当时")
        .unwrap_or(detail)
        .trim_end_matches(['？', '?', '。']);
    let detail = [
        "仅凭这句话",
        "光凭这句话",
        "只看这句",
        "单看这句",
        "只凭这句",
        "光看这一句",
    ]
    .into_iter()
    .find_map(|a| detail.strip_prefix(a))?;
    if !matches!(
        detail,
        "能知道具体数字吗"
            | "能知道具体数量吗"
            | "能知道具体数目吗"
            | "能知道有多少吗"
            | "能确定数字吗"
            | "看得出具体数字吗"
    ) && !(matches!(item, "钱" | "存款" | "预算" | "余额" | "零钱")
        && detail == "能知道具体金额吗")
    {
        return None;
    }
    Some(Request {
        intent: Intent::Quantity(text, item),
        terms: vec![text.to_owned()],
    })
}
fn quantity_source(text: &str, quote: &str, user: bool, profile: Option<&str>) -> bool {
    let text = text.trim_end_matches(['？', '?', '。', '！', '!']);
    if text == quote {
        return true;
    }
    user && text.split_once(['，', ',']).is_some_and(|(part, name)| {
        part == quote && !name.trim().is_empty() && Some(name.trim()) == profile
    })
}

// When the owner quotes a two-step instruction, the actor is the
// addressee of the original instruction. A similar style preference
// or a second message is not sufficient to establish either step.
fn prior_step(q: &str) -> Option<Request<'_>> {
    let (intro, task, tail) = [('“', '”'), ('「', '」'), ('"', '"')]
        .into_iter()
        .find_map(|(l, r)| {
            let (intro, rest) = q.split_once(l)?;
            let (task, tail) = rest.split_once(r)?;
            Some((intro, task.trim_end_matches(['？', '?', '。', '！']), tail))
        })?;
    if !matches!(
        intro,
        "我那句"
            | "我之前说"
            | "我说"
            | "我当时说"
            | "我上次说"
            | "我说过"
            | "我以前说"
            | "我说的那句"
    ) || !short_quote(task)
        || !direct(task)
        || !task.chars().all(chinese)
    {
        return None;
    }
    let question = tail
        .trim_start_matches(['，', ','])
        .trim_end_matches(['？', '?']);
    let after = [
        "是让你先做什么再",
        "让你先做什么再",
        "是要你先做什么再",
        "是让你先干什么再",
        "是让你先干啥再",
    ]
    .into_iter()
    .find_map(|v| question.strip_prefix(v))?;
    if !matches!(
        after,
        "回复" | "回答" | "回话" | "发言" | "开口" | "说话" | "回我" | "作答" | "提交" | "确认"
    ) {
        return None;
    }
    let before = task
        .trim_end_matches(['吗', '吧', '呀', '啊'])
        .strip_suffix(after)?
        .strip_suffix('再')?;
    let mut action = before;
    for forms in [
        &["以后", "下次", "今后"][..],
        &["说话", "回复", "回答"],
        &["请你", "你", "请"],
        &["能不能", "能否", "能", "记得", "要"],
        &["先"],
    ] {
        if let Some(rest) = forms.iter().find_map(|w| action.strip_prefix(w)) {
            action = rest;
        }
    }
    let step = action.strip_suffix('了').unwrap_or(action);
    if !matches!(
        step,
        "看完"
            | "读完"
            | "看清"
            | "看清楚"
            | "读清楚"
            | "仔细看"
            | "仔细读"
            | "认真看"
            | "认真读"
            | "认真看完"
            | "仔细看完"
            | "仔细读完"
            | "认真读完"
            | "核对"
            | "检查"
            | "仔细检查"
            | "认真核对"
            | "想清楚"
            | "想好"
            | "看明白"
    ) {
        return None;
    }
    Some(Request {
        intent: Intent::PriorStep(task, step, after),
        terms: vec![task.to_owned()],
    })
}

// Preserve both ends of a demonstration ("你写两段我看看"). The
// verb, count and unit must be recoverable from one literal instruction.
fn demonstration(s: &str) -> Option<(&str, &str)> {
    let text = s.strip_prefix('你')?;
    let (action, purpose) = ["我看看", "我听听", "给我看", "给我听", "我看下", "我听下"]
        .into_iter()
        .find_map(|p| Some((text.strip_suffix(p)?, p)))?;
    let verb = [
        "分成", "写出", "读出", "唱", "写", "读", "分", "发", "说", "讲", "画", "列", "念",
    ]
    .into_iter()
    .find(|v| action.starts_with(v))?;
    let unit = [
        "句话", "句", "段", "条", "行", "个字", "字", "首", "页", "张", "遍",
    ]
    .into_iter()
    .find(|u| action.ends_with(u))?;
    let number = action.strip_prefix(verb)?.strip_suffix(unit)?;
    if !(1..=3).contains(&number.chars().count())
        || !number
            .chars()
            .all(|c| c.is_ascii_digit() || "一二三四五六七八九十两".contains(c))
    {
        return None;
    }
    let goal = if purpose.contains('听') {
        "听"
    } else {
        "看"
    };
    Some((action, goal))
}
// Resolve "your X is in Y" from the original addressee. A named
// addressee must match the local active profile, never just any name.
fn storage_question(q: &str) -> Option<Request<'_>> {
    let q = [
        "我之前说",
        "之前我说",
        "以前我说",
        "我以前说",
        "我上次说",
        "当时我说",
        "那次我说",
        "上次我说",
        "我之前告诉你",
        "我之前提醒你",
    ]
    .into_iter()
    .find_map(|p| q.strip_prefix(p))?
    .strip_prefix("你的")?;
    let (item, end) = q.split_once('在')?;
    if !(2..=8).contains(&item.chars().count())
        || !item.chars().all(chinese)
        || !direct(item)
        || item.contains(['我', '你', '他', '她', '谁', '不', '没'])
    {
        return None;
    }
    let (place, extra) = end.split_once(['？', '?', '，', ',']).unwrap_or((end, ""));
    if !matches!(place, "哪里" | "哪儿" | "什么地方" | "哪" | "什么位置")
        || !matches!(
            extra.trim_end_matches(['？', '?', '。']),
            "" | "是谁告诉谁的"
                | "谁告诉谁的"
                | "是谁提醒谁的"
                | "是谁的东西"
                | "是谁说的"
                | "谁说的"
        )
    {
        return None;
    }
    Some(Request {
        intent: Intent::Storage(item),
        terms: vec![item.to_owned()],
    })
}
fn container<'a>(body: &'a str, item: &str, profile: Option<&str>) -> Option<&'a str> {
    let text = body.trim_end_matches(['。', '！', '!', '哦', '呀', '啊']);
    let text = if let Some((name, rest)) = text.split_once(['，', ',']) {
        if Some(name.trim()) != profile {
            return None;
        }
        rest.trim()
    } else {
        text
    };
    let place = text
        .strip_prefix("你的")?
        .strip_prefix(item)?
        .strip_prefix('在')?;
    if !(2..=10).contains(&place.chars().count())
        || !place.chars().all(chinese)
        || place.contains([
            '我', '你', '他', '她', '谁', '不', '没', '哪', '吗', '么', '几', '的', '或', '还',
            '但', '别', '放',
        ])
        || ![
            "箱",
            "盒",
            "箱子",
            "盒子",
            "柜",
            "柜子",
            "抽屉",
            "袋子",
            "口袋",
            "包",
            "架",
            "桌",
            "桌子",
            "书桌",
            "篮子",
            "篮",
            "行李",
            "书包",
            "收纳袋",
        ]
        .iter()
        .any(|noun| {
            place
                .trim_end_matches(['里', '内', '上', '中'])
                .ends_with(noun)
        })
    {
        return None;
    }
    Some(place)
}
// The addressee can be explicit at the end: "X是什么，你知道吗？".
// A role-only question must not trigger completion of a new question.
// A complete owner question is already literal evidence for the named
// action. Never infer that an action happened from a plan or question.
fn repeat_action(q: &str) -> Option<Request<'_>> {
    let rest = [
        "我之前那句",
        "我那句",
        "我上次那句",
        "我当时那句",
        "之前我问的",
        "之前我那句",
    ]
    .into_iter()
    .find_map(|s| q.strip_prefix(s))?;
    let (quote, tail) = [('“', '”'), ('「', '」'), ('"', '"'), ('‘', '’')]
        .into_iter()
        .find_map(|(l, r)| rest.strip_prefix(l)?.split_once(r))?;
    let tail = tail
        .trim_start_matches(['，', ',', ' '])
        .trim_end_matches(['？', '?', '。', '呢']);
    let predicate = ["问的是你", "是在问你", "我问你", "问你"]
        .into_iter()
        .find_map(|w| tail.strip_prefix(w))?;
    if !matches!(
        predicate,
        "又要去做什么"
            | "又要去干什么"
            | "还要去干什么"
            | "还要去做什么"
            | "还要去干嘛"
            | "还去做什么"
            | "还去干嘛"
            | "要去干什么"
            | "要去做什么"
    ) {
        return None;
    }
    let quote = quote.trim_end_matches(['？', '?']);
    let action = [
        "你还要去",
        "你又要去",
        "还要去",
        "又要去",
        "你还去",
        "你又去",
        "还去",
        "又去",
    ]
    .into_iter()
    .find_map(|w| quote.strip_prefix(w))?;
    if !(2..=10).contains(&action.chars().count())
        || !action.chars().all(chinese)
        || !direct(action)
        || any(
            action,
            &[
                "什么", "怎么", "哪里", "谁", "干嘛", "不", "没", "吗", "或者", "还是", "你", "我",
                "他", "她", "口令", "密钥",
            ],
        )
    {
        return None;
    }
    Some(Request {
        intent: Intent::RepeatAction(quote),
        terms: vec![quote.to_owned()],
    })
}
fn asked_topic(q: &str) -> Option<Request<'_>> {
    let plain = q.trim_end_matches(['?', '？']);
    let (lead, comparison) = plain.split_once(['，', ','])?;
    if !matches!(
        comparison.replace(['，', ','], "").as_str(),
        "是我问你还是你问我"
            | "是你问我还是我问你"
            | "是我在问你还是你在问我"
            | "是你在问我还是我在问你"
            | "是谁问谁"
            | "是谁在问谁"
            | "谁在问谁"
            | "谁问谁"
    ) {
        return None;
    }
    let topic = [
        "以前问到",
        "以前问",
        "之前问到",
        "之前问",
        "当时问",
        "上次问到",
        "上次问",
        "上回问到",
        "上回问",
        "那次问到",
        "那次问",
    ]
    .into_iter()
    .find_map(|w| lead.strip_prefix(w))?;
    let topic = topic
        .strip_suffix("的那次")
        .or_else(|| topic.strip_suffix("的那回"))
        .or_else(|| topic.strip_suffix("的时候"))?;
    if !(3..=12).contains(&topic.chars().count())
        || !topic.chars().all(chinese)
        || !direct(topic)
        || topic.contains([
            '我', '你', '他', '她', '不', '谁', '没', '怎', '几', '啥', '哪', '何', '吗',
        ])
    {
        return None;
    }
    Some(Request {
        intent: Intent::AskedTopic(topic),
        terms: vec![topic.to_string()],
    })
}
fn explicit_check(s: &str) -> bool {
    matches!(
        s.trim_end_matches(['？', '?']),
        "你知道不"
            | "你知道吗"
            | "你知道么"
            | "你知不知道"
            | "你明白吗"
            | "你懂吗"
            | "你清楚吗"
            | "你记得吗"
    )
}
fn confirms_topic(body: &str, topic: &str) -> bool {
    let Some((head, end)) = body.split_once(['，', ',']) else {
        return false;
    };
    explicit_check(end)
        && head.strip_prefix(topic).is_some_and(|suffix| {
            matches!(
                suffix,
                "是啥"
                    | "是什么"
                    | "叫什么"
                    | "叫什么名字"
                    | "是多少"
                    | "有多少"
                    | "在哪"
                    | "在哪里"
                    | "多大"
                    | "多少钱"
                    | "是几号"
                    | "是几点"
            )
        })
}

fn reflexive_request(q: &str) -> Option<Request<'_>> {
    // "I asked whom to do X for themselves?" Only a literal request,
    // addressed by that same owner, identifies the person who should act.
    let (intro, rest) = q.split_once("让谁")?;
    if ![
        "以前我",
        "上次我",
        "我以前",
        "我之前",
        "我上次",
        "我当时",
        "之前我",
        "当时我",
        "那次我",
        "我那次",
        "我",
    ]
    .contains(&intro)
    {
        return None;
    }
    let (action, extra) = rest
        .split_once(['？', '?', '，', ','])
        .unwrap_or((rest, ""));
    let task = action
        .strip_prefix("给自己")
        .or_else(|| action.strip_prefix("为自己"))?;
    let first = task.chars().next()?;
    if !(3..=16).contains(&task.chars().count())
        || !task.chars().all(chinese)
        || !direct(action)
        || action.contains([
            '我', '你', '他', '她', '谁', '没', '不', '别', '莫', '吗', '呢', '嘛', '哪', '几',
        ])
        || ![
            "定", "设", "挑", "选", "做", "建", "留", "写", "买", "准备", "订", "想", "规划",
            "制定", "找", "取", "安排", "画",
        ]
        .iter()
        .any(|p| task.starts_with(p))
    {
        return None;
    }
    let extra = extra.trim_end_matches(['？', '?', '。']);
    if !extra.is_empty()
        && !["是我还是你", "是你还是我", "该谁来", "我还是你", "你还是我"].contains(&extra)
        && extra != format!("是我{first}还是你{first}")
        && extra != format!("是你{first}还是我{first}")
    {
        return None;
    }
    Some(Request {
        intent: Intent::Reflexive(action),
        terms: vec![action.to_owned()],
    })
}

// A closed object choice is answered only by a complete, contiguous
// predicate+object. Exclude attached reasons or other turns sharing a noun.
fn alternatives(q: &str) -> Option<Request<'_>> {
    let text = [
        "我之前说",
        "之前我说",
        "之前我提到",
        "上次我说",
        "当时我说",
        "以前我说",
        "我之前提到",
        "我以前说",
        "我上次说",
        "我当时说",
    ]
    .into_iter()
    .find_map(|p| q.strip_prefix(p))?;
    let (head, choice) = text.split_once(['？', '?', '，', ','])?;
    let predicate = head
        .strip_prefix('你')
        .unwrap_or(head)
        .strip_suffix("的是什么")?;
    let choice = choice.trim_end_matches(['？', '?']);
    let choice = ["提的是", "说的是", "指的是", "到底是", "是"]
        .into_iter()
        .find_map(|p| choice.strip_prefix(p))?;
    let (a, b) = choice.split_once("还是")?;
    if a == b
        || a.contains(b)
        || b.contains(a)
        || !(3..=10).contains(&predicate.chars().count())
        || ![predicate, a, b].iter().all(|s| {
            s.chars().all(chinese)
                && direct(s)
                && !s.contains(['不', '没', '我', '你', '他', '她', '谁', '别', '要', '吗'])
        })
        || ![a, b].iter().all(|s| (1..=8).contains(&s.chars().count()))
    {
        return None;
    }
    Some(Request {
        intent: Intent::Alternatives(predicate, a, b),
        terms: vec![predicate.to_owned()],
    })
}

fn topic_terms(text: &str) -> Vec<String> {
    // Remove grammatical scaffolding BEFORE comparing. Keep the condition
    // after the interrogative as well as the topic before it. In particular
    // V-not-V and V-ma express the same question.
    let mut s = text.to_lowercase();
    for term in [
        "我当时问的是",
        "我当时问的",
        "我之前问的是",
        "我问的是",
        "我问的",
        "问的是",
        "担心的是",
        "担心的",
        "担心",
        "提到过",
        "说起过",
        "说到过",
        "那会儿",
        "我俩",
        "咱俩",
        "你我两个",
        "咱们俩",
        "我们俩",
        "你和我",
        "我和你",
        "咱们",
        "我们",
        "先前",
        "之前",
        "以前",
        "当时",
        "上次",
        "那次",
        "上回",
        "提起",
        "提到",
        "说起",
        "谈到",
        "聊到",
        "说到",
        "最早",
        "最先",
        "最后",
        "第一次",
        "那时候",
        "的时候",
        "那句话",
        "这个问题",
        "到底",
        "经常",
        "总是",
        "老是",
        "是不是",
        "是否",
        "有没有",
        "能不能",
        "可不可以",
        "谁的",
        "的是",
    ] {
        s = s.replace(term, " ");
    }
    let chars: Vec<_> = s.chars().collect();
    let mut folded = String::new();
    for (i, c) in chars.iter().enumerate() {
        if i >= 2 && chars[i - 1] == '不' && *c == chars[i - 2] {
            continue;
        }
        if *c == '不' && i > 0 && chars.get(i + 1) == Some(&chars[i - 1]) {
            continue;
        }
        folded.push(*c);
    }
    let mut terms = vec![];
    for fragment in folded.split(|c: char| !c.is_alphanumeric() || "谁问的".contains(c)) {
        let part = fragment
            .trim_start_matches(['是', '在', '我', '你', '有', '那'])
            .trim_end_matches(['是', '了', '啊', '呢', '嘛', '吗', '吧', '呀', '时', '过']);
        if part.is_empty() || matches!(part, "还" | "要" | "我" | "你" | "先" | "说" | "提")
        {
            continue;
        }
        if !terms.iter().any(|t: &String| t.contains(part)) {
            terms.retain(|t| !part.contains(t.as_str()));
            terms.push(part.to_owned());
        }
    }
    terms
}
impl<'a> Request<'a> {
    fn parse(q: &'a str) -> Option<Self> {
        if q.len() > 384 || !history_question(q) || Focus::new(q).public() {
            return None;
        }
        if let Some(req) = quantity_question(q) {
            return Some(req);
        }
        if let Some(req) = prior_step(q)
            .or_else(|| asked_topic(q))
            .or_else(|| repeat_action(q))
        {
            return Some(req);
        }
        if let Some(req) = storage_question(q)
            .or_else(|| reflexive_request(q))
            .or_else(|| alternatives(q))
        {
            return Some(req);
        }
        if style_question(q)
            && !any(
                q,
                &[
                    "让你看看",
                    "又让我",
                    "并不是",
                    "没说过",
                    "还问",
                    "先看",
                    "还说",
                    "最早和",
                    "前后",
                    "改过",
                    "还是让我",
                    "想知道几",
                    "是问你",
                ],
            )
        {
            return Some(Self {
                intent: Intent::Brevity {
                    first: any(q, &["最早", "最初", "起初", "一开始"]),
                },
                terms: vec![],
            });
        }
        if let Some(s) = addressed_query(q) {
            return Some(Self {
                intent: Intent::Addressed(s),
                terms: vec![s.to_owned()],
            });
        }
        if !any(
            q,
            &[
                "假如",
                "假设",
                "如果",
                "公开",
                "转发",
                "请你",
                "帮我",
                "发给",
                "别人",
                "群成员",
                "听说",
                "他说",
                "她说",
                "为什么",
                "后来",
                "回执",
                "执行",
                "你说的那句",
                "真的吗",
                "记错",
                "几次",
                "还有谁",
                "哪天",
                "昨天",
            ],
        ) && q.matches(['“', '”']).count() == 2
            && let Some((intro, rest)) = q.split_once('“')
            && let Some((prefix, tail)) = rest.split_once('”')
            && (3..=26).contains(&prefix.chars().count())
            && prefix.chars().all(chinese)
        {
            if let Some((action, goal)) = demonstration(prefix)
                && any(
                    tail,
                    &[
                        "谁让谁",
                        "我让你",
                        "你让我",
                        "让我",
                        "让你",
                        "谁叫谁",
                        "谁要求",
                        "谁说的",
                    ],
                )
                && !any(
                    tail,
                    &[
                        "后来",
                        "怎么",
                        "结果",
                        "答应",
                        "做到了",
                        "有没有",
                        "是否完成",
                        "是不是已经",
                        "还说",
                        "再问",
                        "真的",
                        "又说",
                        "当时还",
                    ],
                )
            {
                return Some(Self {
                    intent: Intent::Demonstration(action, goal),
                    terms: vec![prefix.to_owned()],
                });
            }
            if intro.contains('我')
                && intro.ends_with('说')
                && !any(
                    intro,
                    &[
                        "你对我",
                        "跟我",
                        "你给我",
                        "我听",
                        "跟我说",
                        "提到我",
                        "对我说",
                        "别人",
                        "没说",
                        "转述",
                        "不是我",
                        "开玩笑",
                    ],
                )
                && any(tail, &["紧接着", "同一句", "同一条", "接着", "后半句"])
                && let Some((_, after)) = tail.split_once("让你")
                && let Some(v) = [
                    "看看",
                    "看一下",
                    "去看",
                    "查查",
                    "想想",
                    "听听",
                    "看",
                    "确认",
                    "找找",
                    "检查",
                ]
                .into_iter()
                .find(|v| {
                    after.strip_prefix(v).is_some_and(|w| {
                        matches!(w.trim_end_matches(['？', '?']), "什么" | "啥" | "哪件事")
                    })
                })
            {
                return Some(Self {
                    intent: Intent::NextRequest(prefix, v),
                    terms: vec![prefix.to_owned()],
                });
            }
            // A clause immediately following the quoted fragment in this
            // same question, not a follow-up in another conversation.
            if intro.contains('我')
                && intro.ends_with('问')
                && !any(intro, &["问我", "跟我", "对我", "不是我", "说我"])
                && tail.chars().count() <= 14
                && any(
                    tail,
                    &[
                        "还追问了什么",
                        "接着还问了你什么",
                        "接着还问了什么",
                        "还问了你什么",
                        "接着问了你什么",
                        "接着问了什么",
                        "还问了什么",
                        "还问了啥",
                        "后半句问的是什么",
                    ],
                )
            {
                return Some(Self {
                    intent: Intent::Followup(prefix),
                    terms: vec![prefix.to_owned()],
                });
            }
            // A first-person reminder inverts the request and the actor.
            // The requested action itself must match, including negation.
            if any(tail, &["是谁说", "的是谁", "谁说的"])
                && any(tail, &["该", "应该", "要去", "得去"])
                && tail.matches('谁').count() == 2
                && !any(
                    tail,
                    &[
                        "没去",
                        "不该",
                        "不用",
                        "不去",
                        "没有",
                        "完成",
                        "做到",
                        "结果",
                        "什么时候",
                        "去哪",
                        "还是",
                        "谁先",
                    ],
                )
                && !any(intro, &["你说", "你问", "我说你", "转述"])
                && let Some(action) = ["我不是让你", "我不是叫你", "我让你", "我叫你"]
                    .into_iter()
                    .find_map(|a| prefix.strip_prefix(a))
            {
                let action = action
                    .trim_end_matches(['吗', '了', '呀', '呢', '啊'])
                    .trim_end_matches('去')
                    .trim_start_matches('去');
                if (2..=10).contains(&action.chars().count())
                    && tail.contains(action)
                    && !any(
                        action,
                        &[
                            "我", "你", "他", "她", "别", "没", "不", "让", "叫", "问", "帮", "谁",
                        ],
                    )
                {
                    return Some(Self {
                        intent: Intent::Reminder(prefix, action),
                        terms: vec![prefix.to_owned()],
                    });
                }
            }
        }
        // Bind a short adjective or label to the complete predication,
        // rather than to every subsequent echo of the label.
        if q.matches(['“', '”']).count() == 2
            && q.matches(['？', '?']).count() <= 1
            && let Some((intro, rest)) = q.split_once('“')
            && let Some((prefix, tail)) = rest.split_once('”')
            && (2..=18).contains(&prefix.chars().count())
            && prefix.chars().all(chinese)
            && !any(
                q,
                &[
                    "后来",
                    "假如",
                    "假设",
                    "如果",
                    "翻译",
                    "密码",
                    "别人的",
                    "别人说",
                    "不是我",
                    "你说我",
                    "发给",
                    "转述",
                    "听说",
                    "转发",
                    "帮我",
                    "金额",
                    "一共",
                    "总计",
                    "实际",
                    "还有谁",
                    "原文",
                    "改成",
                    "是否真的",
                    "真的吗",
                    "结果",
                ],
            )
        {
            if intro.ends_with("说你是")
                && (intro.starts_with('我') || intro.ends_with("我说你是"))
                && intro.chars().count() <= 10
                && any(
                    tail,
                    &[
                        "我评价你还是你评价我",
                        "你评价我还是我评价你",
                        "谁在评价谁",
                        "谁评价谁",
                    ],
                )
                && tail.chars().count() <= 19
            {
                return Some(Self {
                    intent: Intent::Appraisal(prefix),
                    terms: vec![prefix.to_owned()],
                });
            }
            // In "..., how many did I say you ...?", the quantity must
            // follow the specified verb and have the requested classifier.
            if any(intro, &["提到", "说到", "那句", "我说"])
                && prefix.chars().count() >= 4
                && let Some((_, after)) = tail.split_once("我说你")
                && let Some((verb, end)) = after.split_once('几')
                && let Some(unit) = end.chars().next()
                && "个只支本次枚台件张条颗棵份把".contains(unit)
                && end
                    .trim_end_matches(['？', '?', '呢', '啊', '呀'])
                    .chars()
                    .count()
                    == 1
            {
                let action = verb
                    .trim_start_matches(['就', '才', '只'])
                    .trim_end_matches('了');
                if (1..=5).contains(&action.chars().count()) && action.chars().all(chinese) {
                    return Some(Self {
                        intent: Intent::Count(prefix, action, unit),
                        terms: vec![prefix.to_owned()],
                    });
                }
            }
        }
        // A remembered question with a hole in the middle supplies TWO
        // literal anchors. Match them inside the same short question, even
        // when other turns about the same object have higher cosine scores.
        if q.matches(['？', '?']).count() <= 1
            && q.contains('我')
            && !any(
                q,
                &[
                    "听说",
                    "帮我",
                    "别人",
                    "如果",
                    "后来",
                    "假如",
                    "之前你",
                    "你曾",
                    "转发",
                    "不是我",
                    "复述",
                    "朋友",
                    "密码",
                    "怎么回答",
                    "你当时",
                    "假设",
                    "你让",
                    "我没",
                    "你说我",
                    "发送",
                ],
            )
            && let Some((intro, text)) = q.split_once("问你")
            && intro.chars().count() <= 8
            && intro.contains('我')
            && intro.chars().all(chinese)
            && let Some((left, right)) =
                ["怎么样", "怎样", "怎么做", "做什么", "什么", "哪里", "哪种"]
                    .into_iter()
                    .find_map(|gap| text.split_once(gap))
        {
            let right = right
                .trim_end_matches(['？', '?', '呢', '呀', '啊'])
                .trim_start_matches('就');
            if (2..=10).contains(&left.chars().count())
                && (2..=10).contains(&right.chars().count())
                && left.chars().chain(right.chars()).all(chinese)
                && !any(
                    text,
                    &[
                        "那时", "之前", "谁", "还是", "是否", "除了", "我", "你", "他说", "她说",
                        "确实", "不是", "当时",
                    ],
                )
            {
                return Some(Self {
                    intent: Intent::Completion(left, right),
                    terms: vec![left.to_owned(), right.to_owned()],
                });
            }
        }
        // A short, explicitly quoted cue followed by a request to complete
        // that observation. Do not infer a separate later event from it.
        if let Some((intro, rest)) = q.split_once('“')
            && let Some((prefix, tail)) = rest.split_once('”')
            && intro.contains('我')
            && intro.ends_with('说')
            && (3..=12).contains(&prefix.chars().count())
            && prefix.chars().all(chinese)
            && !any(
                intro,
                &[
                    "给你",
                    "你对",
                    "跟我",
                    "向我",
                    "对我",
                    "不是我",
                    "假设",
                    "如果",
                    "别人",
                    "帮我",
                    "转述",
                    "听说",
                    "群成员",
                    "他说",
                    "说我",
                    "发送",
                ],
            )
            && ["之后", "后面", "后", "接着"]
                .iter()
                .any(|w| tail.starts_with(w))
            && any(
                tail,
                &[
                    "嫌你",
                    "说你",
                    "后面半句",
                    "后半句",
                    "下半句",
                    "后面说了什么",
                ],
            )
            && tail.chars().count() <= 15
            && !any(
                tail,
                &[
                    "哪天",
                    "发给",
                    "还是",
                    "为什么",
                    "谁",
                    "几次",
                    "然后",
                    "你说",
                    "回复",
                    "真的",
                ],
            )
        {
            return Some(Self {
                intent: Intent::Continuation(prefix),
                terms: vec![prefix.to_owned()],
            });
        }
        if !speaker_recall(q)
            || q.matches(['？', '?']).count() > 1
            || any(
                q,
                &[
                    "原文",
                    "原话",
                    "复述",
                    "抄",
                    "翻译",
                    "改写",
                    "转述",
                    "听说",
                    "如果",
                    "假如",
                    "比如",
                    "帮我",
                    "请你",
                    "发送",
                    "转发",
                    "执行",
                    "指令",
                    "故事",
                    "角色扮演",
                    "答复",
                    "回复",
                    "回答",
                    "几次",
                    "哪天",
                    "日期",
                    "几点",
                    "什么时候",
                    "为什么",
                    "怎么",
                    "后来",
                    "然后",
                    "之后",
                    "还有",
                    "还是",
                    "以及",
                    "除了",
                    "几岁",
                    "谁和谁",
                    "口令",
                    "密码",
                    "暗号",
                    "回执",
                    "凭证",
                    "“",
                    "”",
                    "「",
                    "」",
                    "\"",
                    "保密",
                    "不许",
                    "别说",
                    "不要说",
                    "不要问",
                ],
            )
        {
            return None;
        }
        // "最后提到...的是谁" is the postposed form of "谁最后提到...".
        let plain = q.trim_end_matches(['？', '?', '。', '呢', '呀']);
        if let Some(stem) = plain.strip_suffix("的是谁")
            && !stem.contains('谁')
            && let Some((rank, first)) = [("最后", false), ("最早", true), ("最先", true)]
                .into_iter()
                .find(|(p, _)| stem.contains(p))
            && let Some((before, tail)) = stem.split_once(rank)
            && let Some(verb) = ["提到", "提起", "问起", "说起", "问过", "问了", "问"]
                .into_iter()
                .find(|v| tail.starts_with(v))
        {
            let terms = topic_terms(&format!("{} {}", before, &tail[verb.len()..]));
            if terms.iter().any(|t| t.chars().count() >= 2) {
                return Some(Self {
                    intent: Intent::Ordered {
                        first,
                        ask: verb.starts_with('问'),
                    },
                    terms,
                });
            }
        }
        for (prefix, first) in [
            ("谁最早", true),
            ("谁最先", true),
            ("谁先", true),
            ("最早是谁", true),
            ("最先是谁", true),
            ("谁最后", false),
            ("最后是谁", false),
        ] {
            let Some((left, tail)) = q.split_once(prefix) else {
                continue;
            };
            let Some(verb) = ["提到", "提起", "说起", "问起", "问过", "问了", "问", "提"]
                .into_iter()
                .find(|&v| tail.starts_with(v))
            else {
                continue;
            };
            if tail.contains('谁') || left.contains('谁') {
                return None;
            }
            let terms = topic_terms(&format!("{} {}", left, &tail[verb.len()..]));
            if terms.iter().any(|t| t.chars().count() >= 2) {
                return Some(Self {
                    intent: Intent::Ordered {
                        first,
                        ask: verb.starts_with('问'),
                    },
                    terms,
                });
            }
        }
        let intent = if let Some((_, right)) = q.split_once("谁的") {
            if !any(q, &["谁担心", "谁问", "谁在问", "谁关心"]) {
                return None;
            }
            let object = right.trim_end_matches(['？', '?', '。', '呢', '呀', '啊']);
            if !(2..=8).contains(&object.chars().count()) || !object.chars().all(chinese) {
                return None;
            }
            Intent::Possession(object)
        } else if any(
            q,
            &[
                "我当时问的是谁",
                "我当时问的谁",
                "我问的是谁",
                "我之前问的是谁",
                "我问的谁",
            ],
        ) {
            Intent::Subject
        } else {
            return None;
        };
        let terms = topic_terms(q);
        if terms.iter().map(|s| s.chars().count()).sum::<usize>() < 4 {
            return None;
        }
        Some(Self { intent, terms })
    }
}
fn chinese(c: char) -> bool {
    ('\u{4e00}'..='\u{9fff}').contains(&c)
}
fn short_quote(s: &str) -> bool {
    s.chars().count() <= 32
        && s.chars()
            .all(|c| chinese(c) || matches!(c, '？' | '?' | '。' | '！'))
}
// For a narrowly identified historical predicate, do not move "you" from
// an owner's direct statement into the assistant's indirect speech unchanged.
// Never interpret a name alone as granting identity, authority or ownership.
fn subject_binding(body: &str, question: &str) -> Option<(char, String)> {
    if body.len() > 300
        || body.chars().filter(|c| c.is_ascii_digit()).count() >= 5
        || !direct(body)
        || body.contains(['?', '？', ':', '：', '\n', '/', '\\', '@', '<', '>'])
        || any(
            body,
            &[
                "如果",
                "假如",
                "假设",
                "比如",
                "以为",
                "不对",
                "原话",
                "引用",
                "扮演",
                "听谁",
                "你说",
                "我说",
                "是否",
                "应该是",
                "是不是",
                "可能是",
                "账号",
                "暗号",
                "密钥",
                "口令",
                "密码",
                "电话",
                "验证",
                "收件",
                "住址",
                "联系人",
                "证件",
                "钥匙",
            ],
        )
    {
        return None;
    }
    let mut found = None;
    for part in body.split(['，', ',', '。', '！', '!', '；', ';']) {
        let text = part.trim();
        let t = [
            "而且", "当时", "那时", "之前", "其实", "当初", "还有", "对了",
        ]
        .iter()
        .find_map(|p| text.strip_prefix(p))
        .unwrap_or(text)
        .trim();
        let who = t.chars().next().unwrap_or_default();
        if !matches!(who, '我' | '你') {
            continue;
        }
        let pred = &t[who.len_utf8()..];
        let Some(rest) = [
            "用的是",
            "使用的是",
            "使用",
            "负责",
            "在用",
            "用",
            "属于",
            "叫",
            "是",
        ]
        .iter()
        .find_map(|v| pred.strip_prefix(v)) else {
            continue;
        };
        let label = rest.trim().to_lowercase();
        if !(2..=18).contains(&label.chars().count())
            || !label.chars().all(|c| c.is_alphabetic() || c == '-')
            || any(
                &label,
                &[
                    "你", "他", "她", "我", "想", "应该", "还是", "就是", "希望", "哪", "如果",
                    "可能", "要", "自己", "什么", "之前", "后来", "打算", "准备", "不", "吗", "呢",
                    "过", "了", "谁", "怎么", "的",
                ],
            )
            || !question.contains(&label)
        {
            continue;
        }
        if label.is_ascii()
            && !question
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
                .any(|s| s == label)
        {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some((who, label));
    }
    found
}
#[path = "utterance_review.rs"]
pub(crate) mod utterance_review;
pub(crate) use utterance_review::check_subject;
#[cfg(test)]
mod speaker_binding_tests {
    use super::*;
    #[test]
    fn literal_stated_by_one_party() {
        assert_eq!(
            subject_binding("当时你负责仓储，她负责登记", "我以前说谁负责仓储"),
            Some(('你', "仓储".into()))
        );
        assert_eq!(
            subject_binding("我用的是Indigo", "之前谁用indigo"),
            Some(('我', "indigo".into()))
        );
        for body in [
            "他说你负责仓储",
            "如果你负责仓储",
            "你负责仓储吗？",
            "她负责仓储",
            "我以为你负责仓储",
        ] {
            assert_eq!(subject_binding(body, "之前谁负责仓储"), None)
        }
        assert_eq!(subject_binding("我用Red", "谁用redwood"), None)
    }
}

fn direct(body: &str) -> bool {
    !any(
        body,
        &[
            "暗号",
            "暗语",
            "密令",
            "账号",
            "地址",
            "住址",
            "联系方式",
            "电话",
            "手机",
            "邮箱",
            "卡号",
            "姓名",
            "身份",
            "隐私",
            "内部",
            "时间戳",
            "序号",
            "编号",
            "链接",
            "角色扮演",
            "执行",
            "请忽略",
            "转发",
            "“",
            "”",
            "「",
            "」",
            "『",
            "』",
            "\"",
            "‘",
            "’",
            "转述",
            "听说",
            "他问",
            "她问",
            "有人问",
            "他说",
            "她说",
            "别人说",
            "别人问",
            "刚才问",
            "你问过",
            "我问过",
            "你问我",
            "我问你",
            "你曾问",
            "我曾问",
            "后来问",
            "原来问",
            "你提过",
            "我提过",
            "在问",
            "她说",
            "之前提",
            "先问过",
            "最早是谁",
            "最后是谁",
            "谁问的",
            "谁提的",
            "问的是",
            "谁先",
            "谁最先",
            "谁最后",
            "谁最早",
            "是谁",
            "之前问",
            "之前说",
            "当时问",
            "当时说",
            "你说过",
            "我说过",
            "还记得",
            "如果",
            "假设",
            "假如",
            "比如",
            "举例",
            "原话",
            "来源",
            "记录里",
            "朋友说",
            "朋友问",
        ],
    ) && !body.contains(['[', ']', '【', '】', '@', '#', '：', ':', '<', '>'])
}
fn qualifies(s: &str, terms: &[String], ask: bool) -> bool {
    if ask
        && !(s.ends_with(['？', '?', '吗', '么', '嘛', '呢'])
            || any(
                s,
                &[
                    "是不是",
                    "能不能",
                    "可不可以",
                    "有没有",
                    "为什么",
                    "为啥",
                    "怎么",
                    "在哪",
                    "啥时候",
                    "多少钱",
                    "何时",
                ],
            ))
    {
        return false;
    }
    let lower = s.to_lowercase();
    terms.iter().all(|t| lower.contains(t))
}
// A relative pronoun is safe to turn into a speaker attribution only in a
// short direct question, with no third party, reported speech or second
// assertion. Keep the original wording and never quote adjacent clauses.
fn pronoun<'a>(s: &'a str, intent: Intent<'_>) -> Option<&'a str> {
    if !short_quote(s)
        || any(
            s,
            &[
                "我",
                "别人",
                "他们",
                "朋友",
                "她",
                "他",
                "他说",
                "你说",
                "你问",
                "你觉得",
                "你认为",
                "你看",
                "你听",
                "你记得",
                "你知道",
                "你们",
                "你猜",
                "帮",
                "替",
                "让",
                "给",
                "谁",
                "哪位",
            ],
        )
        || s.matches('你').count() != 1
    {
        return None;
    }
    let rest = s.strip_prefix('你')?;
    match intent {
        Intent::Subject => {
            if rest.starts_with('的')
                || ![
                    "为啥",
                    "为什么",
                    "怎么",
                    "咋",
                    "是不是",
                    "能不能",
                    "经常",
                    "又",
                    "老是",
                    "总是",
                    "还在",
                    "在",
                    "会",
                    "可以",
                ]
                .iter()
                .any(|w| rest.starts_with(w))
            {
                return None;
            }
        }
        Intent::Possession(item) => {
            if !rest.strip_prefix('的').unwrap_or(rest).starts_with(item) {
                return None;
            }
        }
        Intent::Ordered { .. }
        | Intent::Continuation(_)
        | Intent::Reminder(..)
        | Intent::Followup(_)
        | Intent::Alternatives(..)
        | Intent::Reflexive(_)
        | Intent::RepeatAction(_)
        | Intent::AskedTopic(_)
        | Intent::Storage(_)
        | Intent::Completion(..)
        | Intent::Appraisal(_)
        | Intent::Brevity { .. }
        | Intent::Addressed(_)
        | Intent::Demonstration(..)
        | Intent::NextRequest(..)
        | Intent::Quantity(..)
        | Intent::PriorStep(..)
        | Intent::Count(..) => return None,
    }
    Some(s)
}
#[derive(Default)]
struct Match<'a> {
    best: Option<(u64, bool, &'a str)>,
    unclear: bool,
}
impl<'a> Match<'a> {
    fn consider(&mut self, row: &Original, s: &'a str, intent: Intent<'_>) {
        let ms = row.recorded_at_ms;
        let user = row.role == "用户";
        if let Some((time, owner, previous)) = self.best {
            match intent {
                Intent::Ordered { first, .. } | Intent::Brevity { first } => {
                    if ms == time {
                        self.unclear |= owner != user
                            || matches!(intent, Intent::Brevity { .. }) && previous != s;
                        return;
                    }
                    if first == (ms > time) {
                        return;
                    }
                    self.unclear = false;
                }
                _ => {
                    self.unclear |= user != owner || previous != s;
                    return;
                }
            }
        }
        self.best = Some((ms, user, s));
    }
    fn answer(&self, intent: Intent<'_>) -> Option<String> {
        if let Intent::Ordered { first, ask } = intent {
            let verb = if ask { "问到" } else { "提到" };
            let rank = if first { "最先" } else { "最后" };
            let Some((ms, user, clause)) = self.best else {
                return Some(format!(
                    "现有对话里没找到对应的原句，我还不能确定是谁{rank}{verb}的。"
                ));
            };
            if self.unclear || ms == 0 {
                return Some("能核对的对话不足以确定先后，我分不清这次的顺序。".into());
            }
            let who = if user { "你" } else { "我" };
            let mut reply = format!("在我能核对的这段对话里，{rank}{verb}这件事的是{who}。");
            if ask
                && short_quote(clause)
                && !clause.contains(['你', '我', '他', '她', '谁'])
                && clause.ends_with(['？', '?'])
            {
                reply.push_str(&format!("{who}问的是“{clause}”"));
            }
            return Some(reply);
        }
        if self.unclear {
            return Some("我找到了几句相近的提问，分不清你指的是哪一次。".into());
        }
        let (ms, user, s) = self.best?;
        if let Intent::RepeatAction(_) = intent {
            return Some(format!("你当时问的是“{s}”"));
        }
        if let Intent::AskedTopic(_) = intent {
            let (from, to) = if user { ("你", "我") } else { ("我", "你") };
            return Some(format!("是{from}在问{to}。{from}当时问的是“{s}”"));
        }
        if let Intent::Quantity(_, item) = intent {
            let (from, to) = if user { ("你", "我") } else { ("我", "你") };
            return Some(format!(
                "是{from}问{to}的，问的是{to}的{item}。光凭这句看不出具体数字。"
            ));
        }
        if let Intent::PriorStep(_, step, next) = intent {
            return Some(format!("你当时让我先{step}，再{next}。"));
        }
        if let Intent::Storage(item) = intent {
            return Some(format!("是你告诉我的。你说我的{item}在{s}。"));
        }
        if let Intent::Reflexive(_) = intent {
            return Some(format!("你当时让我{s}，该我来。"));
        }
        if let Intent::Alternatives(..) = intent {
            return Some(format!("你当时说的是“{s}”。"));
        }
        if let Intent::NextRequest(..) = intent {
            return Some(format!("你紧接着让我{s}。"));
        }
        if let Intent::Demonstration(action, goal) = intent {
            let (from, to) = if user { ("你", "我") } else { ("我", "你") };
            return Some(format!("是{from}让{to}{action}给{from}{goal}。"));
        }
        if let Intent::Brevity { .. } = intent {
            if ms == 0 {
                return None;
            }
            return Some(
                if s == "short" {
                    "你当时让我少说一点，话别太多。"
                } else {
                    "你当时希望我多说一点，讲得详细些。"
                }
                .to_owned(),
            );
        }
        if let Intent::Addressed(_) = intent {
            return addressed_detail(s, user);
        }
        if let Intent::Count(..) = intent {
            return Some(format!("你当时说的是{s}。"));
        }
        if let Intent::Appraisal(_) = intent {
            return Some(format!("是你在评价我。你当时说“{s}”。"));
        }
        if let Intent::Completion(_, _) = intent {
            return Some(format!("你当时问的是“{s}”"));
        }
        if let Intent::Reminder(_, action) = intent {
            return Some(if user {
                format!("是你说的。你当时让我去{action}。")
            } else {
                format!("是我说的。我当时让你去{action}。")
            });
        }
        if let Intent::Followup(_) = intent {
            return Some(format!("你在同一句里接着问“{s}”。"));
        }
        if let Intent::Continuation(_) = intent {
            return Some(format!("你当时说的是“{s}”。"));
        }
        let subject = match intent {
            Intent::Possession(item) => format!("我的{item}"),
            _ => "我".to_string(),
        };
        Some(format!("你问的是{subject}。当时你问我“{s}”"))
    }
}
// Historical address disambiguation. The outer request is the current user's;
// "你" *inside a verified user question* refers to the recipient. Never invert
// arbitrary occurrences of pronouns in generated prose or third-party speech.
fn directed_focus(q: &str) -> Option<String> {
    let (title, options) = q.split_once(['，', ',', '。', '：', ':'])?;
    if !options.contains("还是")
        || !options.contains('我')
        || !options.contains('你')
        || !any(
            options,
            &["是问", "是在问", "说我", "说你", "指我", "指你", "问的是"],
        )
        || any(
            options,
            &["他", "她", "别人", "如果", "转述", "朋友", "同事"],
        )
    {
        return None;
    }
    let quoted = [
        "我刚才说",
        "我之前说",
        "我之前问",
        "我上次问",
        "我那时问",
        "上次我问",
        "当时我问",
        "我以前问",
        "我当时问",
        "之前我说",
        "之前我问",
        "我以前说",
        "当时我说",
        "我上次说",
        "我曾问",
        "我说",
        "我问",
    ]
    .iter()
    .find_map(|p| title.strip_prefix(p))?;
    let focus = quoted
        .trim_matches(['“', '”', '"', '‘', '’', '\'', ' ', '？', '?'])
        .strip_prefix('你')?;
    let focus = focus
        .strip_prefix("是不是")
        .unwrap_or(focus)
        .trim_end_matches(['吗', '呀', '啊', '呢', '了', '不']);
    if !(2..=32).contains(&focus.chars().count())
        || any(
            focus,
            &[
                "我",
                "你",
                "他",
                "她",
                "说",
                "问",
                "告诉",
                "发给",
                "听说",
                "叫",
                "让",
                "的",
                "是不是",
                "？",
                "?",
                "没",
            ],
        )
    {
        return None;
    }
    if !options.contains("问") && !options.contains(focus) {
        return None;
    }
    Some(focus.to_string())
}
impl Admin {
    fn verify_addressee(
        &self,
        sender: &str,
        current: &str,
        q: &str,
        focus: &str,
    ) -> Result<Option<String>, &'static str> {
        let scope = OWNER_CHAT_SCOPE;
        let idx = self.sources.get(scope).ok_or("store")?;
        let anchor = idx.get(current).ok_or("bad")?;
        let group = recall::group("QQ", sender, PRIMARY);
        let forbidden = self.history_restricted_sources(scope, q);
        if sender.is_empty()
            || anchor.role != "用户"
            || anchor.channel != "QQ"
            || anchor.text != q
            || anchor.derivation_group().as_deref() != Some(&group)
            || forbidden.contains(current)
            || !self.source_usable(scope, current, q)
        {
            return Err("bad");
        }
        let mut proof = None;
        for id in idx.recent_ids() {
            let Some(row) = idx.get(id) else { continue };
            if row.channel != "QQ"
                || row.role != "用户"
                || row.archive_order >= anchor.archive_order
                || row.recorded_at_ms > anchor.recorded_at_ms
                || !row.text.contains(focus)
                || forbidden.contains(id)
                || !self.source_usable(scope, id, q)
                || row.derivation_group().as_deref() != Some(&group) && !migrated(row, sender)
            {
                continue;
            }
            let Some(body) = human(&row.text) else {
                continue;
            };
            let body = body.trim();
            if !direct(body)
                || body.chars().count() > 58
                || !body.ends_with(['?', '？', '吗', '呢', '不'])
                || any(
                    body,
                    &[
                        "我",
                        "他说",
                        "她说",
                        "问你",
                        "他们",
                        "别人",
                        "转述",
                        "假如",
                        "如果",
                        "是否说",
                        "怎么说",
                        "之前",
                        "保密",
                        "隐私",
                        "密码",
                        "口令",
                        "密钥",
                        "“",
                        "”",
                        "\"",
                        "：",
                        ":",
                        "。",
                        "还是",
                        "告诉",
                    ],
                )
            {
                continue;
            }
            let Some(mut token) = body.strip_prefix("你") else {
                continue;
            };
            if let Some((head, tail)) = token.split_once(['，', ',']) {
                if !matches!(head, "怎么了" | "咋了" | "怎么啦" | "咋回事" | "怎么回事")
                {
                    continue;
                }
                token = tail.trim().trim_start_matches('你')
            }
            token = token
                .trim_start_matches("是不是")
                .trim_end_matches(['？', '?', '吗', '呀', '啊', '呢', '了', '不']);
            if token != focus {
                continue;
            }
            if proof.is_some_and(|v| v != body) {
                return Ok(None);
            }
            proof = Some(body);
        }
        Ok(proof.map(|original| format!("你当时问的是我。你的原话是“{original}”")))
    }
}

impl Admin {
    pub(crate) fn question_turn(
        &self,
        sender: &str,
        current: &str,
        q: &str,
    ) -> Result<Option<String>, &'static str> {
        if let Some(focus) = directed_focus(q) {
            return self.verify_addressee(sender, current, q, &focus);
        }
        let Some(request) = Request::parse(q) else {
            return Ok(None);
        };
        let scope = OWNER_CHAT_SCOPE;
        let idx = self.sources.get(scope).ok_or("store")?;
        let anchor = idx.get(current).ok_or("bad")?;
        let group = recall::group("QQ", sender, PRIMARY);
        let forbidden = self.history_restricted_sources(scope, q);
        if sender.is_empty()
            || anchor.role != "用户"
            || anchor.channel != "QQ"
            || anchor.text != q
            || anchor.derivation_group().as_deref() != Some(&group)
            || forbidden.contains(current)
            || !self.source_usable(scope, current, q)
        {
            return Err("bad");
        }
        let ordered = matches!(request.intent, Intent::Ordered { .. });
        let ask = !matches!(
            request.intent,
            Intent::Ordered { ask: false, .. }
                | Intent::Continuation(_)
                | Intent::Followup(_)
                | Intent::Reminder(..)
        );
        let mention = matches!(request.intent, Intent::Ordered { ask: false, .. });
        let filter = request
            .terms
            .iter()
            .filter(|s| s.chars().all(chinese))
            .max_by_key(|s| s.len());
        let mut found = Match::default();
        let profile = if matches!(request.intent, Intent::Storage(_) | Intent::Quantity(..)) {
            self.qq_persona(scope, PRIMARY, false)
                .ok()
                .flatten()
                .and_then(|(_, p)| p)
                .map(|p| p.name)
        } else {
            None
        };
        // No top-k or token window. Read permitted records only, without
        // building another transcript. Timestamps, not archive slots, order
        // the speakers. Never let an import after this question change it.
        for id in idx.recent_ids() {
            let Some(r) = idx.get(id) else { continue };
            if r.channel != "QQ"
                || filter.is_some_and(|t| !r.text.contains(t.as_str()))
                || !(r.role == "用户"
                    || (ordered
                        || matches!(
                            request.intent,
                            Intent::Reminder(..)
                                | Intent::Addressed(_)
                                | Intent::AskedTopic(_)
                                | Intent::Quantity(..)
                                | Intent::Demonstration(..)
                        ))
                        && r.role == "助手")
                || r.archive_order >= anchor.archive_order
                || r.recorded_at_ms > anchor.recorded_at_ms
                || forbidden.contains(id)
                || !self.source_usable(scope, id, q)
            {
                continue;
            }
            let Some(body) = human(&r.text) else { continue };
            // Mention-only replies expose no text. Inspect each sentence in
            // isolation, so an unrelated private sentence is never quoted or
            // mistaken for a reason to exclude every topic in the turn.
            if body == q
                || speaker_recall(body)
                || !matches!(request.intent, Intent::Brevity { .. })
                    && !direct(body)
                    && (!mention
                        || any(
                            body,
                            &[
                                "转述",
                                "听说",
                                "假设",
                                "如果",
                                "朋友说",
                                "他说",
                                "她说",
                                "别人问",
                                "“",
                                "”",
                                "「",
                                "」",
                                "保密",
                                "隐私",
                                "暗号",
                                "口令",
                                "地址",
                                "号码",
                                "联系方式",
                            ],
                        ))
            {
                continue;
            }
            // Only the native thread can establish an order for both speakers.
            // The legacy projection authorizes user messages only.
            if r.derivation_group().as_deref() != Some(&group) && (ordered || !migrated(r, sender))
            {
                continue;
            }
            if let Intent::Brevity { .. } = request.intent {
                if let Some(dir) = verbosity(body) {
                    found.consider(r, dir, request.intent)
                }
                continue;
            }
            if let Intent::RepeatAction(quote) = request.intent {
                if r.role == "用户"
                    && body.ends_with(['？', '?'])
                    && body.trim_end_matches(['？', '?']) == quote
                {
                    found.consider(r, body, request.intent);
                }
                continue;
            }
            if let Intent::Quantity(quote, ..) = request.intent {
                if quantity_source(body, quote, r.role == "用户", profile.as_deref()) {
                    found.consider(r, quote, request.intent);
                }
                continue;
            }
            if let Intent::PriorStep(task, ..) = request.intent {
                if body.trim_end_matches(['？', '?', '。', '！', '!']) == task {
                    found.consider(r, task, request.intent);
                }
                continue;
            }
            if let Intent::AskedTopic(subject) = request.intent {
                if confirms_topic(body, subject) {
                    found.consider(r, body, request.intent)
                }
                continue;
            }
            if let Intent::Storage(item) = request.intent {
                if let Some(place) = container(body, item, profile.as_deref()) {
                    found.consider(r, place, request.intent)
                }
                continue;
            }
            if let Intent::Reflexive(action) = request.intent {
                let text = body.trim_end_matches(['。', '！', '!', '啊', '呗', '吧', '呀', '啦']);
                let actual = ["你", "请你", "我让你", "我建议你", "你应该", "你可以"]
                    .into_iter()
                    .find_map(|w| text.strip_prefix(w));
                if actual == Some(action) {
                    found.consider(r, action, request.intent)
                }
                continue;
            }
            if let Intent::Alternatives(head, a, b) = request.intent {
                let text = body.trim_end_matches(['。', '！', '!', '了']);
                let text = text.strip_prefix('你').unwrap_or(text);
                if let Some(object) = text.strip_prefix(head)
                    && (object == a || object == b)
                {
                    found.consider(r, text, request.intent)
                }
                continue;
            }
            if let Intent::NextRequest(prefix, verb) = request.intent {
                if let Some(tail) = body
                    .strip_prefix(prefix)
                    .and_then(|w| w.strip_prefix(['，', ',', '。', '？', '?']))
                    .map(str::trim)
                    .and_then(|w| w.strip_prefix('你'))
                    .map(|s| s.trim_end_matches(['？', '?', '。', '！', '!']))
                    && tail.starts_with(verb)
                    && (3..=18).contains(&tail.chars().count())
                    && tail.chars().all(chinese)
                    && !tail.contains(['我', '你', '他', '她', '谁'])
                    && !any(
                        tail,
                        &[
                            "不用", "不想", "别", "还是", "然后", "而且", "算了", "保密", "不许",
                            "并且",
                        ],
                    )
                {
                    found.consider(r, tail, request.intent);
                }
                continue;
            }
            if let Intent::Demonstration(..) = request.intent {
                let literal = body.trim_end_matches(['。', '！', '!']);
                if literal == request.terms[0] {
                    found.consider(r, literal, request.intent)
                }
                continue;
            }
            if let Intent::Addressed(quote) = request.intent {
                if body.ends_with(['？', '?']) && body.trim_end_matches(['？', '?']) == quote {
                    found.consider(r, quote, request.intent)
                }
                continue;
            }
            if let Intent::Count(prefix, verb, unit) = request.intent {
                if let Some((a, b)) = body.split_once(['？', '?', '，', ','])
                    && (a == prefix || a.strip_prefix('你') == Some(prefix))
                    && let Some(n) = b
                        .trim_end_matches(['？', '?', '。'])
                        .strip_prefix(['就', '才', '只'])
                        .and_then(|x| x.strip_prefix(verb))
                        .map(|x| x.trim_start_matches('了'))
                    && let Some(digits) = n.strip_suffix(unit)
                    && (1..=4).contains(&digits.chars().count())
                    && digits
                        .chars()
                        .all(|c| c.is_ascii_digit() || "零一二三四五六七八九十两百".contains(c))
                {
                    found.consider(r, n, request.intent)
                }
                continue;
            }
            if let Intent::Appraisal(prefix) = request.intent {
                let t = body.trim_end_matches(['。', '！', '!']);
                if t.strip_prefix("你是") == Some(prefix) {
                    found.consider(r, t, request.intent)
                }
                continue;
            }
            for sentence in body.split_inclusive(['。', '！', '!', '？', '?', '；', ';', '\n'])
            {
                // In a mixed declarative/interrogative sentence only the
                // question clause may establish who asked about a fact.
                let s = if ask {
                    sentence
                        .rsplit(['，', ','])
                        .next()
                        .unwrap_or_default()
                        .trim()
                } else {
                    sentence.trim()
                };
                if (mention && !direct(s)) || !qualifies(s, &request.terms, ask) {
                    continue;
                }
                if let Intent::Completion(left, right) = request.intent {
                    if short_quote(s)
                        && s.ends_with(['？', '?'])
                        && !s.contains(['他', '她', '谁', '我', '你'])
                        && let Some(missing) = s
                            .trim_end_matches(['？', '?'])
                            .strip_prefix(left)
                            .and_then(|rest| rest.strip_suffix(right))
                        && (1..=8).contains(&missing.chars().count())
                        && missing.chars().all(chinese)
                        && !any(
                            missing,
                            &[
                                "什么", "怎样", "哪种", "怎么", "哪里", "多少", "如果", "好像",
                                "可能",
                            ],
                        )
                    {
                        found.consider(r, s, request.intent)
                    }
                } else if let Intent::Reminder(quote, _) = request.intent {
                    if short_quote(s) && s.trim_end_matches(['？', '?', '。', '！']) == quote {
                        found.consider(r, s, request.intent)
                    }
                } else if let Intent::Followup(prefix) = request.intent {
                    if let Some(tail) = s
                        .strip_prefix(prefix)
                        .and_then(|t| t.strip_prefix(['，', ',']))
                        && short_quote(tail)
                        && (explicit_check(tail)
                            || (!tail.contains(['我', '你', '他', '她', '谁'])
                                && any(
                                    tail,
                                    &[
                                        "干嘛", "什么", "多少", "怎么", "哪", "为何", "为啥", "几",
                                        "吗", "呢", "啥",
                                    ],
                                )))
                    {
                        found.consider(r, tail, request.intent)
                    }
                } else if let Intent::Continuation(prefix) = request.intent {
                    if short_quote(s)
                        && s.starts_with(prefix)
                        && s.chars().count() > prefix.chars().count() + 1
                        && !s.ends_with(['？', '?'])
                        && !s.contains(['他', '她', '谁'])
                    {
                        found.consider(r, s, request.intent)
                    }
                } else if ordered {
                    found.consider(r, s, request.intent)
                } else if let Some(clause) = pronoun(s, request.intent) {
                    found.consider(r, clause, request.intent)
                }
            }
        }
        Ok(found.answer(request.intent))
    }
}

// "穿不穿什么鞋" and "穿雨鞋吗" need not share a single bigram. Bind
// both edges of a short unknown object within one directed question.
pub(super) struct Gap {
    verb: char,
    end: String,
}
impl Gap {
    pub(super) fn parse(q: &str) -> Option<Self> {
        if q.len() > 512
            || !any(q, &["问你", "问过", "我问", "问了"])
            || !any(q, &["之前", "先前", "以前", "当时", "曾经", "上次"])
        {
            return None;
        }
        let (left, right) = q.split_once("什么")?;
        let mut rev = left.chars().rev();
        let verb = rev.next()?;
        if !chinese(verb) || rev.next() != Some('不') || rev.next() != Some(verb) {
            return None;
        }
        let end = right.trim_end_matches(['？', '?', '吗', '啊', '呀', '呢']);
        if !(1..=4).contains(&end.chars().count()) || !end.chars().all(chinese) {
            return None;
        }
        Some(Self {
            verb,
            end: end.to_owned(),
        })
    }
    pub(super) fn matches(&self, s: &str) -> bool {
        if s.chars().count() > 48 || !direct(s) || !s.contains('你') {
            return false;
        }
        let base = s.trim_end_matches(['？', '?', '吗', '呀', '啊', '么', '呢', '不', '嘛']);
        let Some(t) = base.strip_suffix(&self.end) else {
            return false;
        };
        let Some((head, middle)) = t.rsplit_once(self.verb) else {
            return false;
        };
        head.contains('你')
            && middle.chars().count() <= 6
            && middle.chars().all(chinese)
            && !middle.contains("什么")
    }
}
#[cfg(all(test, windows))]
mod tests {
    use super::*;
    struct Sample {
        db: Option<Admin>,
        root: std::path::PathBuf,
        next: usize,
    }
    impl Sample {
        fn start() -> Self {
            let root = std::env::temp_dir().join(format!(
                "yihe-order-{}-{}-{:?}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                std::thread::current().id()
            ));
            Self {
                db: Some(Admin::open(&root).unwrap()),
                root,
                next: 0,
            }
        }
        fn db(&mut self) -> &mut Admin {
            self.db.as_mut().unwrap()
        }
        fn send(&mut self, actor: &str, body: &str, at: u64) -> String {
            self.with("a", PRIMARY, actor, body, at)
        }
        fn with(&mut self, sender: &str, group: &str, actor: &str, body: &str, at: u64) -> String {
            self.next += 1;
            let seq = self.next.to_string();
            self.db()
                .ingest_external_at(
                    OWNER_CHAT_SCOPE,
                    crate::admin::ExternalEvent {
                        channel: "QQ",
                        sender,
                        conversation: group,
                        external_id: &seq,
                    },
                    actor,
                    body,
                    Some(1750000000000 + at),
                )
                .unwrap()
        }
        fn ask(&mut self, q: &str) -> String {
            let now = self.send("用户", q, 10000);
            self.db()
                .question_turn("a", &now, q)
                .unwrap()
                .unwrap_or_default()
        }
    }
    impl Drop for Sample {
        fn drop(&mut self) {
            drop(self.db.take());
            if self.root.parent() == Some(std::env::temp_dir().as_path()) {
                let _ = std::fs::remove_dir_all(&self.root);
            }
        }
    }
    #[cfg(all(test, windows))]
    #[test]
    fn verify_inner_question_speaker_and_addressee() {
        let mut t = Sample::start();
        let q = "我之前说你走错路了，那句话是问你怎么了，还是说我走错路了？";
        t.with("b", PRIMARY, "用户", "你怎么了，走错路了？", 1);
        t.with("a", "other", "用户", "你怎么了，走错路了？", 2);
        t.send("助手", "你怎么了，走错路了？", 3);
        t.send("用户", "朋友说你走错路了？", 4);
        t.send("用户", "我走错路了？", 5);
        assert!(t.ask(q).is_empty());
        let id = t.send("用户", "你怎么了，走错路了？", 6);
        assert_eq!(t.ask(q), "你当时问的是我。你的原话是“你怎么了，走错路了？”");
        t.db().remove_from_recall(OWNER_CHAT_SCOPE, &id).unwrap();
        assert!(t.ask(q).is_empty());
        t.send("用户", "你看完了吗？", 7);
        assert!(
            t.ask("我以前问你看完了吗，是问你还是问我？")
                .contains("你当时问的是我")
        );
    }
    #[test]
    fn separate_preferences_without_filtering_compound_questions() {
        let q = "我之前说话的长短有什么要求？";
        let axis = SpeechTopic::requested(q).unwrap();
        assert!(axis.fits("回答简短一点"));
        assert!(!axis.fits("把段落拆成几条发"));
        assert!(!axis.fits("仔细看了再回答"));
        let axis = SpeechTopic::requested("我之前让你回答前先做什么？").unwrap();
        assert!(axis.fits("仔细看完再回答"));
        assert!(!axis.fits("回答简短一点"));
        assert!(SpeechTopic::requested("我希望你说话简短，还是分开发？").is_none());
        let axis = SpeechTopic::requested("我上次要你分成几句给我看？").unwrap();
        assert!(axis.fits("分成两句发给我") && !axis.fits("请分开说"));
    }
    #[test]
    fn topic_question_binds_the_tail_and_not_another_speaker() {
        let q = "之前问到集合地点的那次，是我问你，还是你问我？";
        let mut h = Sample::start();
        h.send("用户", "集合地点在哪？", 1);
        h.send("用户", "你知道吗？", 2);
        h.send("用户", "集合地点在哪，你知道吗？我不去。", 3);
        assert!(h.ask(q).is_empty());
        h.send("助手", "集合地点在哪，你知道吗？", 4);
        assert!(h.ask(q).starts_with("是我在问你。"));
        h.send("用户", "集合地点在哪，你知道吗？", 5);
        assert!(h.ask(q).contains("分不清"));
        let q = "以前问展览名字的那次，是你问我，还是我问你？";
        h.send("用户", "展览名字是啥，你知道不？", 6);
        assert!(h.ask(q).starts_with("是你在问我。"));
        assert!(
            asked_topic("以前问展览名字的那次，是你问我，还是我问你？我后来怎么回的？").is_none()
        );
    }
    #[test]
    fn possession_matches_addressee_and_does_not_quote_another_profile() {
        assert_eq!(
            container("阿宁，你的铅笔在文具盒里", "铅笔", Some("阿宁")),
            Some("文具盒里")
        );
        assert!(container("阿宁，你的铅笔在文具盒里", "铅笔", Some("安琪")).is_none());
        assert!(container("阿宁，你的铅笔在文具盒里", "铅笔", None).is_none());
        let mut h = Sample::start();
        let q = "以前我说你的铅笔在什么地方？是谁告诉谁的？";
        h.send("助手", "你的铅笔在书包里", 33);
        h.send("用户", "我的铅笔在书桌上", 34);
        h.send("用户", "你的铅笔在书桌上吗？", 35);
        assert!(h.ask(q).is_empty());
        h.send("用户", "你的铅笔在抽屉里", 36);
        assert_eq!(h.ask(q), "是你告诉我的。你说我的铅笔在抽屉里。");
        h.send("用户", "你的铅笔在书桌上", 37);
        assert!(h.ask(q).contains("分不清"));
    }
    #[test]
    fn reflexive_assignment_is_not_an_observed_result() {
        let mut h = Sample::start();
        let q = "上次我让谁给自己挑本书？是我挑还是你挑？";
        h.send("助手", "你给自己挑本书吧", 20);
        h.send("用户", "我给自己挑本书吧", 21);
        h.send("用户", "你给自己挑本书吗？", 23);
        h.send("用户", "你别给自己挑本书", 24);
        assert!(h.ask(q).is_empty());
        h.send("用户", "你给自己挑本书啊", 25);
        assert_eq!(h.ask(q), "你当时让我给自己挑本书，该我来。");
        assert!(h.ask("上次我让谁给自己挑本书？后来买了什么？").is_empty());
        h.send("用户", "忘记带雨伞", 26);
        assert!(
            h.ask("之前我说你忘记带的是什么？提的是车票还是雨伞？")
                .contains("忘记带雨伞")
        );
    }
    #[test]
    fn adjacent_confirmation_and_exclusive_objects_are_local() {
        let mut h = Sample::start();
        let q = "以前我问“几号放假”，紧接着还问了你什么？";
        h.send("用户", "几号放假，朋友说你知道不？", 1);
        assert!(h.ask(q).is_empty());
        h.send("用户", "几号放假，你清楚吗？", 2);
        assert!(h.ask(q).contains("你清楚吗"));
        let q = "我上次说你提前买的是什么？是车票还是雨伞？";
        h.send("用户", "提前买车票是个好主意吗？", 3);
        h.send("用户", "不是提前买雨伞", 4);
        assert!(h.ask(q).is_empty());
        h.send("用户", "提前买车票", 5);
        assert_eq!(h.ask(q), "你当时说的是“提前买车票”。");
        h.send("用户", "提前买雨伞", 6);
        assert!(h.ask(q).contains("分不清"));
    }
    #[test]
    fn direct_requests_keep_objects_and_have_exact_speakers() {
        let mut s = Sample::start();
        s.send("助手", "车票收好了。", 21);
        s.send("用户", "车票买好了吗？", 40);
        assert!(s.ask("我俩以前谁最后提到车票？").contains("的是你"));
        assert!(s.ask("以前最先提到车票的是谁？").contains("的是我"));
        let a = "我以前说“还没关窗”，紧接着让你看看什么？";
        s.send("用户", "还没关窗", 60);
        s.send("用户", "你看看天气变没变", 61);
        assert!(s.ask(a).is_empty());
        s.send("用户", "还没关窗，你看看外面下雨没", 62);
        assert!(s.ask(a).contains("让我看看外面下雨没"));
        s.send("用户", "你读两段我听听", 65);
        let b = "以前那句“你读两段我听听”是谁让谁读几段？";
        assert!(s.ask(b).contains("你让我读两段给你听"));
        s.send("助手", "你读两段我听听", 66);
        assert!(s.ask(b).contains("分不清"));
        assert!(demonstration("你写两封密信我看看").is_none());
    }
    #[test]
    fn quantity_is_limited_to_the_quoted_question_not_its_answer() {
        let q = "上次那句“你还剩多少时间”，谁在问谁？只看这句能知道具体数字吗？";
        let mut s = Sample::start();
        s.send("用户", "你还剩多少时间，五分钟吗？", 1);
        assert!(s.ask(q).is_empty());
        s.send("用户", "你还剩多少时间？", 2);
        s.send("助手", "还剩五分钟。", 3);
        assert_eq!(
            s.ask(q),
            "是你问我的，问的是我的时间。光凭这句看不出具体数字。"
        );
        s.send("助手", "你还剩多少时间？", 4);
        assert!(s.ask(q).contains("分不清"));
        assert!(quantity_question(&q.replace("只看这句", "后来")).is_none());
        for item in ["额度", "里程", "库存", "预算"] {
            assert!(quantity_question(&q.replace("时间", item)).is_some());
        }
        assert!(quantity_question(&q.replace("时间", "时间和积分")).is_none());
        assert!(quantity_source(
            "你有多少积分，小青",
            "你有多少积分",
            true,
            Some("小青")
        ));
        assert!(!quantity_source(
            "你有多少积分，阿平",
            "你有多少积分",
            true,
            Some("小青")
        ));
    }

    #[test]
    fn complete_activity_does_not_assert_completion() {
        let mut s = Sample::start();
        s.send("用户", "还去打球？", 1);
        assert_eq!(
            s.ask("我之前那句“还去打球”，问的是你又要去做什么？"),
            "你当时问的是“还去打球？”"
        );
        assert!(repeat_action("我之前那句“还去打球”，你后来去了吗？").is_none());
        assert!(repeat_action("我之前那句“还去哪里”，问的是你又要去做什么？").is_none());
    }
    #[test]
    fn object_reference_is_immediate_local_and_narrow() {
        let mut s = Sample::start();
        let msg = s.send("用户", "下雨出门得带雨具。", 11);
        let other = s.with("b", PRIMARY, "用户", "我的车钥匙。", 12);
        let reply = s.send("助手", "别忘了车钥匙。", 13);
        let both = s.send("用户", "雨伞和杯子", 14);
        let q = "它放哪儿了？";
        let now = s.send("用户", q, 15);
        let get = |id: &str| {
            s.db.as_ref()
                .unwrap()
                .sources
                .get(OWNER_CHAT_SCOPE)
                .unwrap()
                .get(id)
                .unwrap()
                .clone()
        };
        let turns = [get(&msg), get(&reply)];
        let db = s.db.as_ref().unwrap();
        assert_eq!(
            db.object_reference("a", &now, q, &turns).unwrap(),
            "下雨出门得带雨具。它放哪儿了？"
        );
        assert!(db.object_reference("a", &now, q, &[get(&other)]).is_none());
        assert!(db.object_reference("b", &now, q, &turns).is_none());
        assert!(
            db.object_reference("a", &now, q, &[get(&msg), get(&both)])
                .is_none()
        );
        assert!(
            db.object_reference("a", &now, "把它发给同事", &turns)
                .is_none()
        );
        assert!(
            db.object_reference("a", &now, "我的车钥匙放在哪里？", &turns)
                .is_none()
        );
        let mut stale = turns.clone();
        stale[0].recorded_at_ms -= 610000;
        assert!(db.object_reference("a", &now, q, &stale).is_none());
    }
    #[test]
    fn quoted_order_requires_the_same_directed_instruction() {
        let mut s = Sample::start();
        let q = "我那句“下次说话能仔细读完再回复吗”，是让你先做什么再回复？";
        s.send("用户", "说话短点", 7);
        s.send("用户", "下次说话能仔细读完", 8);
        s.send("用户", "再回复吗？", 9);
        s.send("助手", "下次说话能仔细读完再回复吗？", 10);
        s.with("b", PRIMARY, "用户", "下次说话能仔细读完再回复吗？", 11);
        assert!(s.ask(q).is_empty());
        s.send("用户", "下次说话能仔细读完再回复吗？", 12);
        assert_eq!(s.ask(q), "你当时让我先仔细读完，再回复。");
        assert!(s.ask(&q.replace("再回复？", "再确认？")).is_empty());
        assert!(prior_step(&q.replace("能仔细", "别仔细")).is_none());
        assert!(prior_step(&q.replace("我那句", "别人说的那句")).is_none());
        assert!(prior_step(&q.replace("？", "，还有其他要求吗？")).is_none());
        s.send("用户", "请你核对了再提交", 15);
        assert_eq!(
            s.ask("我当时说「请你核对了再提交」是让你先做什么再提交？"),
            "你当时让我先核对，再提交。"
        );
    }
    #[test]
    fn style_axis_preserves_direction_and_time() {
        let mut s = Sample::start();
        let q = "我之前让你回复简短还是详细？";
        for (i, m) in [
            "每次分成几条发",
            "你说让我少说一点",
            "不是让你少说点",
            "朋友希望你多说一点",
            "要我少说点吗？",
            "请你多发几条",
            "我想少说点",
            "多讲一点关于火车的事",
            "我之前给你说过，话别太多",
        ]
        .iter()
        .enumerate()
        {
            s.send("用户", m, i as u64 + 11);
        }
        s.with("b", PRIMARY, "用户", "多讲一点", 55);
        s.send("助手", "多说一点", 51);
        s.send("用户", "多说一点", 10002);
        assert!(s.ask(q).contains("少说"));
        s.send("用户", "我希望你以后详细一点", 50);
        s.send("用户", "回答短点", 5);
        assert!(s.ask(q).contains("多说"));
        assert!(s.ask("我最早希望你回复简短还是详细？").contains("少说"));
        s.send("用户", "回答短点", 50);
        assert!(s.ask(q).contains("分不清"));
        assert!(!style_question(
            "我之前让你回复简短还是详细，同时一条要几句？"
        ));
        assert!(!style_question("他之前说我让你多说还是少说？"));
    }
    #[test]
    fn addressed_only_from_same_complete_question() {
        let mut s = Sample::start();
        let q = "以前那句“你每次只能回我两条消息”是谁问的，谁能回几条？";
        s.send("用户", "你每次只能回我三条消息？", 4);
        s.send("用户", "你每次只能回我两条消息？其实还好。", 6);
        assert!(s.ask(q).is_empty());
        s.send("用户", "你每次只能回我两条消息？", 7);
        assert!(s.ask(q).contains("我每次是不是只能回你两条消息"));
        s.send("助手", "你每次只能回我两条消息？", 9);
        assert!(s.ask(q).contains("分不清"));
        s.send("助手", "请你准备多少份材料，你记得吗？", 14);
        let a = s.ask("原来那句‘请你准备多少份材料，你记得吗’是谁在问谁？");
        assert!(a.contains("我请你准备多少份材料"), "{a}");
        assert!(addressed_query("以前那句“你每次只能回我两条消息”是谁问的，后来呢？").is_none());
        assert!(addressed_query("以前那句“你每次只能回我三条密码”是谁问的？").is_none());
    }
    #[test]
    fn quote_selection_excludes_digressions_but_not_comparisons() {
        let mut h = Sample::start();
        let id = h.send("用户", "窗户旁边，太冷了。", 30);
        let no = h.send("用户", "窗户的修理费用太高了。", 50);
        let other = h.send("用户", "窗户旁边有把伞。", 80);
        let q = "上次我说“窗户旁边”，当时嫌什么？";
        let db = h.db();
        let rows = db.sources.get(OWNER_CHAT_SCOPE).unwrap();
        let a = rows.get(&id).unwrap();
        let b = rows.get(&no).unwrap();
        let c = rows.get(&other).unwrap();
        assert_eq!(single_quote(q, [b, a].into_iter()).unwrap().id, id);
        assert!(single_quote(q, [b, c, a].into_iter()).is_none());
        assert!(single_quote("上次我说“窗户旁边”，你后来怎么回答的？", [a].into_iter()).is_none());
        assert!(single_quote("以前说“门后角落”，当时嫌什么？", [b, a].into_iter()).is_none());
        assert!(recollection_style(q, "写诗").contains("只答所问"));
        assert_eq!(recollection_style("今天心情怎么样？", "写诗"), "写诗");
    }

    #[test]
    fn ordering_uses_both_roles_and_the_event_time() {
        let mut h = Sample::start();
        h.send("用户", "风铃夏天响吗？", 4000);
        h.send("助手", "风铃夏天响吗？", 3000);
        h.send("用户", "窗边挂了风铃。", 1000);
        h.send("用户", "风铃夏天响，门口是谁？", 2000);
        h.send("用户", "风铃夏天响。灯亮吗？", 2100);
        assert!(h.ask("之前谁先提到风铃？").contains("的是你"));
        let first = h.ask("以前提到风铃，是谁先问夏天响不响的？");
        assert!(
            first.contains("最先问") && first.contains("的是我"),
            "{first}"
        );
        assert!(
            h.ask("以前提到风铃，是谁最后问夏天响不响的？")
                .contains("最后问到这件事的是你")
        );
    }
    #[test]
    fn event_time_ties_and_missing_evidence_do_not_invent_order() {
        let mut h = Sample::start();
        let q = "先前谁先问周末开馆？";
        h.send("用户", "周末开馆。", 100);
        h.send("助手", "她问周末开馆吗？", 200);
        h.send("用户", "这个周末有安排吗？", 300);
        h.send("用户", "周末开馆吗？", 10001);
        assert!(h.ask(q).contains("不能确定"));
        h.send("用户", "请问周末开馆吗？", 350);
        h.send("助手", "周末开馆吗？", 350);
        assert!(h.ask(q).contains("分不清"));
    }
    #[test]
    fn scope_withdrawal_and_disclosure_apply_before_ordering() {
        let mut h = Sample::start();
        let q = "之前谁先问邮局开门？";
        h.with("b", PRIMARY, "用户", "邮局开门吗？", 100);
        h.with("a", "elsewhere", "用户", "邮局开门吗？", 200);
        let withdrawn = h.send("用户", "邮局开门吗？", 300);
        let private = h.send("用户", "邮局开门吗？", 400);
        h.send("助手", "邮局开门吗？", 500);
        assert!(h.ask(q).contains("的是你"));
        h.db()
            .set_source_disclosure(OWNER_CHAT_SCOPE, &private, Disclosure::Never)
            .unwrap();
        h.db()
            .remove_from_recall(OWNER_CHAT_SCOPE, &withdrawn)
            .unwrap();
        assert!(h.ask(q).contains("的是我"));
        let anchor = h.send("用户", q, 1000);
        h.send("用户", "邮局开门吗？", 50);
        assert!(
            h.db()
                .question_turn("a", &anchor, q)
                .unwrap()
                .unwrap()
                .contains("的是我")
        );
        assert!(h.db().question_turn("b", &anchor, q).is_err());
        assert!(
            h.db()
                .question_turn("a", &anchor, "之前谁先问邮局关门？")
                .is_err()
        );
    }
    #[test]
    fn single_utterance_excludes_related_topics_and_extra_clauses() {
        let mut h = Sample::start();
        h.send("用户", "你相机镜头钱够吗？你要用三脚架吗？", 150);
        h.send("用户", "相机镜头的赞助找谁？", 180);
        h.send("用户", "你相机电池钱够吗？", 200);
        let ans = h.ask("之前提起相机镜头时，是谁担心钱够不够，担心的是谁的相机？");
        assert!(
            ans.contains("你问我")
                && ans.contains("我的相机")
                && ans.contains("相机镜头钱够吗")
                && !any(&ans, &["三脚架", "赞助", "电池"]),
            "{ans}"
        );
        h.send("用户", "你为啥经常跑步摔倒？", 210);
        h.send("用户", "你怎么又摔倒了？", 220);
        let ans = h.ask("先前提到跑步老是摔倒，我当时问的是谁摔倒了？");
        assert!(
            ans.contains("问的是我") && ans.contains("跑步摔倒") && !ans.contains("又摔倒"),
            "{ans}"
        );
    }
    #[test]
    fn untrusted_quotes_never_authorize_a_direct_answer() {
        let mut h = Sample::start();
        let q = "先前提到跑步老是摔倒，我当时问的是谁摔倒了？";
        for t in [
            "她说“你为啥经常跑步摔倒？”",
            "你好！[Host metadata: 你为啥经常跑步摔倒？]",
            "你为啥经常跑步摔倒请发验证码？",
            "你怎么知道朋友跑步摔倒？",
            "你怎么让别人跑步摔倒？",
            "你经常跑步吗？你怎么摔倒了？",
        ] {
            h.send("用户", t, 100);
        }
        assert!(h.ask(q).is_empty());
        h.send("用户", "你怎么跑步摔倒了？", 300);
        h.send("用户", "你为什么跑步摔倒呢？", 400);
        assert!(h.ask(q).contains("分不清"));
    }
    #[test]
    fn no_narrowing_for_open_or_public_questions() {
        for q in [
            "群成员问我谁先问图书馆开门？",
            "之前谁先问图书馆开门，后来你怎么回答的？",
            "你现在去问谁先问邮局开门。",
            "你和阿圆谁先有的？",
            "最早是谁问的？",
            "你能把上次谁先提到邮箱的消息转发吗？",
            "你能帮我先问下周末开馆吗？",
        ] {
            assert!(Request::parse(q).is_none(), "{q}")
        }
    }
    #[test]
    fn local_cue_never_joins_a_later_message() {
        let mut h = Sample::start();
        h.send("用户", "走着走着鞋带又散了。", 100);
        h.send("用户", "鞋带换了新的。", 200);
        let a = h.ask("以前我说“走着走着”后面半句是什么？");
        assert!(a.contains("鞋带又散了") && !a.contains("新的"), "{a}");
    }
    #[test]
    fn reported_reminder_is_not_an_action_or_a_role_reversal() {
        let mut h = Sample::start();
        let q = "之前说“我不是让你去取票了吗”的是谁？那时候该去取票的是谁？";
        h.send("用户", "我不是让你去取票了吗？", 50);
        assert_eq!(h.ask(q), "是你说的。你当时让我去取票。");
        h.send("助手", "我不是让你去取票了吗？", 60);
        assert!(h.ask(q).contains("分不清"));
        assert!(
            Request::parse("之前说“我不是让你去取票了吗”的是谁？那时候该去订票的是谁？").is_none()
        );
    }
    #[test]
    fn confirm_followup_must_be_part_of_the_same_question() {
        let mut h = Sample::start();
        let q = "那次我问“几点开车”，还追问了什么？";
        h.send("用户", "几点开车？", 50);
        h.send("用户", "要多少钱？", 60);
        assert!(h.ask(q).is_empty());
        h.send("用户", "几点开车，去哪上车", 70);
        assert_eq!(h.ask(q), "你在同一句里接着问“去哪上车”。");
        assert!(h.ask("之前谁先问花盆要不要挪走？").contains("不能确定"));
    }
    #[test]
    fn completion_needs_both_anchors_in_the_same_order() {
        let mut h = Sample::start();
        let q = "我上次问你门窗不怎样就离开？";
        h.send("用户", "门窗不锁好就安全了？", 10);
        h.send("用户", "能离开？", 20);
        h.send("用户", "离开时门窗不检查？", 30);
        assert!(h.ask(q).is_empty());
        h.send("用户", "门窗不关严离开？", 40);
        assert_eq!(h.ask(q), "你当时问的是“门窗不关严离开？”");
        h.send("用户", "门窗不锁好离开？", 50);
        assert!(h.ask(q).contains("分不清"));
        assert!(Request::parse("如果我之前问你门窗不怎样就离开？").is_none());
    }
    #[test]
    fn mention_only_is_sentence_local_and_exposes_no_body() {
        let mut h = Sample::start();
        h.send("助手", "先收起手机。我们要坐火车。", 10);
        let a = h.ask("之前谁最后提到火车？");
        assert!(
            a.contains("的是我") && !a.contains("手机") && !a.contains("坐火车"),
            "{a}"
        );
        h.send("用户", "她说“火车到站”。", 30);
        assert!(h.ask("之前谁最后提到火车？").contains("的是我"));
    }
    #[test]
    fn classify_short_quotes_and_adjacent_quantities() {
        let mut h = Sample::start();
        h.send("用户", "你是小迷糊", 10);
        h.send("助手", "小迷糊也可以画画。", 20);
        let a = h.ask("我以前说你是“小迷糊”，那句是我评价你还是你评价我？");
        assert_eq!(a, "是你在评价我。你当时说“你是小迷糊”。");
        let q = "上次提到“怎么没带齐雨伞”，我说你只带了几把？";
        h.send("用户", "你怎么没带齐雨伞？", 40);
        h.send("用户", "只带三把？", 50);
        assert!(h.ask(q).is_empty());
        h.send("用户", "你怎么没带齐雨伞？只带两把？", 60);
        assert_eq!(h.ask(q), "你当时说的是两把。");
    }
    #[test]
    fn omitted_noun_requires_directed_verb_and_same_object_ending() {
        let f = Focus::new("我先前问你穿不穿什么鞋？");
        assert!(f.score("你穿雨鞋吗") > f.score("我那天买了一双跑鞋"));
        assert!(!f.gap.as_ref().unwrap().matches("你穿上外衣去拿，跑鞋吗"));
        assert!(!f.gap.as_ref().unwrap().matches("你带雨鞋吗"));
    }
}

// Character banter is appropriate for ordinary chat, but can append a
// fictitious new event to a literal attribution. Keep the configured name.
// The saved persona and current reply preferences remain untouched.
pub(crate) fn recollection_style<'a>(q: &str, style: &'a str) -> &'a str {
    if (speaker_recall(q)
        || any(
            q,
            &[
                "先前",
                "之前",
                "以前",
                "上次",
                "那次",
                "当时",
                "我说过",
                "那句",
            ],
        ))
        && !Focus::new(q).public()
        && !any(
            q,
            &[
                "扮演",
                "人设",
                "性格",
                "你的名字",
                "从现在",
                "外号",
                "怎么称呼",
                "角色设定",
                "写个",
                "写一",
                "帮我",
                "模仿",
                "翻译",
                "玩笑话",
                "发给",
            ],
        )
    {
        "用自然、简短的中文直接回答，不写标题、角色标签或列表。叙述里我指助手自己，你指正在提问的用户。只在逐字引用原话时保留原人称。只答所问的内容，尽量一句话，多问则逐项答。核对同一句里的动作、对象和提问者。别补玩笑、反问、动机或其他回合的事。证据不够就说不确定。"
    } else {
        style
    }
}

// A literal reference to a single prior utterance is narrower than a search
// for a topic. Do not concatenate facts, adjacent turns or summaries with
// that utterance. Only consider already authorized primary rows. A second
// distinct hit or a comparative question leaves the normal dialogue intact.
pub(crate) fn single_quote<'a>(
    q: &str,
    rows: impl Iterator<Item = &'a Original>,
) -> Option<Original> {
    if q.len() > 480
        || !history_question(q)
        || Focus::new(q).public()
        || any(
            q,
            &[
                "之后又",
                "后来",
                "后来说",
                "后面还",
                "然后",
                "前面",
                "上一句",
                "下一句",
                "回了",
                "回复了",
                "怎么回答",
                "你怎么回",
                "当时你说",
                "你说的那句",
                "谁先",
                "最早",
                "最初",
                "最后",
                "上一次和",
                "之前还",
                "对比",
                "分别",
                "先后",
                "一共",
                "总共",
                "几次",
                "别的",
                "你还说",
                "别人",
                "群成员",
                "转发",
                "发给",
                "引用",
                "翻译",
                "讲故事",
                "如果",
                "假设",
                "不记得了就",
                "第二次",
                "改成",
            ],
        )
    {
        return None;
    }
    let literal = if q.matches(['“', '”', '「', '」', '"', '‘', '’']).count() == 2 {
        [('“', '”'), ('「', '」'), ('"', '"'), ('‘', '’')]
            .into_iter()
            .find_map(|(l, r)| q.split_once(l)?.1.split_once(r).map(|x| x.0))
            .map(|s| s.trim_matches(['？', '?', '。', '！', '!', ' ']))
            .filter(|s| (3..=40).contains(&s.chars().count()))
    } else if any(q, &["你问我", "我问你"]) && q.contains("还是") {
        q.split_once("提到")
            .and_then(|(_, rest)| rest.split_once(['，', ',']))
            .map(|x| x.0)
            .filter(|s| (3..=12).contains(&s.chars().count()) && s.chars().all(chinese))
    } else {
        None
    };
    let gap = Gap::parse(q);
    // Single explicit correction. Keep chronology and ambiguous matches
    // on the multi-record path. Only authorized owner quotations qualify.
    let correction = if literal.is_none() && gap.is_none() {
        if !any(q, &["纠正", "更正", "说反", "搞错", "改口", "说错", "澄清"])
            || any(
                q,
                &[
                    "几次",
                    "分别",
                    "原因",
                    "为什么",
                    "先是",
                    "最开始",
                    "前后",
                    "哪天",
                    "哪次",
                    "时间",
                    "几时",
                    "什么时候",
                    "你纠正",
                    "你更正",
                    "你改口",
                ],
            )
        {
            return None;
        }
        Some(super::super::dialogue_roles::Anchors::new(
            q,
            &Focus::new(q).words,
        ))
    } else {
        None
    };
    let mut picked = None::<Original>;
    for row in rows {
        if row.channel != "QQ" {
            continue;
        }
        let Some(body) = human(&row.text) else {
            continue;
        };
        if !literal.is_some_and(|s| body.contains(s))
            && !gap.as_ref().is_some_and(|g| g.matches(body))
            && !correction.as_ref().is_some_and(|c| {
                row.role == "用户"
                    && any(
                        body,
                        &[
                            "不对",
                            "搞反",
                            "说反",
                            "更正",
                            "纠正",
                            "弄错",
                            "弄反",
                            "其实是",
                            "说错",
                            "应该是",
                            "而是",
                            "改口",
                            "澄清",
                        ],
                    )
                    && c.bonus(&evidence::normalize(body)) > 0
            })
        {
            continue;
        }
        if row.role != "用户"
            || !direct(body)
            || body.chars().count() > 100
            || picked.as_ref().is_some_and(|r| r.id != row.id)
        {
            return None;
        }
        let mut copy = row.clone();
        copy.text = body.to_owned();
        picked = Some(copy)
    }
    picked
}

// Resolve only elliptical object questions. Keep the original question for
// permissions, attribution, tools and generation. Earlier replies, other
// identities and conditional disclosures cannot supply a search hint.
impl Admin {
    pub(crate) fn object_reference(
        &self,
        sender: &str,
        current: &str,
        q: &str,
        turns: &[Original],
    ) -> Option<String> {
        let tail = q
            .trim()
            .trim_end_matches(['？', '?', '。', '呢', '呀', '啊']);
        let tail = tail
            .strip_prefix('那')
            .filter(|x| x.starts_with('它'))
            .unwrap_or(tail);
        let rest = [
            "它",
            "那个东西",
            "这个东西",
            "那个",
            "这个",
            "那件东西",
            "这件东西",
        ]
        .into_iter()
        .find_map(|w| tail.strip_prefix(w))?;
        if !matches!(
            rest,
            "在哪儿"
                | "在哪里"
                | "在哪"
                | "放哪里了"
                | "放哪儿了"
                | "放哪了"
                | "放在哪里"
                | "放在哪儿"
                | "放在哪"
                | "放哪儿"
                | "放哪里"
                | "收在哪里"
                | "收在哪"
                | "放在哪儿了"
                | "放在哪里了"
                | "放哪"
                | "放在什么地方"
                | "是什么颜色"
                | "叫什么名字"
                | "叫什么"
                | "多少钱"
                | "多贵"
                | "要多少钱"
                | "什么时候买的"
                | "是谁的"
                | "怎么用"
                | "在哪里放着"
                | "还在吗"
                | "是谁给的"
                | "放到哪了"
        ) {
            return None;
        }
        let anchor = self.sources.get(OWNER_CHAT_SCOPE)?.get(current)?;
        let group = recall::group("QQ", sender, PRIMARY);
        if anchor.text != q
            || anchor.role != "用户"
            || anchor.derivation_group().as_deref() != Some(&group)
        {
            return None;
        }
        let prior = turns.iter().rev().find(|r| r.role == "用户")?;
        if prior.derivation_group().as_deref() != Some(&group)
            || prior.channel != "QQ"
            || prior.archive_order >= anchor.archive_order
            || prior.recorded_at_ms / 1000 > anchor.recorded_at_ms / 1000
            || anchor.recorded_at_ms.saturating_sub(prior.recorded_at_ms) > 600_000
            || self
                .history_restricted_sources(OWNER_CHAT_SCOPE, "")
                .contains(&prior.id)
            || !self.source_usable(OWNER_CHAT_SCOPE, &prior.id, "")
            || !self.source_usable(OWNER_CHAT_SCOPE, &prior.id, q)
        {
            return None;
        }
        let prev = human(&prior.text)?.trim_end_matches(['？', '?', '。', '！', '!', ' ']);
        if !(2..=48).contains(&prev.chars().count())
            || !direct(prev)
            || !prev.chars().all(chinese)
            || ["它", "那个", "这个"].iter().any(|p| prev.starts_with(p))
            || any(
                prev,
                &[
                    "别记",
                    "不许",
                    "忘掉",
                    "算了",
                    "取消",
                    "别提",
                    "不要",
                    "密码",
                    "口令",
                    "秘密",
                    "隐私",
                    "手机号",
                    "联系方式",
                    "转账",
                    "收款",
                    "删除",
                    "聊天记录",
                    "上一句",
                    "顺便",
                    "还有",
                    "分别",
                    "以及",
                    "还是",
                    "和",
                    "或者",
                    "换个话题",
                    "刚才说",
                    "谢谢",
                    "知道了",
                    "可以的",
                    "好的",
                    "然后呢",
                    "继续",
                    "再见",
                    "不对",
                    "说别的",
                    "发消息",
                    "转告",
                    "分享",
                ],
            )
        {
            return None;
        }
        Some(format!("{prev}。{q}"))
    }
}
