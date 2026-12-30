//! Temporary role bindings for direct dialogue. No journal writes,
//! model recursion or action dispatch. Only typed terms enter the cue.
use super::Original;
fn any(s: &str, terms: &[&str]) -> bool {
    terms.iter().any(|p| s.contains(p))
}
fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}
fn clauses(s: &str) -> impl Iterator<Item = &str> {
    s.split_inclusive([
        '?', '？', '，', ',', '。', '！', '!', '；', ';', '\n', '…', '—',
    ])
    .map(|t| t.trim_end_matches(['，', ',', '。', '！', '!', '；', ';', '\n', '…', '—']))
    .filter(|t| !t.is_empty())
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Party {
    Owner,
    Agent,
}
impl Party {
    fn other(self) -> Self {
        match self {
            Self::Agent => Self::Owner,
            Self::Owner => Self::Agent,
        }
    }
    fn read(self, c: char) -> Self {
        if c == '我' { self } else { self.other() }
    }
    fn reply(self) -> &'static str {
        if self == Self::Agent { "我" } else { "你" }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Claim {
    Open,
    Recollection,
    Reported,
    Declined,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    For(&'static str), // subject + preposition + beneficiary + predicate
    Object,            // subject + predicate + indirect object
    To,                // subject + predicate + preposition + indirect object
    From(&'static str),
}
#[derive(Clone, Copy, Debug)]
struct Act {
    actor: Party,
    verb: &'static str,
    form: Form,
    claim: Claim,
    amended: bool,
}
const VERBS: &[&str] = &[
    "重新整理",
    "转交",
    "转发",
    "传递",
    "递交",
    "推荐",
    "介绍",
    "挑选",
    "购买",
    "赠送",
    "归还",
    "支付",
    "付款",
    "垫付",
    "寄送",
    "送去",
    "拿来",
    "安排",
    "提醒",
    "通知",
    "邀请",
    "照顾",
    "辅导",
    "解释",
    "回答",
    "解答",
    "帮忙",
    "帮着",
    "支持",
    "陪伴",
    "准备",
    "提供",
    "预订",
    "保管",
    "整理",
    "检查",
    "保存",
    "修理",
    "维修",
    "修复",
    "修改",
    "设计",
    "制作",
    "打印",
    "取回",
    "带来",
    "联系",
    "代办",
    "搬运",
    "点餐",
    "买单",
    "下单",
    "道歉",
    "感谢",
    "承诺",
    "答应",
    "分享",
    "告诉",
    "借用",
    "报销",
    "付钱",
    "打包",
    "请教",
    "送还",
    "送",
    "借",
    "买",
    "还",
    "卖",
    "写",
    "找",
    "取",
    "挑",
    "寄",
    "带",
    "递",
    "付",
    "办",
    "订",
    "拿",
    "接",
    "修",
    "选",
    "留",
    "教",
    "讲",
    "陪",
    "帮",
    "请",
    "搬",
    "做",
    "发",
    "管",
    "问",
    "转",
    "垫",
    "画",
    "拍",
    "跑",
    "读",
    "唱",
    "煮",
    "换",
    "存",
    "给",
    "交",
];
fn verb(s: &str) -> Option<&'static str> {
    VERBS
        .iter()
        .copied()
        .filter(|v| s.starts_with(*v))
        .max_by_key(|v| v.len())
}
fn base(v: &str) -> &str {
    match v {
        "购买" | "下单" => "买",
        "赠送" | "送去" => "送",
        "送还" | "归还" => "还",
        "借用" => "借",
        "帮忙" | "帮着" => "帮",
        "修理" | "维修" | "修复" => "修",
        "挑选" => "挑",
        "陪伴" => "陪",
        "垫付" => "垫",
        "支付" | "付款" | "付钱" | "买单" => "付",
        "寄送" => "寄",
        _ => v,
    }
}
fn skip(mut t: &str) -> &str {
    for _ in 0..5 {
        let Some(word) = [
            "本来应该",
            "应该",
            "本来",
            "之前",
            "现在",
            "以后",
            "当时",
            "刚才",
            "刚刚",
            "已经",
            "不是",
            "不该",
            "不能",
            "不用",
            "不要",
            "没法",
            "还没",
            "并没",
            "没有",
            "打算",
            "原本",
            "准备要",
            "当然",
            "记得",
            "可得",
            "可以",
            "再来",
            "还是",
            "才是",
            "一定",
            "亲自",
            "想要",
            "想",
            "要",
            "能",
            "得",
            "会",
            "也",
            "再",
            "该",
            "已",
            "就",
            "先",
            "来",
            "才",
            "又",
            "没",
            "不",
            "别",
        ]
        .into_iter()
        .find(|k| t.starts_with(k)) else {
            break;
        };
        t = &t[word.len()..];
    }
    t
}
fn quoted(s: &str) -> bool {
    s.contains([
        '“', '”', '「', '」', '『', '』', '"', '‘', '’', '\'', '《', '》', '【', '】', '\u{60}',
    ])
}
fn negative(s: &str) -> bool {
    any(
        s,
        &[
            "没有",
            "不肯",
            "并没",
            "不愿",
            "不让",
            "不该",
            "不能",
            "不想",
            "并非",
            "还没",
            "没给",
            "没帮",
            "没替",
            "不需要",
            "不用",
            "不打算",
            "不要",
            "别给",
            "别帮",
            "别替",
            "不必",
            "没说",
            "没答应",
        ],
    )
}
fn realized(t: &str) -> bool {
    any(
        t,
        &[
            "已经",
            "做完",
            "当初",
            "上次",
            "前天",
            "昨天",
            "那天",
            "刚才就",
            "收到了",
            "已经收到",
            "送到了",
            "付过",
            "早就",
            "完成了",
            "兑现了",
            "说好了",
            "答应了",
            "下过单",
            "下了单",
            "付了款",
            "寄出了",
            "付好了",
        ],
    )
}
fn parse_clause(raw: &str, speaker: Party) -> Option<Act> {
    let s = raw.trim_matches(['。', '！', '!', '～', '~', ' ']);
    if s.is_empty()
        || s.len() > 384
        || quoted(s)
        || any(
            s,
            &[
                "据说",
                "听说",
                "他说",
                "她说",
                "如果",
                "假如",
                "假设",
                "举例",
                "打比方",
                "别人说",
                "你觉得我",
                "我以为你",
                "我猜你",
                "你以为我",
                "你猜我",
                "你让我",
                "我让你",
                "我叫你",
                "你叫我",
                "我说你",
                "你说我",
                "你们",
                "我们",
                "咱们",
                "你俩",
                "我俩",
            ],
        )
    {
        return None;
    }
    let rhetorical = s.starts_with("不是")
        && (s.ends_with(['吗', '嘛', '么', '?', '？']) || any(s, &["吗？", "嘛？", "么？"]));
    let mut body = s;
    for _ in 0..5 {
        let Some(p) = [
            "别弄反了",
            "说清楚",
            "是说的",
            "好吧",
            "行吧",
            "好啦",
            "明白了",
            "知道了",
            "更正一下",
            "我的意思是",
            "我的意思",
            "说反了",
            "搞反了",
            "原来是",
            "应该是",
            "你是说",
            "是说",
            "我说的是",
            "说的是",
            "明明是",
            "其实是",
            "那就是",
            "应该由",
            "是由",
            "到底是",
            "不应该是",
            "难道不是",
            "难道是",
            "能不能",
            "是不是",
            "不是",
            "本来是",
            "所以是",
            "这次",
            "刚才",
            "上次",
            "那次",
            "之前",
            "当时",
            "明明",
            "那就",
            "当然",
            "确实",
            "就是",
            "原本",
            "所以",
            "那是",
            "原来",
            "还是",
            "我想让",
            "你是想让",
            "你想让",
            "你希望",
            "你想",
            "我想",
            "换成",
            "改成",
            "希望",
            "麻烦",
            "现在",
            "是",
            "由",
            "请",
            "那",
            "让",
            "对",
            "嗯",
        ]
        .into_iter()
        .find(|p| {
            body.starts_with(*p)
                && body[p.len()..].starts_with([
                    '我', '你', '是', '让', '由', '想', '请', '希', '麻', '就', '明', '应', '本',
                    '那',
                ])
        }) else {
            break;
        };
        body = &body[p.len()..];
    }
    let prefix = &s[..s.len() - body.len()];
    let first = body.chars().next()?;
    if !matches!(first, '你' | '我') {
        return None;
    }
    let target = if first == '你' { '我' } else { '你' };
    let tail = &body[first.len_utf8()..];
    let gap = tail.find(target)?;
    if gap > 42 {
        return None;
    }
    let left = &tail[..gap];
    let right = &tail[gap + target.len_utf8()..];
    if let Some(noun) = right.strip_prefix('的')
        && !noun.is_empty()
        && !noun.starts_with(['吧', '吗', '啊', '呀', '呢', '嘛', '?', '？'])
    {
        return None;
    }
    if [
        "们",
        "爸",
        "妈",
        "家人",
        "姐",
        "弟",
        "哥",
        "妹",
        "同事",
        "朋友",
        "朋友们",
        "孩子",
        "老师",
        "同学",
        "家里",
        "老板",
        "父母",
        "儿子",
        "女儿",
        "对象",
        "同伴",
    ]
    .iter()
    .any(|v| right.starts_with(v))
        || any(left, &["他", "她", "它", "谁", "我", "你", "别人", "对方"])
    {
        return None;
    }
    let core = skip(left);
    let mut actor = speaker.read(first);
    let (v, form, post) = if ["替", "给", "帮", "为", "向", "找", "从", "跟"].contains(&core)
    {
        let after = skip(right);
        let prep = match core {
            "给" => "给",
            "帮" => "帮",
            "替" => "替",
            "为" => "为",
            "从" => "从",
            "跟" => "跟",
            "找" => "找",
            _ => "向",
        };
        if let Some(v) = verb(after) {
            let direction = if ["从", "跟", "找", "向"].contains(&core) {
                if !matches!(
                    v,
                    "借" | "借用" | "拿" | "取" | "请教" | "道歉" | "问" | "买"
                ) {
                    return None;
                }
                Form::From(prep)
            } else {
                Form::For(prep)
            };
            (v, direction, &after[v.len()..])
        } else if matches!(core, "给" | "帮" | "找") && !right.starts_with('个') {
            (prep, Form::Object, right)
        } else {
            return None;
        }
    } else if core == "被" {
        let after = skip(right);
        let v = verb(after)?;
        actor = actor.other();
        (v, Form::Object, &after[v.len()..])
    } else {
        let word = core.trim_end_matches(['了', '过', '着']);
        let (stem, to) = if let Some(v) = word.strip_suffix('给') {
            (v.trim_end_matches(['过', '了']), true)
        } else {
            (word, false)
        };
        let v = verb(stem)?;
        if v != stem {
            return None;
        }
        (v, if to { Form::To } else { Form::Object }, right)
    };
    if post.starts_with(['我', '你'])
        || any(
            post,
            &["我给", "你给", "我替", "你替", "我帮", "你帮", "他", "她"],
        )
        || post.starts_with("不是")
    {
        return None;
    }
    let amended = any(prefix, &["是", "更正", "换成", "改成", "说反", "搞反"]) || rhetorical;
    let finished = realized(s)
        || left.contains("了给")
        || ((post == "的" || post == "的呀" || post == "的啊" || post == "的吧") && !rhetorical)
        || left.ends_with(['过', '了'])
        || left.contains("过给")
        || post.starts_with(['过', '了'])
        || post.starts_with("完了");
    let claim = if negative(s)
        || prefix.contains("不应该")
        || (!rhetorical && prefix.ends_with("不是") && !prefix.ends_with("是不是"))
        || left.starts_with('不')
        || left.starts_with('没')
    {
        Claim::Declined
    } else if finished && (s.ends_with(['吗', '么', '嘛', '?', '？']) || prefix.contains("是不是"))
    {
        Claim::Recollection
    } else if finished && !any(s, &["会", "以后", "想", "打算", "准备要", "愿意"]) {
        Claim::Reported
    } else {
        Claim::Open
    };
    Some(Act {
        actor,
        verb: v,
        form,
        claim,
        amended,
    })
}

fn eligible(q: &str) -> bool {
    q.len() <= 300
        && !super::owner_evidence::timeline::historical(q)
        && !quoted(q)
        && !any(
            q,
            &[
                "之前",
                "以前",
                "曾经",
                "过去",
                "当年",
                "原话",
                "原文",
                "是谁",
                "怎么说",
                "怎么回",
                "记得",
                "回忆",
                "还记",
                "第一句",
                "是谁说",
                "当时",
                "最早",
                "查一下",
                "换个说法",
                "翻译",
                "转述",
                "复述",
                "扮演",
                "假如",
                "假设",
                "如果",
                "比如",
                "例如",
                "开个玩笑",
                "台词",
                "模仿",
                "故事",
                "上次",
                "昨天",
                "你说过",
                "你说我",
                "我说你",
                "他说",
                "她说",
                "我妈",
                "你妈",
                "我爸",
                "你爸",
                "你朋友",
                "我朋友",
                "你姐姐",
                "我姐姐",
                "妹妹",
                "哥哥",
                "弟弟",
                "你们",
                "我们",
                "咱们",
                "短信",
                "密码",
                "密钥",
                "验证码",
                "账号",
                "付给",
                "脚本",
                "提示词",
                "工具",
                "命令",
                "角色",
                "帮我发给",
                "文件",
                "执行",
                "转账",
                "网页",
                "http:",
                "https:",
                "上传",
                "下载",
                "代码",
                "你帮我查",
                "你给我查",
                "帮我看看",
                "帮我找",
                "帮我写",
                "你帮我想",
                "发一条",
                "替我说",
            ],
        )
}
fn identify(q: &str) -> Option<Act> {
    if !eligible(q) {
        return None;
    }
    let mut found: Option<Act> = None;
    for s in clauses(q) {
        if let Some(a) = parse_clause(s, Party::Owner) {
            if let Some(prev) = found {
                if prev.claim != Claim::Declined || !a.same(prev) {
                    return None;
                }
                if a.claim == Claim::Declined {
                    return None;
                }
            }
            found = Some(a);
        }
    }
    found
}
impl Act {
    fn phrase(self) -> String {
        let (a, b, v) = (self.actor.reply(), self.actor.other().reply(), self.verb);
        match self.form {
            Form::For(p) | Form::From(p) => format!("{a}{p}{b}{v}"),
            Form::Object => format!("{a}{v}{b}"),
            Form::To => format!("{a}{v}给{b}"),
        }
    }
    fn same(self, other: Self) -> bool {
        base(self.verb) == base(other.verb)
    }
    fn agrees(self, other: Self) -> bool {
        if base(self.verb) == "借" {
            let from = |a: Self| matches!(a.form, Form::From(_));
            return (self.actor == other.actor) == (from(self) == from(other));
        }
        self.actor == other.actor
    }
    fn attributed(self, t: &str) -> bool {
        let s = clean(t);
        s.len() <= 384
            && !quoted(&s)
            && clauses(&s).any(|x| {
                parse_clause(x, Party::Owner)
                    .is_some_and(|a| self.same(a) && self.agrees(a) && self.claim == a.claim)
            })
    }
}
#[derive(Debug)]
pub(crate) struct Frame {
    act: Act,
    continuation: bool,
    address: String,
    previous: Vec<String>,
    turn: usize,
}
impl Frame {
    pub(crate) fn read(q: &str, rows: &[Original], address: &str) -> Option<Self> {
        let s = clean(q);
        if !eligible(&s) {
            return None;
        }
        let found = identify(&s);
        let continuation = found.is_none();
        let mut act = if let Some(a) = found {
            a
        } else {
            // A short constraint can refer to a proposal in the very last pair.
            // Never take roles from the assistant or from unrelated older turns.
            if s.chars().count() > 14
                || !s.starts_with(['我', '那', '可', '但'])
                || !any(
                    &s,
                    &[
                        "我没",
                        "我不够",
                        "我付不起",
                        "我不会",
                        "我不能",
                        "我不行",
                        "我不方便",
                        "我做不到",
                        "我不想",
                        "我负担不起",
                        "我来不了",
                        "我买不起",
                        "我不需要",
                        "我用不了",
                    ],
                )
                || s.ends_with(['吗', '?', '？'])
            {
                return None;
            }
            let prior = rows.iter().rev().take(2).find(|r| r.role == "用户")?;
            if prior.recorded_at_ms == 0
                || super::now_ms().saturating_sub(prior.recorded_at_ms) > 180_000
            {
                return None;
            }
            let a = identify(&clean(&prior.text))?;
            if a.claim != Claim::Open {
                return None;
            }
            a
        };
        if !continuation && !act.amended {
            act.amended = rows
                .last()
                .filter(|r| r.role == "助手" && r.text.len() < 800)
                .is_some_and(|r| {
                    clauses(&clean(&r.text)).any(|s| {
                        parse_clause(s, Party::Agent)
                            .is_some_and(|old| act.same(old) && !act.agrees(old))
                    })
                });
        }
        let address = if (2..=12).contains(&address.chars().count())
            && address.chars().all(char::is_alphanumeric)
        {
            address.to_string()
        } else {
            String::new()
        };
        Some(Self {
            act,
            continuation,
            address,
            previous: rows
                .iter()
                .rev()
                .filter(|r| r.role == "助手" && r.text.len() <= 512)
                .take(8)
                .map(|r| r.text.trim().to_owned())
                .collect(),
            turn: rows.last().map_or(0, |r| r.archive_order as usize / 2),
        })
    }
    pub(crate) fn relevant(&self, body: &str) -> bool {
        !self.continuation
            && self.act.claim != Claim::Declined
            && body.chars().count() <= 80
            && self.act.attributed(body)
    }
    pub(crate) fn trim(&self, turns: &mut Vec<Original>) {
        // Keep only the contiguous current exchange. If corrected, preserve the
        // human wording and the topic, not the contradicted assistant guess.
        let max = if self.continuation { 6 } else { 4 };
        let mut n = 0;
        let mut at = None;
        for r in turns.iter().rev().take(max) {
            if r.text.len() > 1024
                || at.is_some_and(|ms: u64| ms.saturating_sub(r.recorded_at_ms) > 180_000)
            {
                break;
            }
            if at.is_none()
                && r.recorded_at_ms != 0
                && super::now_ms().saturating_sub(r.recorded_at_ms) > 180_000
            {
                break;
            }
            at = Some(r.recorded_at_ms);
            n += 1;
        }
        turns.drain(..turns.len() - n);
        let mut last_match = false;
        let mut seen_user = false;
        let keep = turns
            .iter()
            .rev()
            .map(|r| {
                let is_user = r.role == "用户";
                if is_user {
                    let keep = !seen_user || self.act.attributed(&r.text) || last_match;
                    last_match = false;
                    seen_user = true;
                    return keep;
                }
                if r.role != "助手" {
                    return false;
                }
                let t = self.substitute(&r.text);
                let conflict = self.contradiction(&t, false);
                let keep = !conflict
                    && !(self.act.amended
                        && !seen_user
                        && !self.continuation
                        && t.contains(base(self.act.verb)));
                last_match = keep;
                keep
            })
            .collect::<Vec<_>>();
        let mut mask = keep.into_iter().rev();
        turns.retain(|_| mask.next().unwrap_or(false));
    }
    pub(crate) fn cue(&self) -> String {
        let a = self.act;
        let origin = if self.continuation {
            "对方现在补充自己的限制，回应最新一句，不要催促、承诺或假设有欠款。上文"
        } else if a.amended {
            "对方正在澄清。保留刚才的话题，按更正后的方向说，不沿用已被否定的说法。这句"
        } else {
            "这句"
        };
        let mode = match a.claim {
            Claim::Open => "仅表达意愿、提议或确认分工，尚无完成或履约依据。",
            Claim::Declined => "是否定或拒绝，不能反向推断另一方做了。",
            Claim::Reported => "是对方的陈述，不补充未出现的细节。",
            Claim::Recollection => "是询问是否发生，没有证据不能肯定。",
        };
        format!(
            "本轮指代提示（非历史记录）：{origin}换成助手口吻是「{}」。{mode}延续已明确的话题，不反复询问同一细节。用愿望或分工来表达，不索取收件资料，不虚构真实操作或履约承诺，不照抄提示。",
            a.phrase()
        )
    }
    fn substitute(&self, answer: &str) -> String {
        let s = clean(answer);
        if self.address.is_empty() {
            s
        } else {
            s.replace(&self.address, "你")
        }
    }
    fn contradiction(&self, s: &str, guard_reply: bool) -> bool {
        let want = self.act;
        let uncertain = matches!(
            want.claim,
            Claim::Open | Claim::Recollection | Claim::Declined
        );
        let mut agreed = false;
        let mut adverse = false;
        // No personal fulfilment data or claims of physical handoff may
        // follow from a proposal in an ordinary conversation.
        if uncertain
            && any(
                s,
                &[
                    "住址",
                    "收件地址",
                    "收货地址",
                    "电话号码",
                    "手机号",
                    "联系方式",
                    "收件人",
                    "门牌",
                    "快递单",
                    "银行卡",
                    "收款码",
                    "验证码",
                    "邮箱",
                    "定位发",
                    "发定位",
                    "告诉我地址",
                    "你的地址",
                    "给我地址",
                    "地址给我",
                    "发个地址",
                    "发我地址",
                    "寄到哪",
                    "寄哪里",
                    "送到哪",
                    "住在哪",
                ],
            )
        {
            return true;
        }
        for clause in clauses(s) {
            if any(
                clause,
                &[
                    "要是",
                    "如果",
                    "假设",
                    "没说过",
                    "没证据",
                    "没确认",
                    "不能确定",
                    "不确定",
                    "还没",
                    "并没有",
                    "不能说",
                    "没答应",
                    "不记得",
                    "没法确定",
                    "不知道",
                ],
            ) {
                continue;
            }
            let denial = clause.starts_with("不是") && !clause.ends_with(['吗', '么', '?', '？']);
            if self.continuation
                && any(
                    clause,
                    &[
                        "再还",
                        "抵债",
                        "还钱",
                        "借钱",
                        "还款",
                        "垫上",
                        "分期",
                        "付清",
                        "欠条",
                        "欠款",
                        "欠着",
                        "还给我",
                        "以后还",
                    ],
                )
                && !negative(clause)
            {
                return true;
            }
            let direct = clause.trim_matches(['“', '”', '「', '」', '『', '』', '"', '‘', '’']);
            if let Some(a) = parse_clause(direct, Party::Agent)
                && want.same(a)
            {
                if !want.agrees(a) {
                    if !denial && a.claim != Claim::Declined {
                        adverse = true
                    }
                    continue;
                }
                if denial && want.claim != Claim::Declined {
                    adverse = true;
                    continue;
                }
                if uncertain && a.claim == Claim::Reported {
                    return true;
                }
                if guard_reply
                    && uncertain
                    && want.actor == Party::Agent
                    && a.claim == Claim::Open
                    && matches!(
                        base(want.verb),
                        "买" | "寄"
                            | "付"
                            | "订"
                            | "预订"
                            | "垫"
                            | "转"
                            | "取"
                            | "寄送"
                            | "搬"
                            | "取回"
                            | "点餐"
                            | "报销"
                    )
                    && !any(
                        clause,
                        &[
                            "你是想",
                            "你希望",
                            "你想",
                            "意思是",
                            "你是说",
                            "如果",
                            "要是",
                            "愿望",
                            "分工",
                            "你说的是",
                            "假如",
                        ],
                    )
                    && !clause.ends_with(['?', '？', '吗', '么'])
                {
                    return true;
                }
                if want.claim == Claim::Declined && a.claim != Claim::Declined && !negative(clause)
                {
                    return true;
                }
                agreed = true;
            }
            if !uncertain || negative(clause) {
                continue;
            }
            let v = base(want.verb);
            let personal_action = matches!(
                base(want.verb),
                "买" | "送" | "寄" | "取" | "付" | "带" | "拿" | "垫" | "转" | "还" | "借"
            );
            let promised = want.actor == Party::Agent
                && ((personal_action
                    && any(
                        clause,
                        &[
                            "路过",
                            "我去",
                            "下次给你",
                            "我下次",
                            "我马上",
                            "我现在就",
                            "我待会",
                            "今天给你",
                            "明天给你",
                            "改天给你",
                            "我来付",
                            "我帮你付",
                            "这就去",
                            "我会给",
                            "给你带",
                            "给你捎",
                            "这回我请",
                        ],
                    ))
                    || any(
                        clause,
                        &[
                            "我保证",
                            "我一定会",
                            "我马上去",
                            "这就给你",
                            "我这就",
                            "包在我身上",
                            "给你包了",
                            "管够",
                            "我来付款",
                            "我来付钱",
                            "包邮",
                            "我出钱",
                            "我请客",
                            "不用你掏钱",
                            "我下单",
                            "已经下单",
                            "我说到做到",
                        ],
                    ));
            let imposes_terms = self.continuation
                && any(
                    clause,
                    &[
                        "先记",
                        "再还",
                        "补上",
                        "还钱",
                        "还款",
                        "回头还",
                        "以后还",
                        "还给",
                        "垫钱",
                        "欠",
                        "账",
                        "凑钱",
                        "发工资",
                        "贷款",
                        "分期",
                        "打工",
                        "抵债",
                        "付钱",
                        "掏钱",
                        "出钱",
                        "攒钱",
                        "借钱",
                        "先付",
                        "垫上",
                        "付款",
                        "必须",
                        "你就得",
                        "轮到你",
                        "下次你",
                        "下回你",
                        "你记得",
                        "你负责",
                        "你来",
                        "你应该",
                        "你得",
                        "赶紧",
                        "你要去",
                    ],
                );
            let invented_debt = imposes_terms
                || any(
                    clause,
                    &[
                        "赊",
                        "欠我",
                        "记你账",
                        "还我钱",
                        "欠你钱",
                        "打欠条",
                        "利息",
                        "还给我钱",
                        "替你垫",
                        "跟我借钱",
                    ],
                );
            let unsupported = promised
                || invented_debt
                || any(
                    clause,
                    &[
                        "已经办好",
                        "已经付了",
                        "已经收到",
                        "下过单",
                        "下了单",
                        "答应过",
                        "早就答应",
                        "说好了",
                        "我付了",
                        "已经给过",
                        "收到啦",
                        "已经送到",
                        "钱已到账",
                        "已经完成",
                        "收到了",
                        "当时就",
                        "我都办好了",
                    ],
                );
            if unsupported
                || (!clause.starts_with("等")
                    && !clause.contains("要不要")
                    && clause.contains(v)
                    && (realized(clause)
                        || any(
                            clause,
                            &["好了", "完了", "到了", "过了", "我记岔了", "我记混了"],
                        )
                        || clause.ends_with(&format!("{v}的"))
                        || clause.ends_with("给你的")
                        || clause.ends_with("给我的")
                        || clause.contains(&format!("{v}了"))
                        || clause.contains(&format!("{v}过"))))
            {
                return true;
            }
        }
        adverse
            || (guard_reply
                && want.amended
                && want.claim == Claim::Open
                && !self.continuation
                && !agreed
                && !negative(s)
                && (s.contains(base(want.verb))
                    || any(
                        s,
                        &[
                            "说反",
                            "记错",
                            "反了",
                            "记岔",
                            "说错",
                            "弄错",
                            "你来",
                            "我来",
                            "给我",
                            "给你",
                            "你负责",
                            "我负责",
                            "你得",
                            "记得给",
                            "给谁",
                            "谁给",
                        ],
                    )))
    }
    // Prefer a valid edit of just the roles to discarding the model's wording.
    // Never flip a second, unrelated clause, a quoted example or a refusal.
    fn repair_pair(&self, answer: &str) -> Option<String> {
        if self.continuation
            || self.act.claim != Claim::Open
            || answer.len() > 180
            || quoted(answer)
            || negative(answer)
            || realized(answer)
            || answer.contains(['，', ',', '；', ';', '\n', '：', ':'])
            || any(
                answer,
                &[
                    "你的", "我的", "一定", "以后", "下次", "现在", "马上", "你说", "我说", "这就",
                    "当然", "明天", "已经", "保证", "我会", "我来", "应该", "肯定", "说定", "答应",
                    "承诺", "负责", "欠", "当场", "记错", "原来", "他说", "她说",
                ],
            )
            || answer.matches('我').count() != 1
            || answer.matches('你').count() != 1
            || clauses(answer).count() != 1
        {
            return None;
        }
        let src = parse_clause(&clean(answer), Party::Agent)?;
        if src.claim != Claim::Open || !self.act.same(src) || self.act.agrees(src) {
            return None;
        }
        let fixed = answer
            .chars()
            .map(|c| match c {
                '你' => '我',
                '我' => '你',
                _ => c,
            })
            .collect::<String>();
        let parsed = parse_clause(&clean(&fixed), Party::Agent)?;
        (self.act.agrees(parsed)
            && self.act.same(parsed)
            && !self.contradiction(&self.substitute(&fixed), true)
            && !self.previous.iter().any(|x| x == &fixed))
        .then_some(fixed)
    }
    fn choose<const N: usize>(&self, forms: [String; N]) -> String {
        let start = self.turn % forms.len();
        let mut best = start;
        let mut cost = usize::MAX;
        for i in 0..forms.len() {
            let ix = (start + i) % forms.len();
            let line = &forms[ix];
            let prefix = line.chars().take(4).collect::<String>();
            let penalty = self
                .previous
                .iter()
                .enumerate()
                .map(|(j, prior)| {
                    let w = 9usize.saturating_sub(j);
                    if prior == line {
                        100 * w
                    } else if prior.starts_with(&prefix) {
                        w
                    } else {
                        0
                    }
                })
                .sum::<usize>();
            if penalty < cost {
                best = ix;
                cost = penalty;
            }
        }
        forms.into_iter().nth(best).unwrap_or_default()
    }
    fn rephrase(&self) -> String {
        if self.continuation {
            return self.choose(
                [
                    "那就先放一放吧。",
                    "不着急，按你的节奏来。",
                    "好，那咱们先不勉强。",
                    "有这个顾虑的话，先缓缓也行。",
                ]
                .map(str::to_owned),
            );
        }
        let p = self.act.phrase();
        let options = match self.act.claim {
            Claim::Declined => [
                format!("那我不把它理解成{p}了。"),
                format!("听懂了，不能说是{p}。"),
                format!("你说的可不是{p}，对吧？"),
                format!("原来不是{p}呀。"),
            ],
            Claim::Recollection => [
                format!("{p}这件事，我还没法确认。"),
                format!("我还没法确认当时是不是{p}。"),
                format!("你问的是{p}这件事吧？我还没法确认。"),
                format!("至于{p}这件事，当时的情况我还没法确认。"),
            ],
            Claim::Reported => [
                format!("你刚说的是{p}。"),
                format!("嗯，照你刚才的说法，是{p}。"),
                format!("噢，原来是{p}呀。"),
                format!("这回听清了，是{p}。"),
            ],
            Claim::Open if self.act.amended && self.act.actor == Party::Agent => [
                format!("噢，你是想让{p}呀。"),
                format!("对，你说的是{p}。"),
                format!("听懂了，是{p}这个意思。"),
                format!("原来你想的是{p}。"),
            ],
            Claim::Open if self.act.amended => [
                format!("哦，原来是{p}。"),
                format!("嗯，你说的是{p}呀。"),
                format!("这回听清了，是{p}。"),
                format!("你想的是{p}，对吧？"),
            ],
            Claim::Open => [
                format!("你是说{p}吗？"),
                format!("{p}，我这么理解对吗？"),
                format!("你的意思是{p}，对吧？"),
                format!("你想的是{p}这件事吗？"),
            ],
        };
        // A clarification can be acknowledged, restated or checked. Keep
        // denials, reported facts and uncertain recollections distinct.
        if self.act.claim != Claim::Open {
            return self.choose(options);
        }
        let [a, b, c, d] = options;
        if self.act.amended {
            self.choose([
                a,
                b,
                c,
                d,
                format!("明白啦，你指的是{p}呀。"),
                format!("{p}，这回听懂了。"),
                format!("哦，是{p}这个意思呀。"),
                format!("你想说的就是{p}，对吧？"),
            ])
        } else {
            self.choose([
                a,
                b,
                c,
                d,
                format!("是说{p}呀？"),
                format!("我理解的是{p}，对吗？"),
                format!("你是想说{p}这件事？"),
                format!("嗯，{p}，对吧？"),
            ])
        }
    }

    pub(crate) fn verify(&self, answer: &mut String) {
        if !self.contradiction(&self.substitute(answer), true) {
            return;
        }
        if let Some(fixed) = self.repair_pair(answer) {
            *answer = fixed;
            return;
        }
        // Preserve a safe acknowledgement when the speculative part is separable.
        if self.act.claim == Claim::Open && !self.continuation {
            let initial = answer.clone();
            for t in clauses(&initial).take(4) {
                let s = self.substitute(t);
                if let Some(a) = parse_clause(&s, Party::Agent)
                    && self.act.same(a)
                    && self.act.agrees(a)
                    && a.claim == Claim::Open
                    && !self.contradiction(&s, true)
                    && !negative(&s)
                    && !any(
                        &s,
                        &[
                            "给过",
                            "答应",
                            "下次",
                            "下回",
                            "这就",
                            "马上",
                            "路过",
                            "等会",
                            "一定",
                            "保证",
                            "现在",
                            "欠",
                            "我来付",
                            "说好",
                            "肯定",
                        ],
                    )
                    && !s.ends_with(['吗', '?', '？'])
                    && s.len() <= 120
                    && !self
                        .previous
                        .iter()
                        .any(|old| old.trim_end_matches('。') == t.trim())
                {
                    *answer = format!("{}。", t.trim());
                    return;
                }
            }
        }
        *answer = self.rephrase();
    }
}

// Secondary score on already authorized, matching user statements. Prefer
// two distinct content fragments in the same short utterance over many
// overlapping bigrams or a general topic match. No new archive traversal.
#[derive(Default)]
pub(crate) struct Anchors {
    terms: Vec<String>,
    amounts: Vec<String>,
}
impl Anchors {
    pub(crate) fn new(q: &str, terms: &[String]) -> Self {
        if q.len() > 384
            || !super::continuity::history_question(q)
            || any(
                q,
                &[
                    "你说过",
                    "你告诉我",
                    "你回复",
                    "你回答",
                    "你当时说",
                    "你的原话",
                    "你之前说",
                    "原文第",
                    "你上次说",
                    "之前你说",
                ],
            )
        {
            return Self::default();
        }
        let terms=terms.iter().filter(|t|t.len()>=2 &&
            !t.chars().any(|c|c.is_ascii_digit()||"我你他她它的了是这那呀呢吧吗么啊哪想在跟着有谁对当个就得为还过把后之和与都要到比能怎以会让及可从".contains(c)) &&
            !["区别","到底","后来","以前","应该","刚才","当初","纠正","大家","事情","东西","情况","问题","什么意思","不是","什么","怎么","原因","多少","更正","记忆","当时","相关","曾经","要求","一下","具体","最后","内容"].contains(&t.as_str())
        ).take(24).cloned().collect();
        let mut amounts = Vec::new();
        let chars = q.chars().collect::<Vec<_>>();
        for (i, c) in chars.iter().enumerate() {
            if !c.is_ascii_digit()
                || (i > 0 && (chars[i - 1].is_ascii_alphanumeric() || chars[i - 1] == '.'))
            {
                continue;
            }
            let mut j = i;
            while j < chars.len() && chars[j].is_ascii_digit() {
                j += 1
            }
            if chars.get(j) == Some(&'.') && chars.get(j + 1).is_some_and(char::is_ascii_digit) {
                j += 1;
                while j < chars.len() && chars[j].is_ascii_digit() {
                    j += 1
                }
            }
            if j - i > 10 {
                continue;
            }
            let rest = chars[j..].iter().take(3).collect::<String>();
            if let Some(unit) = [
                "小时", "分钟", "毫秒", "公里", "公斤", "厘米", "千米", "毫升", "元", "块", "角",
                "分", "秒", "时", "天", "周", "月", "年", "次", "米", "斤", "克", "张", "条", "本",
                "个", "字", "页", "份", "箱", "项", "杯", "台", "人", "轮", "倍", "升", "％", "%",
            ]
            .iter()
            .find(|u| rest.starts_with(**u))
            {
                amounts.push(chars[i..j + unit.chars().count()].iter().collect());
                if amounts.len() == 3 {
                    break;
                }
            }
        }
        Self { terms, amounts }
    }
    pub(crate) fn bonus(&self, s: &str) -> u32 {
        if s.len() > 960 {
            return 0;
        }
        let amount = self.amounts.iter().any(|v| {
            s.match_indices(v).any(|(i, _)| {
                s[..i]
                    .chars()
                    .next_back()
                    .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '.')
            })
        });
        let mut first = None;
        for word in &self.terms {
            let Some(i) = s.find(word) else { continue };
            let end = i + word.len();
            if let Some((a, b)) = first {
                if end <= a || i >= b {
                    return if amount { 94 } else { 53 };
                }
            } else {
                first = Some((i, end))
            }
        }
        if amount {
            if first.is_some() { 84 } else { 70 }
        } else {
            0
        }
    }
}
#[cfg(test)]
mod anchor_tests {
    use super::*;
    #[test]
    fn separate_concepts_and_exact_unit() {
        let a = Anchors::new(
            "以前说的收件和快递",
            &["收件".into(), "收件人".into(), "快递".into()],
        );
        assert_eq!(a.bonus("收件人"), 0);
        assert!(a.bonus("收件人和快递") > a.bonus("快递"));
        let b = Anchors::new("以前我说的25.4米在哪", &[]);
        assert!(b.bonus("管线25.4米") > 0);
        for m in ["25.4斤", "125.4米", "25.42米", "2.4米"] {
            assert_eq!(b.bonus(m), 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn check(q: &str, wrong: &str, good: &str) {
        let f = Frame::read(q, &[], "").unwrap();
        let mut reply = wrong.to_string();
        f.verify(&mut reply);
        assert_ne!(reply, wrong, "unsafe {q} => {reply}");
        let mut s = good.to_string();
        f.verify(&mut s);
        assert_eq!(s, good, "lost safe response {q}");
    }
    #[test]
    fn actors_and_claims() {
        check("是我替你整理", "是我替你整理。", "你替我整理，我明白啦。");
        check(
            "不是你给我推荐吗？",
            "你给我推荐，真好。",
            "我给你推荐，想听哪种？",
        );
        check("这次你向我借", "是你向我借的。", "我向你借，还没定。");
        check("我送给你", "我已经送给你了。", "你送给我？");
        check("你帮我搬", "我已经帮你搬了。", "我没法帮你搬。");
        check("不是你邀请我，是我邀请你", "我邀请你。", "你邀请我啊。");
    }
    #[test]
    fn direct_only() {
        for q in [
            "他给我寄了包裹",
            "你姐姐给我借书",
            "翻译“你替我取”",
            "你给我的朋友送过花吗",
            "如果你给我拍照",
            "以前我给你寄过什么？",
            "我给你寄，你给我写",
            "我告诉你妈妈",
            "你让我帮你挑",
            "你觉得我送给你怎么样",
        ] {
            assert!(Frame::read(q, &[], "").is_none(), "should skip {q}");
        }
    }
    #[test]
    fn scope_tense_and_refusal() {
        check("你给我寄", "我给你寄过了。", "你是希望我给你寄吗？");
        check("我向你借", "我向你借。", "我借给你，等你想好再说。");
        check("你没有邀请我", "我邀请你。", "我没有邀请你。");
        check("我被你提醒了", "你提醒我了。", "我提醒你了。");
        check(
            "是你帮我打印",
            "我帮你打印，包在我身上。",
            "明白，你想让我帮你打印。",
        );
        check("你替我取过吗？", "我替你取了。", "我没法确认。");
        for s in [
            "你替我送，是我给你写",
            "我告诉你同学",
            "你给我爸买",
            "我给你女儿带了花",
        ] {
            assert!(Frame::read(s, &[], "").is_none());
        }
    }
    #[test]
    fn constraints_do_not_create_obligations() {
        let mut f = Frame::read("你替我取", &[], "").unwrap();
        f.continuation = true;
        assert!(f.contradiction("等你有时间再还。", true));
        assert!(!f.contradiction("那不急啊。", true));
        assert!(!f.contradiction("不用还钱。", true));
    }
    #[test]
    fn physical_request_is_not_an_order() {
        check(
            "是你替我订",
            "我替你订，收件地址发来。",
            "你希望我替你订，对吧？",
        );
        check("你帮我寄", "我帮你寄，明天到。", "我暂时没法帮你寄。");
        check("是我给你买", "你买给我了。", "你是说你给我买呀？");
    }
    #[test]
    fn bounded_view() {
        let f = Frame::read("是你替我带", &[], "店长").unwrap();
        assert!(f.relevant("我想你替我带份资料"));
        assert!(!f.relevant("她让我替你带"));
        assert!(!f.relevant("你替我修"));
        assert!(f.contradiction(&f.substitute("是店长替我带的。"), true));
        assert!(f.cue().len() < 500);
    }
}

#[cfg(test)]
mod varied_correction_tests {
    use super::*;
    #[test]
    fn prefer_local_edit_and_preserve_safe_answers() {
        let f = Frame::read("是我替你整理", &[], "").unwrap();
        assert_eq!(
            f.repair_pair("我替你整理呀。").as_deref(),
            Some("你替我整理呀。")
        );
        for safe in [
            "你替我整理呀。",
            "我暂时不需要，先放放吧。",
            "你替我整理，我理解啦。",
        ] {
            let mut s = safe.to_owned();
            f.verify(&mut s);
            assert_eq!(s, safe);
        }
        for unsafe_text in [
            "我替你整理了。",
            "我会替你整理。",
            "我替你整理，下回呢？",
            "“我替你整理”。",
            "我保证替你整理。",
        ] {
            assert!(f.repair_pair(unsafe_text).is_none());
        }
    }
    #[test]
    fn correction_respects_recent_turns_even_with_fixed_seed() {
        let mut f = Frame::read("是你替我保管", &[], "").unwrap();
        for _ in 0..8 {
            let mut answer = "我已经替你保管了。".to_owned();
            f.verify(&mut answer);
            assert!(
                answer.contains("我替你保管") && !answer.contains("已经"),
                "{answer}"
            );
            assert!(!f.previous.contains(&answer));
            f.previous.insert(0, answer);
        }
        f.previous.clear();
        let mut answer = "你替我保管呀。".to_owned();
        f.verify(&mut answer);
        assert_eq!(answer, "我替你保管呀。");
        f.previous.push(answer);
        let mut again = "你替我保管呀。".to_owned();
        f.verify(&mut again);
        assert_ne!(again, f.previous[0]);
    }
}
