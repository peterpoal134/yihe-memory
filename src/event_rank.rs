//! Query-local frame matching. An action has participants with different roles.
//! Only compare spans inside a clause. These features are soft hints after
//! authorization and exact-field checks, never a reason to reveal more text.
use std::collections::HashMap;

fn has(s: &str, terms: &[&str]) -> bool {
    terms.iter().any(|t| s.contains(t))
}
fn clauses(text: &str) -> impl Iterator<Item = &str> {
    text.split(['。', '！', '？', ';', '；', '，', ',', '\n', '!', '?'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
}
fn intro(s: &str) -> &str {
    let mut stripped = s;
    for v in [
        "请问",
        "能不能告诉我",
        "你还记得",
        "还记得",
        "我想知道",
        "我记得",
        "上回",
        "上次",
        "当时",
        "之前",
        "后来",
        "刚才",
        "到底",
        "是",
    ] {
        stripped = stripped.strip_prefix(v).unwrap_or(stripped);
    }
    stripped
}
fn compact_name(s: &str) -> bool {
    let mut it = s.chars();
    matches!(it.next(), Some('小' | '老' | '阿'))
        && it
            .next()
            .is_some_and(|c| matches!(c, '\u{3400}'..='\u{9fff}'))
        && !has(
            &s[..6],
            &[
                "小时", "小区", "小队", "小学", "小孩", "小组", "小狗", "小猫", "小朋", "小宝",
                "小心", "小名", "小车", "小事", "小镇", "老家", "老爸", "老妈", "老年", "老式",
                "老旧", "老师", "老板", "老人", "老公", "老婆",
            ],
        )
}
fn name_at_start(s: &str) -> Option<&str> {
    let first = s.chars().next()?;
    if first.is_ascii_uppercase() {
        let word = s.split(|ch: char| !ch.is_ascii_alphabetic()).next()?;
        if (2..=24).contains(&word.len()) {
            return Some(word);
        }
    }
    if !"赵钱孙李周吴郑王冯陈褚卫蒋沈韩杨朱秦许何吕张孔曹严华金魏陶姜谢邹苏潘葛范彭鲁韦马苗方任袁柳唐罗薛伍余米贝姚汪江杜钟陆尹徐贾蔡田胡高林郭黄刘程叶宋萧肖邓董梁朱丁顾贺白孟邱夏蒋乔毛戴".contains(first) {return None}
    for n in [2, 3] {
        let Some(candidate) = s.get(..n * 3) else {
            continue;
        };
        if !candidate
            .chars()
            .all(|ch| matches!(ch, '\u{3400}'..='\u{9fff}'))
        {
            continue;
        }
        let rest = &s[n * 3..];
        if rest.is_empty()
            || rest.starts_with([
                '把', '给', '借', '还', '交', '的', '是', '买', '寄', '让', '将', '找', '留', '去',
                '请', '说', '帮', '从', '向', '跟', '和', '收', '送', '打', '做', '发', '时', '接',
                '办', '了', '在', '拿', '转', '保', '要', '签', '带', '回', '写', '订', '提',
            ])
        {
            return Some(candidate);
        }
    }
    None
}
fn named(s: &str) -> Option<&str> {
    let s = s.trim_start_matches(['了', '的', '过', ' ']);
    if compact_name(s) {
        return Some(&s[..6]);
    }
    if let Some(family) = s.strip_prefix('我').or_else(|| s.strip_prefix('你'))
        && let Some(n) = KIN.iter().find(|n| family.starts_with(**n))
    {
        return Some(n);
    }
    ["他", "她", "我", "你", "经理", "老师", "医生"]
        .iter()
        .chain(KIN)
        .find(|n| s.starts_with(**n))
        .copied()
        .or_else(|| name_at_start(s))
}
const INBOUND: &[&str] = &["从", "向", "找", "跟"];
const OUTBOUND: &[&str] = &[
    "给", "替", "帮", "送", "让", "请", "托", "还", "交", "借", "告诉", "通知", "邀请", "转交",
    "委托", "寄", "递", "发",
];
fn at_target(before: &str, after: &str) -> Option<bool> {
    let before = before.trim_end_matches(['了', '过', '的', ' ']);
    if before.ends_with("交给") || before.ends_with("借给") || before.ends_with("送给") {
        return Some(true);
    }
    if INBOUND.iter().any(|m| before.ends_with(m))
        && (has(
            after,
            &[
                "借", "拿", "取", "收到", "要", "获", "领", "带走", "学", "买", "手里", "那里",
                "这里",
            ],
        ) || before.ends_with('从'))
    {
        return Some(false);
    }
    if OUTBOUND.iter().any(|m| before.ends_with(m)) {
        return Some(true);
    }
    None
}

#[derive(Default)]
struct Participants {
    // 'to' is the beneficiary, recipient or requested actor. Reversing an
    // inbound construction changes surface order without changing the pair.
    from: String,
    to: String,
    together: String,
}
fn relation(s: &str) -> Participants {
    let mut rel = Participants::default();
    for clause in clauses(s).take(12) {
        let c = intro(clause);
        let actor = named(c);
        for (pos, _) in c.char_indices().take(100) {
            if pos == 0 {
                continue;
            }
            let left = &c[..pos];
            let right = &c[pos..];
            let inbound_or_outbound = at_target(left, right);
            let companion = left.ends_with(['和', '跟', '与', '同']);
            if inbound_or_outbound.is_none() && !companion {
                continue;
            }
            let Some(target) = named(right) else { continue };
            if !right.starts_with(target) {
                continue;
            }
            let tail = &right[target.len()..];
            if let Some(out) = at_target(left, tail) {
                let subject = actor.filter(|x| *x != target).unwrap_or("");
                if out {
                    rel.from = subject.into();
                    rel.to = target.into()
                } else {
                    rel.from = target.into();
                    rel.to = subject.into()
                }
                return rel;
            }
            if left.ends_with(['和', '跟', '与', '同'])
                && (left.chars().count() == 1 || actor == Some("我") || target == "我")
            {
                rel.together = (if target == "我" {
                    actor.unwrap_or("")
                } else {
                    target
                })
                .to_owned();
            }
        }
    }
    rel
}
fn part(s: &str, name: &str) -> bool {
    !name.is_empty() && s.contains(name)
}
impl Participants {
    fn active(&self) -> bool {
        !(self.from.is_empty() && self.to.is_empty() && self.together.is_empty())
    }
    fn score(&self, s: &str, words: &[String]) -> i32 {
        if !self.active() {
            return 0;
        }
        if !self.together.is_empty() {
            if !part(s, &self.together) {
                return 0;
            }
            return if clauses(s)
                .take(12)
                .any(|c| c.contains('我') && c.contains(&self.together))
            {
                26
            } else if s.contains(['和', '跟', '与']) {
                -22
            } else {
                0
            };
        }
        let mut best = None;
        for c in clauses(s).take(12) {
            if !part(c, &self.to) && !part(c, &self.from) {
                continue;
            }
            let observed = relation(c);
            let mut score = 0;
            for (want, actual, opposite) in [
                (&self.from, &observed.from, &observed.to),
                (&self.to, &observed.to, &observed.from),
            ] {
                if want.is_empty() {
                    continue;
                }
                score += if want == actual {
                    24
                } else if want == opposite {
                    -54
                } else if !actual.is_empty() {
                    -12
                } else {
                    0
                };
            }
            if score > 0 {
                let relevant = |t: &str| words.iter().any(|w| t.contains(w));
                if relevant(c) {
                    score += 10
                } else if relevant(s) {
                    score -= 28
                }
            }
            best = Some(best.map_or(score, |b: i32| b.max(score)));
        }
        best.unwrap_or(0)
    }
}
const KIN: &[&str] = &[
    "父亲", "母亲", "爸爸", "妈妈", "爸妈", "哥哥", "姐姐", "弟弟", "妹妹", "爱人", "儿子", "女儿",
    "孩子", "外婆", "外公", "爷爷", "奶奶", "男友", "女友", "同事", "同学", "朋友", "搭档", "对象",
    "舅舅", "邻居", "表哥", "表妹", "表姐", "表弟",
];
const DOUBT: &[&str] = &[
    "没决定",
    "没定",
    "未定",
    "没选",
    "听说",
    "据说",
    "如果",
    "假设",
    "假如",
    "猜测",
    "不确定",
    "还在考虑",
    "打算",
    "也许",
    "可能",
    "考虑",
    "拟定",
    "暂定",
    "建议",
    "好像",
    "要不要",
    "是不是",
    "待确认",
    "尚未",
    "或许",
];
const NEG: &[&str] = &[
    "未收到",
    "还没",
    "尚没",
    "没来",
    "没签",
    "没完成",
    "还未",
    "没通过",
    "未确认",
    "并非",
    "未能",
    "尚未",
    "不再",
    "没有",
    "不是",
    "并没",
    "没去",
    "没做",
    "没用",
    "没能",
    "没买",
    "没拿",
    "没收到",
    "不在",
    "未参加",
    "没参加",
    "没选",
    "没修",
    "没送",
    "不吃",
    "不喝",
    "不要",
    "不想",
    "不喜欢",
    "不同意",
    "不允许",
    "拒绝",
    "从未",
];
const QUALIFIED: &[&str] = &[
    "确认", "确定", "实际", "真的", "正式", "明确", "确实", "最终", "最后", "定下", "决定", "定了",
    "已经",
];
const UNIT: &[&str] = &[
    "分钟", "秒钟", "小时", "天", "年", "周", "个月", "刻钟", "礼拜", "星期", "钟头", "秒", "分",
    "点", "日", "月", "号", "岁", "成", "次", "趟",
];
fn numeric(s: &str) -> bool {
    UNIT.iter().any(|t| {
        s.match_indices(t).any(|(i, _)| {
            s[..i].ends_with(|c: char| {
                c.is_ascii_digit() || "一二三四五六七八九十百千万两半几".contains(c)
            })
        })
    })
}

// Last noun of a concrete storage question. Discard generic heads like
// "that thing" and actions. This is a soft clue, not a dictionary gate.
fn object_suffix(q: &str) -> Option<String> {
    let q = q.trim_end_matches(['?', '？', '。', '呢', '了', '呀', '啊', '吗']);
    let body = [
        "放在哪",
        "放哪",
        "在哪里",
        "在哪儿",
        "放到哪",
        "收在哪",
        "在哪",
    ]
    .iter()
    .find_map(|v| q.strip_suffix(v))
    .or_else(|| q.rsplit_once('的').map(|x| x.1))?;
    let start = body.char_indices().rev().nth(1)?.0;
    let tail = &body[start..];
    (tail.chars().all(|c| matches!(c, '\u{3400}'..='\u{9fff}'))
        && !has(
            tail,
            &[
                "什么", "工具", "东西", "地方", "哪里", "位置", "物品", "用品", "哪儿", "家伙",
                "用具", "如何", "时候", "地址", "帮忙", "材料", "安排", "工作", "那件", "哪家",
            ],
        )
        && !tail.contains([
            '的', '个', '在', '么', '哪', '这', '那', '我', '谁', '了', '着', '有', '去', '时',
            '件', '找', '用',
        ]))
    .then(|| tail.to_owned())
}

#[derive(Default)]
pub(super) struct Frame {
    participants: Participants,
    whose: Option<String>,
    voice: Option<bool>,
    negative: bool,
    assertive: bool,
    uncertain: bool,
    verbatim: bool,
    compare: bool,
    duration: bool,
    location: bool,
    personal: bool,
    habit: bool,
    place_words: Vec<String>,
    object_tail: Option<String>,
}
impl Frame {
    pub(super) fn new(q: &str) -> Self {
        let user = has(
            q,
            &[
                "我说过",
                "我当时说",
                "我讲的",
                "我的原话",
                "用户说",
                "用户问",
                "我要求",
                "我明确说",
                "我提过",
                "我回答",
            ],
        );
        let assistant = has(
            q,
            &[
                "你说过",
                "你当时说",
                "你讲的",
                "你的原话",
                "你回答",
                "你建议",
                "助手说",
                "助手回答",
                "助手问",
            ],
        );
        let mut f = Self {
            participants: relation(q),
            compare: has(
                q,
                &[
                    "比较",
                    "区别",
                    "对比",
                    "分别",
                    "双方",
                    "两边",
                    "各自",
                    "还有谁",
                    "各送",
                    "互相",
                    "反过来",
                    "两次",
                    "还是",
                    "一起说",
                    "之前和",
                    "后来和",
                ],
            ),
            voice: if user == assistant { None } else { Some(user) },
            verbatim: has(
                q,
                &[
                    "原话",
                    "问过",
                    "问题",
                    "当时问",
                    "怎么问",
                    "说法",
                    "原文",
                    "原句",
                    "哪句话",
                ],
            ),
            negative: has(q, NEG)
                && !q.trim_end_matches(['?', '？', '呢']).ends_with("了没有")
                && !has(
                    q,
                    &[
                        "是不是",
                        "有没有",
                        "不知道",
                        "记不记得",
                        "没记错",
                        "找不到",
                        "我想不起来",
                    ],
                ),
            assertive: has(q, QUALIFIED),
            uncertain: has(q, DOUBT) && !has(q, &["是不是", "不确定", "假如", "如果"]),
            duration: has(
                q,
                &[
                    "多久",
                    "多长时间",
                    "多少时间",
                    "花多少",
                    "几分钟",
                    "几天",
                    "几个小时",
                    "多长的时间",
                    "多长工夫",
                    "多久过期",
                    "多大年纪",
                ],
            ),
            location: has(
                q,
                &[
                    "哪儿",
                    "在哪里",
                    "到哪",
                    "放哪",
                    "哪里",
                    "去哪",
                    "在哪",
                    "哪家",
                    "哪个地方",
                    "什么地方",
                    "哪个位置",
                    "几楼",
                ],
            ),
            personal: has(
                q,
                &[
                    "家里", "我家", "本人", "自己", "我", "最爱", "个人", "通勤", "上班", "每次",
                    "习惯",
                ],
            ) && !has(q, KIN),
            habit: has(
                q,
                &[
                    "平时", "经常", "总是", "一般", "通常", "习惯", "每次", "最爱", "喜欢", "往往",
                ],
            ),
            ..Self::default()
        };
        let start = intro(q);
        if let Some(n) = named(start)
            && n.chars().count() >= 2
        {
            let tail = start.split_once(n).map(|p| p.1).unwrap_or_default();
            if !KIN
                .iter()
                .any(|t| tail.strip_prefix('的').unwrap_or(tail).starts_with(t))
            {
                f.whose = Some(n.into())
            }
        }
        // Subject of a where question may be separated from a qualifier by
        // particles. Only bounded, exact two-character spans are used here.
        if f.location || f.participants.active() {
            if f.location {
                f.object_tail = object_suffix(q);
            }
            let mut prev = None;
            for ch in q.chars().take(180) {
                if !ch.is_alphanumeric()
                    || "问你我把东西什么哪里哪儿是在有和的了去能该放个这那吗呢呀".contains(ch)
                {
                    prev = None;
                    continue;
                }
                if let Some(a) = prev {
                    let phrase: String = [a, ch].iter().collect();
                    if !(f.participants.active()
                        && phrase.contains([
                            '给', '交', '寄', '送', '拿', '让', '把', '发', '从', '向', '同', '跟',
                            '还', '找', '和', '帮', '托', '替', '借',
                        ]))
                        && ![&f.participants.from, &f.participants.to]
                            .iter()
                            .any(|name| name.contains(phrase.as_str()))
                        && !has(
                            &phrase,
                            &["交给", "送给", "发给", "寄给", "递给", "告诉", "转给"],
                        )
                    {
                        f.place_words.push(phrase)
                    }
                }
                prev = Some(ch);
                if f.place_words.len() >= 20 {
                    break;
                }
            }
        }
        f
    }
    pub(super) fn opposite(&self, first: &str, other: &str) -> bool {
        self.participants.active()
            && !self.verbatim
            && !self.compare
            && self.participants.score(first, &self.place_words) >= 24
            && self.participants.score(other, &self.place_words) <= -20
    }
    pub(super) fn incompatible(&self, a: &str, b: &str) -> bool {
        if self.participants.active() {
            let dir = |s: &str| self.participants.score(s, &self.place_words).signum();
            if dir(a) != dir(b) {
                return true;
            }
        }
        // A revision of another person's record cannot supersede a
        // first-person statement even if the question omits pronouns.
        // A relation mentioned in both texts may be the same event.
        let a = intro(a.trim_start());
        let b = intro(b.trim_start());
        let relative = |s: &str| {
            let start = s.strip_prefix('我').unwrap_or(s).trim_start_matches('的');
            KIN.iter().copied().find(|k| start.starts_with(k))
        };
        match (relative(a), relative(b)) {
            (Some(x), Some(y)) => x != y && !a.contains(y) && !b.contains(x),
            (Some(x), None) => b.starts_with('我') && !b.contains(x),
            (None, Some(y)) => a.starts_with('我') && !a.contains(y),
            _ => false,
        }
    }
    pub(super) fn affinity(&self, s: &str, role: &str) -> i32 {
        let mut score = self.participants.score(s, &self.place_words);
        if let Some(ask_user) = self.voice {
            if matches!(role, "用户" | "助手") {
                score += if ask_user == (role == "用户") {
                    32
                } else {
                    -46
                }
            }
        } else if self.personal && role == "用户" && s.contains('我') {
            score += 6
        }
        if let Some(who) = &self.whose
            && let Some((_, after)) = s.split_once(who)
        {
            let other = after.trim_start_matches('的');
            if KIN.iter().any(|x| other.starts_with(x)) {
                score -= 52
            } else {
                score += 7
            }
        }
        if self.voice.is_some()
            && has(
                s,
                &[
                    "朋友说",
                    "有人说",
                    "同事说",
                    "家人说",
                    "邻居说",
                    "他自己说",
                    "她自己说",
                    "转述",
                    "引用",
                ],
            )
            && !self.verbatim
        {
            score -= 28
        }
        if self.personal {
            let owner = intro(s).trim_start_matches('我').trim_start_matches('的');
            if KIN.iter().any(|k| owner.starts_with(k))
                && !s.contains("给我")
                && !s.contains("我给")
            {
                score -= 21
            }
        }
        if !self.verbatim {
            if s.trim_end().ends_with(['?', '？']) {
                score -= 28
            }
            let uncertain = has(s, DOUBT);
            if uncertain && !self.uncertain {
                score -= if self.assertive { 36 } else { 14 }
            }
            if self.assertive && !uncertain && has(s, QUALIFIED) {
                score += 10
            }
            let neg = has(s, NEG);
            if self.negative {
                score += if neg { 16 } else { -6 }
            } else if neg
                && !has(
                    s,
                    &[
                        "而是",
                        "实际是",
                        "改为",
                        "改成",
                        "改在",
                        "改到",
                        "更正",
                        "后来",
                        "但是",
                    ],
                )
            {
                score -= if self.assertive { 44 } else { 30 }
            }
        }
        if self.duration && numeric(s) {
            score += 16
        }
        if self.habit
            && has(
                s,
                &[
                    "总是", "常常", "一向", "每天", "每次", "习惯", "经常", "每周", "喜欢", "通常",
                    "一般", "我会", "每年", "一直", "总会", "爱喝",
                ],
            )
        {
            score += 8
        }
        if self.location {
            let mut support = false;
            let mut overlap = false;
            for c in clauses(s).take(16) {
                let found = has(
                    c,
                    &[
                        "放在",
                        "放进",
                        "放回",
                        "放到",
                        "位于",
                        "约在",
                        "存到",
                        "存进",
                        "搁在",
                        "收在",
                        "装在",
                        "存在",
                        "送到",
                        "收进",
                        "留在",
                        "藏在",
                        "挂在",
                        "放置",
                        "藏了",
                        "柜台",
                        "里面",
                        "底下",
                        "上面",
                        "下面",
                        "旁边",
                        "门口",
                        "前面",
                        "后面",
                        "放入",
                        "移到",
                        "挪到",
                        "改放",
                        "搬到",
                        "转移到",
                        "改在",
                        "藏进",
                        "存入",
                        "收好",
                        "寄到",
                        "借住",
                        "搬去",
                        "放着",
                        "底层",
                        "顶层",
                    ],
                ) || c.ends_with([
                    '楼', '层', '站', '柜', '室', '馆', '院', '房', '门', '里', '边', '旁', '厅',
                    '店',
                ]) || c.match_indices('在').any(|(i, _)| {
                    !c[..i].ends_with(['现', '正', '还', '不'])
                        && c[i + 3..].chars().nth(1).is_some()
                });
                if found {
                    support = true;
                    if self.place_words.iter().any(|w| c.contains(w)) {
                        overlap = true
                    }
                }
            }
            if support {
                score += if overlap { 22 } else { 18 };
                if self.object_tail.as_ref().is_some_and(|x| s.contains(x)) {
                    score += 28
                }
            } else if has(s, &["寻找", "准备", "取消", "提供", "需要", "处理", "打算"])
            {
                score -= 18
            } else if !has(
                s,
                &[
                    "去", "前往", "位置", "交给", "旁边", "地址", "地点", "街", "巷", "场", "存放",
                ],
            ) {
                score -= 8
            }
        }
        score.clamp(-104, 86)
    }
}
// Estimate how much of a passage is boilerplate *within this question's
// authorized semantic matches*. Each adjacent pair contributes at most once
// per record. Bounded work, no global corpus statistics, no learned state.
#[derive(Default)]
pub(crate) struct Crowd {
    counts: HashMap<(char, char), u16>,
    rows: u16,
}
fn shingles(s: &str) -> Vec<(char, char)> {
    let mut grams = Vec::with_capacity(32);
    let mut prior = None;
    for ch in s.chars().take(96) {
        if !ch.is_alphanumeric() {
            prior = None;
            continue;
        }
        let ch = ch.to_ascii_lowercase();
        if let Some(p) = prior {
            grams.push((p, ch))
        }
        prior = Some(ch)
    }
    grams.sort_unstable();
    grams.dedup();
    grams
}
impl Crowd {
    pub(crate) fn from(rows: impl Iterator<Item = impl AsRef<str>>) -> Self {
        let mut this = Self::default();
        for row in rows.take(256) {
            for g in shingles(row.as_ref()) {
                *this.counts.entry(g).or_default() += 1;
            }
            this.rows += 1;
        }
        this
    }
    pub(super) fn penalty(&self, s: &str) -> i32 {
        if self.rows < 48 {
            return 0;
        }
        let g = shingles(s);
        if g.len() < 3 {
            return 0;
        }
        // Rescale to 256 neighbours. A phrase repeated in only two or
        // three items (e.g. a correction) receives essentially no penalty.
        let sum: u32 = g
            .iter()
            .map(|k| {
                let freq = u32::from(self.counts.get(k).copied().unwrap_or_default());
                (1 + freq.saturating_sub(2) * 256 / u32::from(self.rows)).ilog2()
            })
            .sum();
        (sum * 15 / g.len() as u32).min(52) as i32
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actor_vs_action_and_clause_boundary() {
        for (q, a, b) in [
            (
                "王明寄给李红的资料",
                "王明把资料寄给李红",
                "李红把资料寄给王明",
            ),
            (
                "阿川给小平的礼物",
                "阿川给小平礼物",
                "阿川给小平饭票，阿蒙给小李礼物",
            ),
            ("我给姐姐送的是什么", "我给姐姐一张卡", "姐姐把卡送给我"),
            (
                "周晴向张林借了什么",
                "张林借给周晴一个球",
                "周晴给张林寄了相机",
            ),
            (
                "我的手提包放在哪",
                "我把手提包收在柜子里",
                "我还需要寻找一个手提包",
            ),
        ] {
            let f = Frame::new(q);
            assert!(f.affinity(a, "用户") > f.affinity(b, "用户"), "{q}")
        }
    }
    #[test]
    fn reversed_transfer_and_implicit_companion() {
        for (q, good, bad) in [
            (
                "小康交给阿慧的东西是什么",
                "小康把校徽交给了阿慧",
                "阿慧把画册交给小康",
            ),
            (
                "小南从小田手里拿到了什么",
                "小田给小南递了饭盒",
                "小南给小田递的是信",
            ),
            ("小欢向我借了什么", "我借给了小欢一本词典", "我向小欢借过包"),
            (
                "谁把单车借给了小雨",
                "小游借给小雨单车",
                "小雨给小阳送了单车",
            ),
            ("和阿林怎么约的", "阿林跟我约了去城里", "阿林和小北约在公园"),
            ("我说过喜欢什么", "我喜欢糖果", "同学喜欢汽水"),
            ("老罗本人爱好什么", "老罗喜欢徒步", "老罗的哥哥喜欢足球"),
            ("研讨会最终定在哪", "确定在多功能厅", "听说在大会堂"),
            ("客人究竟没参加什么", "阿珍没参加比赛", "阿珍参加了表演"),
        ] {
            let f = Frame::new(q);
            assert!(f.affinity(good, "用户") > f.affinity(bad, "用户"), "{q}")
        }
        let f = Frame::new("你当时说你干了什么");
        assert!(f.affinity("我在写作", "助手") > f.affinity("我在写作", "用户"))
    }
    #[test]
    fn implicit_owner_is_not_overwritten_by_another_persons_revision() {
        let f = Frame::new("演出票买的哪一场");
        assert!(f.incompatible("我买了上午场演出票", "后来姐姐改买下午场演出票"));
        assert!(f.incompatible("同事取消了演出票", "我买了上午场演出票"));
        assert!(f.incompatible("爸爸的车票换了", "我的妹妹买了车票"));
        assert!(!f.incompatible("我替姐姐订的演出票", "姐姐改订了下午场演出票"));
        assert!(!f.incompatible("我的演出票原定周六", "我后来改买了周日的演出票"));
        assert!(!f.incompatible("妈妈早先订的车票", "我妈妈把车票改到了周三"));
    }
    #[test]
    fn duplicated_scaffolding_is_local_and_bounded() {
        let board: Vec<_> = (0..500)
            .map(|i| format!("场地{i}在楼上准备维修机器"))
            .collect();
        let dense = Crowd::from(board.iter());
        assert_eq!(dense.rows, 256);
        assert!(dense.penalty(&board[14]) > dense.penalty("我把设备放在后院修理了两天"));
        assert_eq!(Crowd::from(board.iter().take(8)).penalty(&board[0]), 0);
    }
    #[test]
    fn unicode_and_role_clauses_are_bounded() {
        for q in [
            "阿🎉",
            "小",
            "小a",
            "老!",
            "老\u{3400}😀",
            "아가",
            "🪴阿",
            "我送给小鱼。",
        ] {
            let f = Frame::new(q);
            let _ = f.affinity("小鱼发给小木一封信。小夏给老马送了水果。", "用户");
        }
        let f = Frame::new("小峰送给阿明什么");
        assert!(
            f.affinity("小峰去超市。阿明在校门口", "用户")
                < f.affinity("小峰送给阿明一束花", "用户")
        );
    }
}
