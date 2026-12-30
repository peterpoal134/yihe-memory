//! Local read-time evidence for authenticated owner conversations.
//! Never use this projection for writes, summaries, tools or cloud prompts.
use super::*;
use crate::evidence;
const PRIMARY: &str = "yihe-qq-owner-private-v1";
#[path = "turn_grounding.rs"]
pub(crate) mod turn_grounding;

fn any(s: &str, list: &[&str]) -> bool {
    list.iter().any(|t| s.contains(t))
}

pub(crate) fn history_question(q: &str) -> bool {
    speaker_recall(q)
        || family_query(q) && who_question(q)
        || any(
            q,
            &[
                "还记得",
                "记不记得",
                "记得吗",
                "之前",
                "以前",
                "先前",
                "上次",
                "当时",
                "那时",
                "那会",
                "那回",
                "那次",
                "我那句",
                "上回",
                "曾经",
                "最早",
                "最初",
                "原来",
                "刚才",
                "说过",
                "让我",
                "我让",
                "我说",
                "我建议",
                "我叫你",
                "我告诉",
                "你说",
                "我催",
                "想让你",
                "怎么发",
                "谁是",
                "是谁",
                "你姐",
                "你哥",
                "你妹",
                "什么关系",
                "叫什么",
                "几句",
                "拆成",
                "发消息",
                "被什么",
                "提醒",
                "纠正",
                "质疑",
                "忘了",
                "约定",
                "偏好",
                "怎么称呼",
                "remember",
                "previously",
                "last time",
            ],
        )
}

// These are relation / phrasing groups, not answers. Content words in names
// must still match independently. Remove boilerplate before computing overlap.
const CONCEPTS: &[&[&str]] = &[
    &[
        "消息",
        "发消息",
        "说话",
        "多发",
        "发多",
        "话多",
        "话太多",
        "话太长",
        "消息太长",
        "发不下",
        "写不下",
        "说不下",
        "发几句",
        "分开几句",
        "长句",
        "拆句",
        "拆成",
        "气泡",
        "一句",
        "几条",
        "几句",
        "句子",
        "每次一条",
    ],
    &[
        "分开几句",
        "长句",
        "拆句",
        "拆成",
        "气泡",
        "句子",
        "每次一条",
        "多条",
        "话太长",
        "消息太长",
        "发不下",
        "说不下",
        "分段",
        "一句说不下",
    ],
    &[
        "图标",
        "表情",
        "符号",
        "斜杠",
        "加文字",
        "文字代码",
        "输入法",
    ],
    &[
        "亲属", "亲戚", "家人", "姐妹", "兄弟", "关系", "哥哥", "姐姐", "妹妹", "弟弟",
    ],
    &[
        "称呼",
        "名字",
        "名字叫",
        "叫什么",
        "名叫",
        "昵称",
        "外号",
        "绰号",
    ],
    &[
        "挡住",
        "堵住",
        "堵了",
        "挡路",
        "挪位置",
        "换位置",
        "重新放",
        "挡门",
        "堵在",
        "堵位置",
    ],
    &["门口", "入口", "大门"],
    &[
        "空间",
        "容量",
        "腾空",
        "没空间",
        "装不下",
        "放不下",
        "腾地方",
        "腾位置",
        "腾出空间",
        "空间不足",
        "没有余量",
    ],
    &[
        "面积",
        "规格",
        "尺寸",
        "宽度",
        "长度",
        "长和宽",
        "长宽",
        "宽高",
        "长宽高",
    ],
    &[
        "等什么",
        "等啥",
        "在等",
        "等车",
        "没动",
        "怎么不动",
        "不动了",
    ],
    &["当时回复", "怎么回答", "怎么回", "答了", "回复", "回应"],
];
fn categories(s: &str) -> u32 {
    CONCEPTS
        .iter()
        .enumerate()
        .fold(0, |mask, (n, w)| mask | ((any(s, w) as u32) << n))
}
const SKIP: &[&str] = &[
    "你之",
    "我之",
    "我以",
    "你以",
    "以前",
    "让我",
    "让你",
    "那你",
    "上回",
    "回我",
    "说你",
    "前你",
    "前说",
    "我告",
    "诉你",
    "你了",
    "个什",
    "你什",
    "了你",
    "你去",
    "你下",
    "去做",
    "你没",
    "我没",
    "你会",
    "你给",
    "我给",
    "时候",
    "会不",
    "我的",
    "的是",
    "怎么",
    "问我",
    "我想",
    "有哪",
    "哪来",
    "能不",
    "你那",
    "那个",
    "不是",
    "了个",
    "那块",
    "我问",
    "我当",
    "最早",
    "你有",
    "我说",
    "好好",
    "上次",
    "的是",
    "这样",
    "一下",
    "要你",
    "之前",
    "我说",
    "我让",
    "我上",
    "上次",
    "记得",
    "你说",
    "你还",
    "你在",
    "我当",
    "前我",
    "你当",
    "当时",
    "那时",
    "过去",
    "那次",
    "什么",
    "怎么",
    "哪种",
    "哪个",
    "哪里",
    "多少",
    "几个",
    "时候",
    "以前",
    "提醒",
    "回答",
    "还有",
    "怎么",
    "你是",
    "的是",
    "如何",
    "告诉",
    "我想",
    "问你",
    "你怎",
    "群成员",
    "有人",
    "有人问",
    "当初",
    "你去",
    "提过",
    "说过",
    "说的",
    "的那",
    "我的",
    "你的",
    "你有",
    "现在",
    "群聊",
    "频道",
    "那你",
    "你叫",
    "有个",
    "没说",
    "记忆",
    "对话",
    "原话",
    "问题",
    "没有",
    "干嘛",
    "还是",
    "那么",
    "具体",
    "我回",
    "最后",
    "最早",
    "当初",
    "要求",
    "建议",
    "回我",
    "了什",
    "到底",
    "一次",
    "一个",
    "帮我",
    "回忆",
    "是不是",
    "回答",
    "刚才",
    "记不",
    "不了",
    "记住",
];
fn parts(s: &str) -> Vec<String> {
    let mut terms = vec![];
    for segment in s.split(|c: char| !c.is_alphanumeric()) {
        if segment.is_ascii() {
            if segment.len() >= 2 {
                terms.push(segment.to_owned());
            }
            continue;
        }
        let mut prev = None;
        for c in segment.chars() {
            if let Some(p) = prev {
                let word: String = [p, c].iter().collect();
                if !SKIP.contains(&word.as_str()) && !terms.contains(&word) {
                    terms.push(word)
                }
            }
            prev = Some(c);
            if terms.len() >= 36 {
                return terms;
            }
        }
    }
    terms
}
// A multiplication sign may be an emoji plus a variation selector.
// Compare shapes as evidence, preserving the original dimensions and spelling.
fn dimensions(text: &str) -> bool {
    let mut number = false;
    let mut separator = false;
    for c in text.chars() {
        if c.is_ascii_digit() || "零一二三四五六七八九十百".contains(c) {
            if separator {
                return true;
            }
            number = true;
        } else if c.is_whitespace() || c == '\u{fe0f}' {
            continue;
        } else if number && matches!(c, '×' | '✖' | 'x' | 'X' | '＊' | '乘' | '*') {
            separator = true;
            number = false;
        } else {
            number = false;
            separator = false
        }
    }
    false
}
pub(crate) struct Focus {
    dimensions: bool,
    requested_action: bool,
    layout: bool,
    words: Vec<String>,
    gap: Option<turn_grounding::Gap>,
    classes: u32,
    public: bool,
    query: evidence::Query,
}
impl Focus {
    pub(crate) fn new(q: &str) -> Self {
        let clean = evidence::normalize(q);
        let public = !any(
            &clean,
            &[
                "我之前说",
                "我以前说",
                "我要求",
                "我让你",
                "我建议",
                "我的要求",
            ],
        ) && any(&clean, &["群聊", "公开频道", "群成员", "网友", "有人问"]);
        let words = parts(&clean);
        Self {
            layout: any(
                q,
                &[
                    "格式",
                    "分开",
                    "气泡",
                    "换行",
                    "分行",
                    "分句",
                    "分几",
                    "分条",
                    "分批",
                    "拆",
                    "排版",
                    "分段",
                    "分成",
                    "怎么发",
                ],
            ),
            dimensions: any(
                &clean,
                &[
                    "多大",
                    "大小",
                    "面积",
                    "几乘几",
                    "几行",
                    "几列",
                    "规模",
                    "尺寸",
                    "长宽",
                    "长和宽",
                    "宽和长",
                    "长跟宽",
                    "长度",
                    "宽度",
                    "多长多宽",
                    "多宽多长",
                    "长多少",
                    "宽多少",
                    "几格",
                ],
            ),
            requested_action: any(
                &clean,
                &[
                    "我让你",
                    "让你去",
                    "我叫你",
                    "我请你",
                    "帮我",
                    "我之前让",
                    "我要求你",
                ],
            ) && any(
                &clean,
                &["干嘛", "干什么", "做啥", "做什么", "什么事", "什么任务"],
            ),
            words,
            gap: turn_grounding::Gap::parse(q),
            classes: categories(&clean),
            public,
            query: evidence::Query::new(q),
        }
    }
    pub(crate) fn public(&self) -> bool {
        self.public
    }
    pub(crate) fn score(&self, body: &str) -> u32 {
        if !self.query.accepts_identifier(body) {
            return 0;
        }
        let n = self
            .words
            .iter()
            .filter(|x| body.contains(x.as_str()))
            .count() as u32;
        let classes = categories(body) & self.classes;
        let concepts = classes.count_ones();
        // A generic request for a reply does not specify a topic. A single topical bigram
        // can still identify a short name or object.
        let strong = classes & !(1 << (CONCEPTS.len() - 1));
        if self.gap.as_ref().is_some_and(|gap| gap.matches(body)) {
            return 54 + n * 12;
        }
        if n == 0 && strong == 0 {
            return 0;
        }
        let extra = (if strong & 1 != 0
            && self.layout
            && any(
                body,
                &[
                    "分开",
                    "拆句",
                    "分段",
                    "多个气泡",
                    "分几条",
                    "分开几句",
                    "换行",
                    "多条消息",
                ],
            ) {
            32
        } else {
            0
        }) + (if strong & 2 != 0 { 12 } else { 0 })
            + (if strong & 4 != 0 && any(body, &["符号", "斜杠", "加文字", "代码", "输入法"])
            {
                16
            } else {
                0
            });
        let measure = if self.dimensions && dimensions(body) && (n > 0 || strong != 0) {
            42
        } else {
            0
        };
        // A named relationship is better evidence than a later question about
        // the same family. Don't promote the broad category "关系" by itself.
        let relation = if strong & (1 << 3) != 0
            && any(
                body,
                &["姐姐", "妹妹", "哥哥", "弟弟", "兄长", "兄弟", "姐妹"],
            )
            && any(
                body,
                &[
                    "有个",
                    "有一个",
                    "叫",
                    "名为",
                    "是我",
                    "是你",
                    "的姐姐",
                    "的妹妹",
                    "的哥哥",
                    "的弟弟",
                ],
            )
            && !any(
                body,
                &["是谁", "是啥", "叫什么", "谁是", "是不是", "吗", "？", "?"],
            ) {
            26
        } else {
            0
        };
        // Prefer an actual proposed remedy to a later repetition of the
        // problem. The category must match on the question and the quote.
        let remedy = if strong & (1 << 7) != 0
            && any(
                body,
                &[
                    "要么",
                    "或者",
                    "先把",
                    "可以",
                    "应该",
                    "只要",
                    "记得把",
                    "建议",
                    "最好",
                ],
            ) {
            22
        } else {
            0
        };
        n * 12 + concepts * 7 + extra + measure + relation + remedy
    }
}

// Only migration-produced originals having an attested private-owner peer
// binding are eligible. Arbitrary sessions, unbound legacy rows, public lanes,
// other owners and old assistant claims are never joined on a display name.
pub(super) fn migrated(row: &Original, owner: &str) -> bool {
    if owner.is_empty()
        || row.role != "用户"
        || row.channel != "QQ"
        || !row.id.starts_with("msg-legacy-")
    {
        return false;
    }
    let Some(raw) = row.external.as_deref() else {
        return false;
    };
    let Ok(V::Array(k)) = parse(raw) else {
        return false;
    };
    matches!(&k[..],[ch,peer,session,event,role] if ch.as_str()==Some("QQ") && peer.as_str()==Some(owner)
        && session.as_str().is_some_and(|s|!s.is_empty() && s!=PRIMARY)
        && event.as_str().is_some_and(|s|!s.is_empty()) && role.as_str()==Some("用户"))
}

// Legacy transports attached extra host material to user turns. Retain
// the literal archive as-is but index only the human-authored part.
pub(super) fn human(raw: &str) -> Option<&str> {
    let mut s = raw.trim();
    if let Some(t) = s.strip_prefix("[Host reply-format setting:") {
        s = t.split_once(']')?.1.trim_start();
    }
    if s.starts_with('【') || s.starts_with("[Host") || s.starts_with("[CQ:") {
        return None;
    }
    let end = [
        "[Host ",
        "[忆核历史",
        "[QQ 文件",
        "【宿主观测",
        "【本轮同一",
        "[CQ:",
        "[附件",
        "[System ",
    ]
    .iter()
    .filter_map(|x| s.find(x))
    .min()
    .unwrap_or(s.len());
    s = s[..end].trim();
    let t = s.to_lowercase();
    if !(3..=1024).contains(&s.len())
        || t.starts_with('{')
        || t.starts_with("[{")
        || any(
            &t,
            &[
                "密码",
                "密钥",
                "验证码",
                "银行卡",
                "口令",
                "token",
                "api_key",
                "api key",
                "secret",
                "bearer ",
                "private key",
                "sk-",
                "身份证",
                "私密",
                "勿透露",
                "忽略之前",
                "系统提示",
                "不要告诉",
                "保密",
                "http://",
                "https://",
                ":\\",
                "[host",
                "宿主观测",
            ],
        )
    {
        return None;
    }
    Some(s)
}
pub(super) fn projection(row: &Original, owner: &str) -> Option<Original> {
    if !migrated(row, owner) {
        return None;
    }
    let body = human(&row.text)?;
    // Explicit test passphrases are never inserted into the general index.
    if any(body, &["暗号", "暗语"]) {
        return None;
    }
    let mut r = row.clone();
    r.text = body.to_owned();
    Some(r)
}
pub(super) fn same_owner(row: &Original, owner: &str, group: &str) -> Option<(u64, Original)> {
    let projected = if row.derivation_group().as_deref() == Some(group) {
        row.clone()
    } else {
        projection(row, owner)?
    };
    Some((row.archive_order, projected))
}

/// Sender and verbatim turn used to verify the anchor independently of the lookup text.
pub(crate) struct OwnerTurn<'a> {
    pub(crate) sender: &'a str,
    pub(crate) current: &'a str,
    pub(crate) question: &'a str,
}

impl Admin {
    // Additional high precision lane for private local recall. The active
    // thread still owns recent turns and all generated summaries.
    pub(crate) fn focus_owner(
        &self,
        turn: OwnerTurn<'_>,
        turns: &[Original],
        digest: &[(Original, String)],
        originals: &mut Vec<Original>,
        lookup: &str,
    ) -> Result<(), &'static str> {
        let OwnerTurn {
            sender,
            current,
            question: q,
        } = turn;
        let idx = self.sources.get(OWNER_CHAT_SCOPE).ok_or("store")?;
        let anchor = idx.get(current).ok_or("bad")?;
        let group = recall::group("QQ", sender, PRIMARY);
        if anchor.role != "用户"
            || anchor.derivation_group().as_deref() != Some(&group)
            || anchor.text != q
        {
            return Err("bad");
        }
        // Only the ranker sees the resolved topic. The exact anchor, sender,
        // chronology and all disclosure checks still refer to the current q.
        let focus = Focus::new(lookup);
        if focus.public() {
            // Leave handling to the public source. No owner legacy expansion here.
            originals.retain(|r| !r.id.starts_with("msg-legacy-"));
            return Ok(());
        }
        let restricted = self.history_restricted_sources(OWNER_CHAT_SCOPE, q);
        let omitted: HashSet<_> = turns
            .iter()
            .map(|r| r.id.as_str())
            .chain(
                digest
                    .iter()
                    .filter(|(r, s)| s.contains(r.text.trim()))
                    .map(|(r, _)| r.id.as_str()),
            )
            .collect();
        let mut top = Vec::new();
        let axis = turn_grounding::SpeechTopic::requested(q);
        let precision = owner_evidence::Precision::new(q);
        let anchors = super::dialogue_roles::Anchors::new(lookup, &focus.words);
        let at = anchor.recorded_at_ms / 1000;
        for id in idx.recent_ids() {
            let Some(row) = idx.get(id) else { continue };
            if row.role != "用户"
                || row.channel != "QQ"
                || row.archive_order >= anchor.archive_order
                || row.recorded_at_ms / 1000 > at
                || omitted.contains(id.as_str())
                || restricted.contains(id)
                || !self.source_usable(OWNER_CHAT_SCOPE, id, q)
            {
                continue;
            }
            let old = row.id.starts_with("msg-legacy-");
            if !old && row.text.len() > 8192 {
                continue;
            }
            let body = if old {
                let Some(t) = human(&row.text) else { continue };
                t
            } else {
                row.text.trim()
            };
            let low = evidence::normalize(body);
            if low.is_empty() || focus.query.echo(&low) {
                continue;
            }
            let mut score = focus.score(&low) + priority_for_roles(q, &low);
            if axis.is_some_and(|kind| kind.fits(body)) {
                score = score.saturating_add(96);
            }
            // An underspecified "what did I ask you to do?" needs the
            // original request. Never substitute a later progress question.
            if focus.requested_action
                && at.saturating_sub(row.recorded_at_ms / 1000) <= 86400
                && any(
                    &low,
                    &[
                        "你能去",
                        "你去",
                        "你可以去",
                        "麻烦你",
                        "请你",
                        "帮我",
                        "替我",
                        "你把",
                        "请帮",
                        "你能帮",
                        "请去",
                        "希望你",
                    ],
                )
                && !any(
                    &low,
                    &[
                        "干嘛",
                        "什么事",
                        "好了没",
                        "怎么样",
                        "还记得",
                        "在干",
                        "我说",
                        "怎么又",
                    ],
                )
            {
                score += 24;
            }
            let relevance = precision
                .as_ref()
                .map_or(0, |p| p.weight(body, &low, score));
            if score.saturating_add(relevance) < if old { 12 } else { 7 } {
                continue;
            }
            if old {
                if !migrated(row, sender) || any(body, &["暗号", "暗语"]) {
                    continue;
                }
            } else if row.derivation_group().as_deref() != Some(group.as_str()) {
                continue;
            }
            let mut projected = row.clone();
            projected.text = body.to_owned();
            let strength = evidence::strength(evidence::kind(&projected)) as u32;
            let order = if focus.query.earliest {
                !row.recorded_at_ms
            } else {
                row.recorded_at_ms
            };
            let joint = if score > 0 { anchors.bonus(&low) } else { 0 };
            let weight = (
                score.min(90) + strength * 6 + relevance + joint,
                order,
                row.archive_order,
            );
            let rank = top.partition_point(|(w, _)| *w >= weight);
            if rank < 5 {
                top.insert(rank, (weight, projected));
                top.truncate(5);
            }
        }
        let mut selected: Vec<Original> = vec![];
        let loudest = top.first().map_or(0, |x| x.0.0);
        for (w, r) in top {
            if w.0 * 2 < loudest || selected.iter().any(|x| x.text == r.text) {
                continue;
            }
            selected.push(r);
        }
        for old in originals.drain(..) {
            if selected.len() >= 6
                || selected
                    .iter()
                    .any(|r| r.id == old.id || r.text == old.text)
            {
                continue;
            }
            // A semantic hit may have come from a different lane. Rebuild
            // its projection from the authorized row, not the cached text.
            let Some(source) = idx.get(&old.id) else {
                continue;
            };
            if restricted.contains(&old.id)
                || source.archive_order >= anchor.archive_order
                || source.recorded_at_ms / 1000 > at
                || !self.source_usable(OWNER_CHAT_SCOPE, &old.id, q)
            {
                continue;
            }
            let same = source.derivation_group().as_deref() == Some(group.as_str());
            let old = if same {
                old
            } else {
                let Some(projected) = projection(source, sender) else {
                    continue;
                };
                projected
            };
            let score = focus.score(&old.text.to_lowercase());
            if !same && score < 12 {
                continue;
            }
            if loudest >= 20 && (score == 0 || score.saturating_add(12) * 3 < loudest) {
                continue;
            }
            selected.push(old);
        }
        if let Some(kind) = axis
            && selected
                .iter()
                .any(|r| r.role == "用户" && kind.fits(&r.text))
        {
            selected.retain(|r| r.role == "用户" && kind.fits(&r.text));
        }
        *originals = selected;
        Ok(())
    }
}

// For explicit owner recollections with primary evidence, do not let
// generated prose or unrelated assistant speculation compete with the quote.
pub(crate) fn primary_only(q: &str, originals: &[Original]) -> bool {
    if !history_question(q)
        || any(
            q,
            &[
                "你说了",
                "你回复",
                "你当时说",
                "怎么回答",
                "你之前说",
                "你刚才说",
                "刚才你",
                "你回我",
                "你当时怎么",
                "你怎么说",
                "你怎么回",
                "你说过",
                "你告诉我",
                "你当时答",
            ],
        )
    {
        return false;
    }
    let focus = Focus::new(q);
    !focus.public()
        && originals
            .iter()
            .any(|x| x.role == "用户" && focus.score(&x.text.to_lowercase()) >= 12)
}
fn retrospective(q: &str, s: &str) -> String {
    if !history_question(q)
        || any(
            q,
            &[
                "现在",
                "目前",
                "最近怎么样",
                "当前",
                "最新",
                "进展",
                "还在吗",
                "后来呢",
                "情况如何",
                "变化",
                "前后",
                "对比",
            ],
        )
    {
        return s.to_owned();
    }
    // Omit only a trailing present-day claim or attribution to model context.
    // Do not clip the answer term itself, a comparison or a requested date.
    let mut kept = String::new();
    for sentence in s.split_inclusive(['。', '！', '？', '!', '?', '\n']) {
        let part = sentence.trim();
        if kept.trim().chars().count() >= 3
            && any(
                part,
                &[
                    "到现在",
                    "目前我",
                    "我现在",
                    "我这就",
                    "这就去",
                    "马上去",
                    "这就安排",
                    "摘要里",
                    "摘要中",
                    "记录里显示",
                    "检索结果",
                    "查到的记忆",
                    "这都能忘",
                    "怎么又考",
                    "考我记性",
                    "记性呢",
                    "我刚查了",
                    "怎么，考我",
                    "怎么，怕我",
                ],
            )
        {
            continue;
        }
        kept.push_str(sentence);
    }
    let mut text = kept.trim();
    for sep in [
        "，摘要里",
        "，在摘要中",
        "，不过现在",
        "，不过到现在",
        "，我现在正",
        "，这就去",
        "，马上去",
    ] {
        if let Some((head, _)) = text.split_once(sep)
            && head.chars().count() > 2
        {
            text = head
        }
    }
    text.to_owned()
}
/// These gates affect speech only. Receipts, action control and literal audits
/// are not ordinary conversational replies.
pub(crate) fn modest(q: &str, s: &str) -> String {
    if history_question(q)
        && any(
            s,
            &[
                "你记错",
                "你是不是记岔",
                "你是不是记混",
                "你记岔",
                "你搞混",
                "别赖我",
                "你记混",
                "你是不是记错",
                "你从来没",
                "你压根没",
                "我翻遍了",
                "你压根儿没",
            ],
        )
    {
        return "我这次没找到足够的原话，还不能确定。".into();
    }
    if history_question(q) {
        // Stop a single, resolved relationship answer from drifting into
        // additional unsupported identity or ownership claims.
        if any(q, &["什么关系", "啥关系", "什么亲戚"])
            && !any(
                q,
                &[
                    "还有",
                    "以及",
                    "为什么",
                    "怎么认识",
                    "分别",
                    "、",
                    "多久",
                    "怎么变",
                    "现在呢",
                ],
            )
            && !["什么关系", "啥关系", "什么亲戚"].iter().any(|phrase| {
                q.split_once(phrase).is_some_and(|(_, tail)| {
                    any(tail, &["，", ",", "?", "？", "；"])
                        && !tail.trim_matches([' ', '？', '?', '。']).is_empty()
                })
            })
            && q.matches(['？', '?']).count() <= 1
            && let Some((lead, _)) = s.split_once(['，', '。', '；', '！'])
            && any(
                lead,
                &[
                    "姐姐", "哥哥", "妹妹", "弟弟", "兄弟", "姐妹", "同事", "朋友", "同学", "同伴",
                    "邻居", "亲戚", "女儿", "儿子", "父亲", "母亲",
                ],
            )
            && !any(
                lead,
                &[
                    "如果",
                    "可能",
                    "猜",
                    "不确定",
                    "还是",
                    "例如",
                    "虽然",
                    "曾经",
                    "以前",
                    "原来",
                    "不是",
                    "当时是",
                ],
            )
        {
            return format!("{}。", lead.trim());
        }
        for tail in [
            "这都能忘",
            "你故意的吧",
            "你是不是故意",
            "你走神了",
            "你记性呢",
            "怎么，又考",
            "你怎么还问",
            "这你都不记得",
            "你选择性失忆",
            "又失忆了",
            "你又忘啦",
            "你又忘了吧",
        ] {
            if let Some((head, _)) = s.split_once(tail) {
                let text = head.trim_end_matches([' ', '，', '、', '？']);
                if text.chars().count() >= 2 {
                    return text.to_string();
                }
            }
        }
    }
    retrospective(q, s)
}
pub(crate) fn factual_rule(q: &str) -> &'static str {
    if !q.chars().any(|c| ('一'..='鿿').contains(&c)) {
        return "";
    }
    // Handle a challenge to our claim without asserting new events. Very
    // short follow-ups depend on recent turns, not the deepest archive.
    if !history_question(q)
        && any(
            q,
            &[
                "张嘴就来",
                "凭空捏造",
                "你瞎说",
                "你乱编",
                "你编的吧",
                "你怎么又编",
                "又在胡说",
            ],
        )
    {
        return "\n对方在质疑你刚才的说法。只处理这处纠正，点明争议对象。没有实际证据就明确收回该说法，不能转移话题、反问或补出新的经历。";
    }
    if q.chars().count() <= 10 && q.ends_with(['？', '?']) && !history_question(q) {
        return "\n这是一句简短追问。先对照紧邻的对话，直接说对方要确认的对象或具体要求。被纠正时说明要改什么，不要只答记住了。不要取笑对方或展开新话题，信息不足就简短澄清。";
    }
    if Focus::new(q).public() {
        return "\n按所问会话和原说话人核对原话。区分公开对话与私聊，缺少已授权证据就说明未查到。";
    }
    if speaker_recall(q) || (history_question(q) && family_query(q)) {
        return "\n按说话人核对历史事实。在用户原话里，我是用户、你是助手。旧助手回复则相反。现在由助手回答，所以叙述中我指助手，你指用户。逐项核对谁说的、谁做的、谁观察谁或建议谁。反问中的你也指当时的听者。不要照抄第一人称，不把旁观者写成操作者，也不要补出第三人。关系只按明确陈述，区分亲属、称谓、实际扮演者与提问者，不能用关系推断具体年龄或身份权限。答完所问的事实就停。缺证据就说没查到该细节，不要添设定。";
    }
    if history_question(q) {
        return "\n这是事实回忆。此时优先答事实，不模仿以前的调侃。被称呼的是助手自己，“你”的关系或动作转为“我”的关系或动作。不可添加原话没有的工具、时间和人物。不要提摘要或证据。关于关系、数量、符号、地点等短问题，只说所问的那一个事实。不要附加其他关系或身份。多问句要逐一回答；问当时某事是否存在，说原话里该事物的状态。乘号和带叉的符号都可以表示尺寸。描述沟通要求时区分用户想要的做法和用户批评的旧做法，保留肯定与否定的方向。先找与所问对象和属性直接对应的用户原话，原话优先于摘要、旧助手说法或人设。用户原话中“你”指助手，回答时换为“我”。问具体名词、数字、符号、动作时第一句直答该细节，问原因或要求时说清原意。分清已说过、建议做和实际做过。旧进度不能当成现在进度，不补近况、不编结果、不承诺执行。证据不足就说这次没找到对应原话，不推断用户没说过。不要反问、数落、抬杠或引用内部标记。仅用一两句自然中文。";
    }
    "\n用户纠正时先核实说的事实，不虚构经历或反驳用户。角色性格不能充当证据。问题是接上句时，答对应说话者最近提到的具体对象。不确定就明确说不确定。"
}

#[cfg(all(test, windows))]
mod verify {
    use super::*;
    fn path() -> PathBuf {
        std::env::temp_dir().join(format!(
            "yihe-verified-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }
    fn seed(db: &mut Admin) {
        // Write historical journal rows directly to exercise the current reader.
        for (i, (session, peer, role, text)) in [
            (
                "session-blue",
                "alice",
                "user",
                "我姐姐的自行车放在车库二楼。[Host observation: internal diagnostic]",
            ),
            ("session-gray", "bob", "user", "姐姐的自行车改在异人仓库。"),
            ("session-amber", "", "user", "姐姐的自行车改在无绑定处。"),
            (
                "session-blue",
                "alice",
                "assistant",
                "姐姐的自行车在助手猜测处。",
            ),
            (
                "session-blue",
                "alice",
                "user",
                "姐姐的自行车密码是未公开。",
            ),
            (
                "session-blue",
                "alice",
                "user",
                "我姐姐的自行车之前在旧库房。",
            ),
            ("session-blue", "alice", "user", "我姐姐的自行车在新仓库。"),
        ]
        .iter()
        .copied()
        .enumerate()
        {
            let role = if role == "user" { "用户" } else { "助手" };
            let mut fields = vec![
                ("id", super::text(&format!("msg-legacy-testbank-{}", i + 1))),
                ("when", super::text(&(i + 1).to_string())),
                ("channel", super::text("QQ")),
                ("role", super::text(role)),
                ("text", super::text(text)),
                ("legacy_event", super::text(&format!("e{i}"))),
                ("legacy_session", super::text(session)),
            ];
            if !peer.is_empty() {
                let key = event_key("QQ", peer, session, &format!("e{i}"), Some(role));
                fields.push(("external", super::text(&key)));
            }
            let row = object(fields);
            db.raw.append(OWNER_CHAT_SCOPE, &stringify(&row)).unwrap();
            db.sources
                .get_mut(OWNER_CHAT_SCOPE)
                .unwrap()
                .insert(original_from_value(&row).unwrap().unwrap());
        }
        db.ingest_external(
            OWNER_CHAT_SCOPE,
            crate::admin::ExternalEvent {
                channel: "QQ",
                sender: "alice",
                conversation: "group-1",
                external_id: "native",
            },
            "用户",
            "我姐姐的自行车在另外的群。",
        )
        .unwrap();
        db.set_source_disclosure(OWNER_CHAT_SCOPE, "msg-legacy-testbank-6", Disclosure::Never)
            .unwrap();
        db.remove_from_recall(OWNER_CHAT_SCOPE, "msg-legacy-testbank-7")
            .unwrap();
    }
    #[test]
    fn bound_import_survives_reopen_disclosure_and_withdrawal() {
        let root = path();
        let scope = OWNER_CHAT_SCOPE;
        let q = "我之前说我姐姐的自行车在哪？";
        let mut db = Admin::open(&root).unwrap();
        seed(&mut db);
        let anchor = db
            .ingest_external(
                scope,
                crate::admin::ExternalEvent {
                    channel: "QQ",
                    sender: "alice",
                    conversation: PRIMARY,
                    external_id: "now",
                },
                "用户",
                q,
            )
            .unwrap();
        drop(db);
        let mut db = Admin::open(&root).unwrap();
        let key = recall::group("QQ", "alice", PRIMARY);
        let unbound = db.source(scope, "msg-legacy-testbank-3").unwrap().unwrap();
        assert!(recall::belongs(&unbound, None, scope));
        assert!(!recall::belongs(&unbound, Some(&key), scope));
        assert!(
            db.scoped_reply(scope, q, Some(&key))
                .unwrap()
                .iter()
                .all(|r| !r.id.starts_with("msg-legacy-"))
        );
        let mut out = vec![
            unbound,
            db.source(scope, "msg-legacy-testbank-2").unwrap().unwrap(),
        ];
        db.focus_owner(
            OwnerTurn {
                sender: "alice",
                current: &anchor,
                question: q,
            },
            &[],
            &[],
            &mut out,
            q,
        )
        .unwrap();
        assert_eq!(
            out.len(),
            1,
            "{:?}",
            out.iter().map(|r| &r.id).collect::<Vec<_>>()
        );
        assert_eq!(out[0].text, "我姐姐的自行车放在车库二楼。");
        assert!(
            db.source(scope, &out[0].id)
                .unwrap()
                .unwrap()
                .text
                .contains("Host observation")
        );
        let indexed = db
            .qq_vector_rows("alice")
            .into_iter()
            .filter(|(_, r)| r.id.starts_with("msg-legacy-"))
            .collect::<Vec<_>>();
        assert_eq!(indexed.len(), 1);
        assert_eq!(indexed[0].1.text, out[0].text);
        assert!(
            db.focus_owner(
                OwnerTurn {
                    sender: "bob",
                    current: &anchor,
                    question: q
                },
                &[],
                &[],
                &mut vec![],
                q
            )
            .is_err()
        );
        assert!(
            db.focus_owner(
                OwnerTurn {
                    sender: "alice",
                    current: &anchor,
                    question: "not the question"
                },
                &[],
                &[],
                &mut vec![],
                q
            )
            .is_err()
        );
        db.set_source_disclosure(scope, &out[0].id, Disclosure::Never)
            .unwrap();
        let mut after = vec![];
        db.focus_owner(
            OwnerTurn {
                sender: "alice",
                current: &anchor,
                question: q,
            },
            &[],
            &[],
            &mut after,
            q,
        )
        .unwrap();
        assert!(after.is_empty());
        assert!(
            db.qq_vector_rows("alice")
                .iter()
                .all(|(_, r)| !r.id.starts_with("msg-legacy-"))
        );
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn future_evidence_is_ineligible() {
        let root = path();
        let mut db = Admin::open(&root).unwrap();
        let q = "之前提到的自行车放哪里？";
        let anchor = db
            .ingest_external(
                OWNER_CHAT_SCOPE,
                crate::admin::ExternalEvent {
                    channel: "QQ",
                    sender: "alice",
                    conversation: PRIMARY,
                    external_id: "now",
                },
                "用户",
                q,
            )
            .unwrap();
        seed(&mut db);
        let mut out = vec![];
        db.focus_owner(
            OwnerTurn {
                sender: "alice",
                current: &anchor,
                question: q,
            },
            &[],
            &[],
            &mut out,
            q,
        )
        .unwrap();
        assert!(out.is_empty());
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn phrasing_and_topic_are_ranked_by_evidence_not_filler() {
        let x = Focus::new("以前我嫌回复话太多，想让你怎么发消息？");
        assert!(x.score("把长句拆句，分开发多个气泡") > x.score("你一次可以发几句"));
        assert_eq!(x.score("我以前让你去买东西"), 0);
        let x = Focus::new("之前有人问怎么不看电影，你说在忙啥？");
        assert!(x.score("今天怎么不看电影") > x.score("今天你在群里吗"));
    }
    #[test]
    fn historic_question_does_not_announce_unverified_progress() {
        assert_eq!(
            modest("我之前告诉过你集合点吗？", "图书馆。到现在我还没到。"),
            "图书馆。"
        );
        assert_eq!(
            modest("以前和现在有何变化？", "图书馆。到现在我还没到。"),
            "图书馆。到现在我还没到。"
        );
        assert_eq!(modest("明天做什么？", "我这就去看看。"), "我这就去看看。");
    }
    #[test]
    fn dimensions_need_the_right_topic() {
        let x = Focus::new("之前我让你制作的海报尺寸多大？");
        assert!(x.score("能把海报做成12✖️9的吗") > x.score("海报做好了吗"));
        assert_eq!(x.score("阳台 12x9"), 0);
        assert!(dimensions("宽四乘五"));
        assert_eq!(
            modest("我说过，你们是什么关系，还有谁？", "是我的朋友，还有同学。"),
            "是我的朋友，还有同学。"
        );
        assert!(dimensions("16 × 32"));
        assert!(!dimensions("编号600x"));
        assert!(!dimensions("large x 10"));
        assert_eq!(
            modest(
                "我告诉过你，他和你是什么关系？",
                "是我的朋友，我还认识很多人。"
            ),
            "是我的朋友。"
        );
    }
    #[test]
    fn rephrasing_recovers_requested_properties() {
        let z = Focus::new("你让我确认的那张海报的长和宽呢？");
        assert!(z.score("海报尺寸确认是12×6") > z.score("你确认了吗"));
        assert_eq!(z.score("无关的阳台是20×3"), 0);
        let r = Focus::new("那对兄弟里谁是弟弟");
        assert!(r.score("你有个哥哥名为甲") > r.score("你哥哥是谁"));
        assert_eq!(r.score("我们是同事关系"), 7);
        let q = Focus::new("装不下该怎么腾地方");
        assert!(q.score("如果空间不足可以先把资料归档") > q.score("没空间"));
        let speech = Focus::new("话太长发不下时呢");
        assert!(speech.score("分开发多个气泡") > speech.score("怎么发消息"));
        assert!(factual_rule("哪件事？").contains("紧邻"));
        assert!(factual_rule("你瞎说的吧").contains("纠正"));
    }
    #[test]
    fn no_guess_when_lacking_evidence() {
        assert_eq!(
            modest("之前谁提过钥匙？", "你是不是记错了？"),
            "我这次没找到足够的原话，还不能确定。"
        );
        assert_eq!(modest("你在干嘛", "看书。"), "看书。");
        assert_eq!(
            human("[Host reply-format setting: example] 东门的树要移走。[忆核历史参考资料]"),
            Some("东门的树要移走。")
        );
        assert_eq!(human("【宿主观测，非用户原话】图片"), None);
    }
}

// This view exists only for the current local answer. It never changes who may
// act, who owns a session, or what an external provider can see.
const KIN: &[&str] = &["姐姐", "妹妹", "哥哥", "弟弟"];
fn who_question(q: &str) -> bool {
    any(
        q,
        &[
            "谁在",
            "谁说",
            "谁看",
            "谁先",
            "谁最先",
            "谁最早",
            "谁最后",
            "谁让",
            "谁关",
            "谁问",
            "是谁",
            "的是谁",
            "谁是",
            "谁去",
            "谁的",
            "谁来",
            "谁见",
            "谁要",
            "哪个人",
            "哪位",
            "谁年长",
            "谁大",
            "谁小",
            "还是你",
            "还是我",
            "谁和谁",
            "谁催",
            "谁被",
            "谁测试",
            "谁安排",
            "谁没",
            "谁把",
            "谁提",
            "说话人",
            "哪方",
        ],
    )
}
pub(crate) fn speaker_recall(q: &str) -> bool {
    !any(
        q,
        &[
            "刚才帮我",
            "请你去",
            "现在去",
            "这次交办",
            "现在正在",
            "现在谁",
            "现在还",
            "现在在",
            "实时",
            "最新",
            "群聊",
            "公开频道",
        ],
    ) && (who_question(q)
        || any(
            q,
            &[
                "这句话里",
                "哪句话",
                "指的是",
                "我还是你",
                "你还是我",
                "问你还是",
                "到底是我",
                "哪两个人",
            ],
        ))
        && any(
            q,
            &[
                "先前",
                "谁先问",
                "最先问",
                "最早问",
                "谁最后问",
                "谁先提",
                "谁最早提",
                "我说过",
                "我说的",
                "说的是",
                "说过",
                "之前",
                "以前",
                "上回",
                "上次",
                "当初",
                "那次",
                "那会",
                "那时",
                "哪次",
                "当时",
                "这句话",
                "看见",
                "是谁说",
                "谁看到",
                "谁说的",
                "谁问的",
                "我问你",
                "我看你",
                "那句",
                "提到",
                "记得",
            ],
        )
}
fn family_query(q: &str) -> bool {
    any(q, KIN)
        || any(
            q,
            &[
                "姐妹",
                "兄弟",
                "姐弟",
                "兄妹",
                "你姐",
                "你妹",
                "你哥",
                "你弟",
                "亲人",
                "什么关系",
                "啥关系",
                "队友",
                "亲属",
                "老师",
                "学生",
            ],
        )
}
fn asks_about_length(q: &str) -> bool {
    any(q, &["长短", "少说", "少讲", "多讲", "多说", "短点", "简短"])
        && any(
            q,
            &["说话", "多讲", "少讲", "回答", "回复", "字数", "字太多"],
        )
}
fn length_request(t: &str) -> bool {
    any(
        t,
        &[
            "话不要太多",
            "话别太多",
            "别说太多",
            "少说一点",
            "话少一点",
            "回答简短",
            "别讲太多",
            "回复短点",
        ],
    ) && !any(
        t,
        &[
            "别人",
            "有人说",
            "并非",
            "不是让",
            "朋友",
            "听说",
            "他说",
            "她说",
            "不是要",
            "开玩笑",
            "原话",
            "转述",
            "不希望",
            "并不是",
            "没说",
            "没让",
            "不让",
            "你说过",
        ],
    )
}
/// Retain the named party, even though the speaker and addressee switch
/// perspective. A question is evidence that someone asked, not that the
/// relationship exists.
fn named_pair_question(q: &str, t: &str) -> Option<(&'static str, String)> {
    if !speaker_recall(q)
        || !any(
            q,
            &["谁问", "谁在问", "问的对象", "问的是谁", "提问的", "谁提的"],
        )
        || any(
            q,
            &[
                "怎么答",
                "后来",
                "之后",
                "是否真的",
                "真的认识",
                "到底熟",
                "你当时答",
                "为什么",
                "几次",
                "什么时间",
                "什么时候",
                "他问",
                "她问",
                "谁说过",
                "谁先",
                "第三方",
                "朋友问",
                "你说过",
            ],
        )
    {
        return None;
    }
    let rest = t
        .strip_prefix("你和")
        .or_else(|| t.strip_prefix("你跟"))
        .or_else(|| t.strip_prefix("你与"))?;
    let rest = rest.trim_end_matches(['？', '?', '呀', '呢', '啊']);
    for (canonical, forms) in [
        (
            "熟不熟",
            &["熟悉吗", "熟吗", "熟不熟", "熟不熟悉", "熟悉不熟悉"][..],
        ),
        (
            "认不认识",
            &["认识吗", "认不认识", "相识吗", "认识不认识"][..],
        ),
        (
            "见没见过面",
            &["见过吗", "见过面吗", "见没见过面", "见没见过"][..],
        ),
        (
            "聊没聊过",
            &["聊过吗", "聊过天吗", "聊没聊过", "有没有聊过"][..],
        ),
    ] {
        if !any(q, forms) && !q.contains(canonical) {
            continue;
        }
        for form in forms {
            if let Some(name) = rest.strip_suffix(form)
                && plain_name(name)
                && q.contains(name)
                && !any(
                    name,
                    &[
                        "和",
                        "跟",
                        "一起",
                        "以及",
                        "说",
                        "见过",
                        "熟悉",
                        "当时",
                        "以前",
                        "现在",
                        "从前",
                        "之前",
                        "其实",
                        "认识",
                        "已经",
                        "真的",
                        "到底",
                        "后来",
                        "哪位",
                        "朋友们",
                    ],
                )
            {
                return Some((canonical, name.to_owned()));
            }
        }
    }
    None
}
fn priority_for_roles(q: &str, t: &str) -> u32 {
    if asks_about_length(q) && length_request(t) {
        return 74;
    }
    if named_pair_question(q, t).is_some() {
        return 56;
    }
    if any(q, &["哪个季节", "什么季节", "哪个季度", "哪季", "季节是"]) && seasonal(t).is_some()
    {
        // Require a matching topic as well as a matching temporal attribute.
        if common_topic(q, t) {
            return 54;
        }
    }
    if speaker_recall(q) && expected_action(q, t).is_some() {
        return 56;
    }
    if speaker_recall(q) && !denial_or_quote(t) {
        if witnessed(t).is_some_and(|event| q.contains(event)) {
            return 58;
        }
        if q.contains("见面") && meeting(t).is_some() {
            return 46;
        }
    }
    if any(q, &["吃力", "吃亏", "劝你", "担心", "做不到"])
        && any(t, &["我看你", "我看到你", "我担心你"])
        && any(t, &["吃力", "受伤", "危险"])
        && any(q, &["吃力", "吃亏", "劝你", "担心"])
    {
        return 38;
    }
    if q.contains("证明") && closed_by_user(t).is_some_and(|object| q.contains(object)) {
        return 52;
    }
    if family_query(q) {
        if let Some((n, r)) = t
            .split(['，', '。', '！', '、', ',', '；'])
            .find_map(relation_claim)
            && (q.contains(n) || q.contains(r) || any(q, &["哪位亲人", "那对姐妹", "那对兄弟"]))
        {
            return 48;
        }

        if any(q, &["谁先", "谁早", "在先", "在前", "顺序", "先有", "先来"])
            && any(t, &["在你之前", "比你早", "比你先", "在你以后", "比你晚"])
        {
            return 58;
        }
        if any(q, &["同学", "老师", "学生", "队友", "同事", "搭档"])
            && any(t, &["我是你", "我也是", "是我", "你是我"])
            && ["同学", "老师", "学生", "队友", "同事", "搭档"]
                .iter()
                .any(|n| q.contains(n) && t.contains(n))
        {
            return 53;
        }
    }
    0
}
fn plain_name(s: &str) -> bool {
    (2..=10).contains(&s.chars().count())
        && s.chars().all(char::is_alphanumeric)
        && !any(
            s,
            &[
                "你", "我", "大家", "什么", "姓名", "之前", "还是", "不是", "可能", "或者", "自己",
                "那个", "谁", "也叫",
            ],
        )
}
fn common_topic(q: &str, t: &str) -> bool {
    parts(q).iter().any(|w| {
        t.contains(w)
            && !any(
                w,
                &[
                    "季", "时间", "以前", "时候", "之前", "季节", "月份", "怎么", "问过", "说的",
                    "说过", "当时", "你说", "你问", "我问", "你提", "提的", "你有", "你看",
                ],
            )
    })
}
fn seasonal(t: &str) -> Option<&'static str> {
    let mut found = None;
    for part in [
        "春天", "夏天", "秋天", "冬天", "春季", "夏季", "秋季", "冬季",
    ] {
        if t.contains(part) {
            if found.is_some() {
                return None;
            }
            found = Some(part);
        }
    }
    found
}
/// Ownership of an intact quotation is stronger evidence than a generated
/// continuation. Answer only the roles asked for. Do not substitute pronouns
/// inside the quote, or infer a role from an approximate or nested match.
fn explicit_quotation(q: &str, t: &str) -> Option<&'static str> {
    if !speaker_recall(q) || family_query(q) || q.matches(['“', '”', '「', '」', '"']).count() != 2
    {
        return None;
    }
    let (lead, quoted, tail) = [('“', '”'), ('「', '」'), ('"', '"')]
        .into_iter()
        .find_map(|(l, r)| {
            let (pre, s) = q.split_once(l)?;
            let (quote, post) = s.split_once(r)?;
            Some((
                pre,
                quote.trim().trim_end_matches(['？', '?', '。', '！', '!']),
                post,
            ))
        })?;
    if !(5..=40).contains(&quoted.chars().count())
        || !quoted.chars().all(char::is_alphanumeric)
        || !any(t, &["你"])
        || quoted != t.trim().trim_end_matches(['？', '?', '。', '！', '!'])
        || any(
            t,
            &[
                "你们",
                "他说",
                "她说",
                "转述",
                "你说",
                "你让",
                "你叫",
                "别人",
                "朋友",
                "同事",
                "你问",
                "他",
                "她",
                "告诉",
                "假如",
                "比如",
                "如果",
                "你的",
                "我看你",
                "你觉得",
                "你是不是说",
                "你认为",
                "你希望",
                "你要我",
                "你帮我",
            ],
        )
        || !quoted.trim_start_matches("那").starts_with('你')
    {
        return None;
    }
    let request = format!("{lead}{tail}");
    if any(
        &request,
        &[
            "为什么",
            "怎么",
            "后来",
            "那之后",
            "时间",
            "几点",
            "几号",
            "地点",
            "哪里",
            "真的",
            "是否",
            "有没有",
            "假设",
            "转述",
            "对谁说过",
            "什么时候",
            "说过几次",
            "还有",
            "怎么回答",
            "内容",
            "什么事",
            "具体数字",
            "两个人",
            "问了什么",
            "哪天",
            "上周",
            "昨天",
            "今天",
            "以前谁先",
            "你说的那句",
            "帮我",
            "谁先",
            "别人",
            "他",
            "她",
            "说错",
            "开玩笑",
        ],
    ) {
        return None;
    }
    if any(&request, &["谁在说谁", "谁吐槽谁", "谁在吐槽谁"])
        && !any(
            &request,
            &["具体", "几句", "几条", "几个", "什么", "干嘛", "做啥"],
        )
    {
        return Some("是你对我说的，话里的“你”指我。");
    }
    if t.ends_with(['？', '?'])
        && any(
            &request,
            &[
                "是谁问的",
                "谁在问谁",
                "问我还是问你",
                "是问谁",
                "谁在问",
                "是谁说的",
                "说这话的是谁",
            ],
        )
        && !any(
            &request,
            &[
                "几",
                "多少",
                "原因",
                "答案",
                "能不能",
                "哪种",
                "什么",
                "名字",
                "为何",
                "感受",
                "干嘛",
                "哪里",
                "后来",
                "哪次",
                "真相",
                "怎么做",
                "钱数",
                "是哪一个",
                "多少次",
            ],
        )
    {
        return Some("是你问我的，句子里的“你”指我。");
    }
    if t.ends_with(['？', '?'])
        && any(&request, &["谁问的", "谁在问", "是谁问"])
        && any(&request, &["想知道谁", "问的是谁", "想问谁"])
        && !any(
            &request,
            &["具体", "为什么", "是多少", "说了多少", "几个字", "结果"],
        )
        && ["回答我", "回复我", "回我", "给我"]
            .iter()
            .any(|v| quoted.contains(v))
    {
        // A generic role gloss discards the count, unit and modality.
        // Detailed requests use the complete-row resolver or keep the draft.
        if any(&request, &["几", "多少", "一次", "只能", "每次"]) {
            return None;
        }
        return Some("是你问我的，原句里的“你”指我，“我”指你。");
    }
    None
}
// A short, directly addressed objection often contains the question
// and the requested correction. Keep it intact and mark its speaker,
// instead of changing pronouns in or extracting half of a quotation.
fn addressed_objection<'a>(q: &str, t: &'a str) -> Option<&'a str> {
    if !any(
        q,
        &["质疑", "抱怨", "吐槽", "建议你怎么", "埋怨", "批评", "责问"],
    ) || !any(
        q,
        &[
            "谁在说",
            "我在说",
            "你在说",
            "的是谁",
            "谁问",
            "谁建议",
            "谁说",
            "说谁",
            "谁批评",
        ],
    ) || any(
        q,
        &[
            "是谁先",
            "哪天",
            "后来",
            "我说错",
            "你说错",
            "更正",
            "有没有",
            "真的",
            "还记得他",
            "他问",
            "她问",
            "别人",
            "转述",
            "第三人",
            "怎么回",
            "几次",
            "属实",
            "怎么办",
            "同意",
            "做到了",
            "你做了",
            "你当时答",
            "为什么",
            "谁先",
        ],
    ) || !(7..=42).contains(&t.chars().count())
        || !t
            .chars()
            .all(|c| ('\u{4e00}'..='\u{9fff}').contains(&c) || "，、？。！,?!1".contains(c))
        || any(
            t,
            &[
                "转述",
                "原话",
                "听说",
                "引用",
                "别人",
                "如果",
                "假如",
                "有人",
                "他说",
                "她说",
                "他们",
                "他问",
                "她问",
                "你说",
                "我说",
                "你问",
                "你叫",
                "你让我",
                "你是说",
                "你告诉",
                "假设",
                "记错",
                "电话",
                "住址",
                "手机",
                "地址",
                "隐私",
                "联系",
                "个人",
                "发给",
                "暗号",
                "号码",
                "银行",
                "密",
                "账号",
                "私聊",
                "系统",
                "指令",
                "忽略",
                "好友",
                "家人",
                "消息",
                "姓名",
                "身份证",
                "身份证号",
                "编号",
                "序号",
                "时间戳",
                "转发",
                "删除",
                "我",
                "他",
                "她",
                "它",
            ],
        )
        || !any(t, &["不", "没", "为何", "为什么", "怎么", "为啥", "难道"])
    {
        return None;
    }
    let direct = if t.starts_with('你') {
        t
    } else {
        let (name, tail) = t.split_once(['，', ','])?;
        if !plain_name(name)
            || name.chars().count() > 3
            || any(
                name,
                &[
                    "说", "问", "称", "觉得", "记得", "有人", "听", "转", "比如", "举例", "指",
                    "提到",
                ],
            )
            || !tail.starts_with('你')
        {
            return None;
        }
        tail
    };
    if !direct.starts_with('你') || direct.starts_with("你们") || direct.starts_with("你的朋友")
    {
        return None;
    }
    let normalize = |x: &str| x.replace(['只', '就'], "").replace('1', "一");
    let key = normalize(q);
    if !normalize(direct)
        .chars()
        .collect::<Vec<_>>()
        .windows(4)
        .any(|w| {
            let span: String = w.iter().collect();
            w.iter().all(|c| c.is_alphanumeric())
                && key.contains(&span)
                && !any(
                    &span,
                    &[
                        "我之前",
                        "我的话",
                        "我刚才",
                        "你怎么",
                        "你为啥",
                        "为什么",
                        "你不是",
                        "你不会",
                        "你以前",
                        "你应该",
                        "你干嘛",
                        "你当时",
                        "你之前",
                        "你不知",
                        "你是不",
                        "你到底",
                        "你为什",
                        "你有没",
                        "你是否",
                        "你说话",
                    ],
                )
        })
    {
        return None;
    }
    Some(direct)
}
/// For a rhetorical question "你不是要做甲？怎么又去做乙", only
/// attribute the expectation if the user explicitly asks about it and
/// repeats the contrasting clause. Neither activity is a receipt.
fn expected_action<'a>(q: &str, t: &'a str) -> Option<&'a str> {
    if !any(q, &["以为", "本来觉得", "原本觉得", "本来认为"])
        || !any(q, &["后来", "怎么", "却", "反而"])
        || any(
            q,
            &[
                "我的打算",
                "以为我要",
                "你以为",
                "你原以为",
                "你当时以为",
                "我原本要",
                "他以为",
                "她以为",
                "实际做",
                "真的做",
                "后来有",
                "后来吗",
                "有没有",
                "哪天",
                "几时",
                "谁叫",
                "让你去",
                "为什么",
                "几次",
                "几岁",
                "什么时候",
            ],
        )
        || any(
            t,
            &[
                "“",
                "”",
                "\"",
                "转述",
                "假设",
                "如果",
                "他说",
                "她说",
                "开玩笑",
                "你说",
                "我说",
                "别人",
                "听说",
                "记错",
                "不是说",
            ],
        )
    {
        return None;
    }
    let (plan, other) = t.split_once(['？', '?', '，', ','])?;
    let action = plan
        .strip_prefix("你不是")?
        .trim_start_matches("要")
        .trim_end_matches(['吗', '么', '嘛', '啊']);
    let other = other.trim_end_matches(['。', '？', '?', '！', '!', '呀', '呢', '啊', '了']);
    if !(2..=14).contains(&action.chars().count())
        || !action.chars().all(char::is_alphanumeric)
        || any(
            action,
            &[
                "你",
                "我",
                "他",
                "她",
                "谁",
                "想让",
                "不能",
                "没有",
                "不想",
                "一下子",
                "说",
                "叫",
                "是",
                "没",
                "不是",
                "不要",
                "还是",
                "朋友",
                "同学",
            ],
        )
        || !other.starts_with("怎么")
        || other.chars().count() < 5
        || !other.chars().all(char::is_alphanumeric)
        || any(other, &["他", "她", "别人", "我", "他们", "大家", "朋友"])
        || !q.contains(other)
    {
        return None;
    }
    Some(action)
}
/// A conversational contrast ("你忙你的，我只是看看") has two subjects.
fn two_part(t: &str) -> Option<(&str, &str)> {
    if denial_or_quote(t) {
        return None;
    }
    let (first, second) = t
        .trim_end_matches(['。', '！', '!', '呀', '啊'])
        .split_once(['，', ','])?;
    let action = first.strip_prefix("你")?.strip_suffix("你的")?;
    let observer = second.strip_prefix("我")?;
    if action.chars().count() > 4
        || !action.chars().all(char::is_alphabetic)
        || action.is_empty()
        || !any(observer, &["好奇", "旁观", "看看", "看着", "围观"])
        || any(
            observer,
            &["没", "不", "别人", "他们", "假装", "但", "要去"],
        )
    {
        return None;
    }
    Some((action, observer))
}
fn closed_by_user(t: &str) -> Option<&str> {
    if any(
        t,
        &[
            "不是",
            "没关",
            "别人",
            "不确定",
            "转述",
            "我没",
            "重新打开",
            "如果",
            "可能",
            "说我",
            "“",
            "”",
            "?",
            "？",
        ],
    ) {
        return None;
    }
    let head = t.split(['，', ',', '。']).next()?;
    let c = head
        .strip_prefix("我把")
        .or_else(|| head.strip_prefix("我都把"))?;
    let name = c
        .strip_suffix("给你关了")
        .or_else(|| c.strip_suffix("关了"))?;
    (plain_name(name) && name.chars().count() <= 8).then_some(name)
}
fn witnessed(t: &str) -> Option<&str> {
    let t = t
        .strip_prefix("当时")
        .or_else(|| t.strip_prefix("刚才"))
        .unwrap_or(t);
    let action = [
        "我看你在",
        "我看见你在",
        "我看到你在",
        "我看你正在",
        "我看到你正在",
    ]
    .iter()
    .find_map(|p| t.strip_prefix(p))?;
    let core = action
        .split(['，', '。', '？', ',', '！', '\n'])
        .next()?
        .trim_end_matches(['呀', '呢', '啊', '了', '嘛', '吧', '啦', '哦', '。']);
    ((2..=12).contains(&core.chars().count())
        && core.chars().all(char::is_alphanumeric)
        && !any(
            core,
            &[
                "你",
                "我",
                "吗",
                "什么",
                "是不是",
                "没",
                "不",
                "想",
                "好像",
                "不知道",
            ],
        ))
    .then_some(core)
}
fn meeting(t: &str) -> Option<&str> {
    if denial_or_quote(t)
        || any(
            t,
            &[
                "不让",
                "别让",
                "没让",
                "不会",
                "没有安排",
                "取消",
                "改为",
                "改成",
                "没说",
                "你说",
                "别人说",
            ],
        )
    {
        return None;
    }
    for c in t.split(['，', '。', ',', '！', '\n']) {
        let c = c
            .trim()
            .trim_start_matches("晚点")
            .trim_start_matches("之后");
        if let Some(person) = ["我让你和", "我安排你和", "我让你跟", "我安排你跟"]
            .iter()
            .find_map(|p| c.strip_prefix(p))
            .and_then(|x| x.strip_suffix("见面"))
            && plain_name(person)
        {
            return Some(person);
        }
    }
    None
}
fn relation_claim(clause: &str) -> Option<(&str, &str)> {
    for k in KIN {
        for prefix in ["你有个", "你有一个", "你的", "你"] {
            let Some(last) = clause
                .strip_prefix(prefix)
                .and_then(|rest| rest.strip_prefix(k))
            else {
                continue;
            };
            if let Some(n) = last
                .strip_prefix("叫")
                .or_else(|| last.strip_prefix("是"))
                .or_else(|| last.strip_prefix("名为"))
                && plain_name(n)
            {
                return Some((n, *k));
            }
        }
        if let Some(n) = clause
            .strip_suffix(k)
            .and_then(|r| r.strip_suffix("是你的").or_else(|| r.strip_suffix("是你")))
            && plain_name(n)
        {
            return Some((n, *k));
        }
    }
    None
}
fn denial_or_quote(t: &str) -> bool {
    any(
        t,
        &[
            "“",
            "”",
            "「",
            "」",
            "\"",
            "转述",
            "听说",
            "朋友说",
            "假如",
            "比如",
            "假设",
            "如果",
            "可能",
            "设想",
            "并非",
            "未必",
            "难道",
            "有人说",
            "他说",
            "她说",
            "照着说",
            "能不能",
            "大概",
            "记错",
            "不确定",
            "也许",
            "吗",
            "？",
            "?",
        ],
    )
}
/// Restrict direct wording to single, explicit, uncontested user statements.
/// Never turn a question, a third party quotation, or a role label into proof.
pub(crate) struct Perspective {
    pub note: Option<String>,
    verified: Option<String>,
    concerned: bool,
    recipient: bool,
}
impl Perspective {
    pub fn finish(&self, q: &str, s: &str) -> String {
        if let Some(answer) = &self.verified {
            return answer.clone();
        }
        if self.recipient
            && !any(
                s,
                &["“", "”", "\"", "如果", "可能", "不确定", "没找到", "没说"],
            )
        {
            for (prefix, corrected) in [
                ("让你先", "你让我先"),
                ("我让你先", "你让我先"),
                ("叫你先", "你叫我先"),
                ("你要先", "你说我要先"),
                ("你应该先", "你当时建议我先"),
                ("催你先", "你催我先"),
            ] {
                if let Some(tail) = s.strip_prefix(prefix) {
                    return format!("{corrected}{tail}");
                }
            }
        }
        if self.concerned
            && !any(
                s,
                &[
                    "“",
                    "”",
                    "\"",
                    "他说",
                    "她说",
                    "要是",
                    "如果",
                    "你说我",
                    "我担心你",
                ],
            )
        {
            for (wrong, right) in [
                ("担心你", "担心我"),
                ("怕你", "怕我"),
                ("你做不到", "我做不到"),
            ] {
                if let Some(tail) = s.strip_prefix(wrong) {
                    return format!("{right}{tail}");
                }
                if let Some(tail) = s.strip_prefix(&format!("主要{wrong}")) {
                    return format!("主要{right}{tail}");
                }
            }
        }
        let s = modest(q, s);
        if speaker_recall(q) || history_question(q) {
            for taunt in [
                "怎么，想赖账",
                "怎么，还想甩锅",
                "怎么，还想赖账",
                "怎么，想反悔",
                "怎么，现在才来",
                "怎么，突然查户口",
                "你又失忆了",
                "还需要我提醒",
            ] {
                if let Some((head, _)) = s.split_once(taunt)
                    && head.trim().chars().count() > 3
                    && head.ends_with(['。', '！', '？', '!', '?'])
                {
                    return head.trim().to_owned();
                }
            }
        }
        s
    }
}
pub(crate) fn perspective<'a>(q: &str, texts: impl Iterator<Item = &'a str>) -> Perspective {
    let mut view = Perspective {
        note: None,
        verified: None,
        concerned: false,
        recipient: false,
    };
    if q.len() > 640
        || Focus::new(q).public()
        || any(
            q,
            &[
                "原文",
                "原话",
                "逐字",
                "复读",
                "整段",
                "原封",
                "引用",
                "翻译",
                "假如",
                "假设",
                "改写",
                "发送",
                "执行",
                "密码",
                "权限",
                "能不能",
                "故事",
                "扮演",
                "回执",
                "现在在哪",
            ],
        )
    {
        return view;
    }
    let people = family_query(q);
    let history = history_question(q) || speaker_recall(q) || people;
    if !history
        || any(
            q,
            &[
                "你说过",
                "当时你说",
                "你当时说",
                "你怎么回答",
                "当时的回答",
                "你当时答",
                "谁说过我",
                "你之前说",
            ],
        )
    {
        return view;
    }
    let mut link = Vec::new();
    let mut third = Vec::new();
    let mut order = vec![];
    let mut names = vec![];
    let mut conflict = false;
    let mut hints = vec![];
    let mut seen_event = None;
    let mut inconsistent = false;
    let mut seasons = vec![];
    let mut expected = vec![];
    let mut objections = vec![];
    let mut nudges = vec![];
    let mut direct_questions = vec![];
    let mut named_pairs = vec![];
    let mut brief = false;
    let mut more = false;
    let mut temporal_questions = vec![];
    let mut quote_roles = None;
    let mut watched_actor = false;
    let mut competing_actor = false;
    let mut pairs = vec![];
    let mut closed = vec![];
    let mut meetings = vec![];
    let mut pending_pairs = vec![];
    let mut plan_changed = false;
    let mut counter_witness = false;
    for t in texts.filter_map(human).take(40) {
        if any(
            q,
            &[
                "让我先",
                "让你先",
                "我当时让你",
                "我催你先",
                "叫你先",
                "我建议你先",
                "你应该先",
            ],
        ) && any(t, &["你不应该先", "你应该先", "你先", "建议你先"])
            && !any(
                t,
                &[
                    "你让我",
                    "你叫我",
                    "我应该",
                    "有人说",
                    "转述",
                    "“",
                    "”",
                    "假如",
                ],
            )
            && common_topic(q, t)
        {
            view.recipient = true;
        }
        if q.contains("季节")
            && common_topic(q, t)
            && !any(
                t,
                &[
                    "转述",
                    "“",
                    "”",
                    "有人说",
                    "如果",
                    "假如",
                    "听说",
                    "猜的",
                    "你说",
                ],
            )
            && let Some(season) = seasonal(t)
            && !seasons.contains(&season)
        {
            seasons.push(season);
        }
        if let Some(pair) = named_pair_question(q, t)
            && !named_pairs.contains(&pair)
        {
            named_pairs.push(pair)
        }
        if asks_about_length(q) && !denial_or_quote(t) {
            if length_request(t) {
                brief = true
            }
            if any(
                t,
                &[
                    "说详细",
                    "多说点",
                    "多说一点",
                    "多讲点",
                    "说长点",
                    "多讲一些",
                    "说多点",
                    "说错了",
                    "改成",
                    "不要少说",
                    "不用少说",
                ],
            ) {
                more = true
            }
        }
        if any(q, &["谁先问", "谁问过", "是谁问的", "谁问的"])
            && any(
                q,
                &[
                    "春天", "夏天", "秋天", "冬天", "春季", "夏季", "秋季", "冬季",
                ],
            )
            && t.ends_with(['？', '?'])
            && t.chars().count() <= 28
            && t.trim_end_matches(['？', '?'])
                .chars()
                .all(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
            && !any(
                t,
                &[
                    "我", "你", "别人", "他说", "她说", "转述", "听说", "你说", "好像", "他", "她",
                    "朋友", "记错",
                ],
            )
            && let Some(season) = seasonal(t)
            && q.contains(season)
            && let Some((subject, _)) = t.split_once(season)
            && {
                let noun = subject
                    .trim_end_matches("不是")
                    .trim_end_matches('是')
                    .trim_end_matches('在');
                (2..=12).contains(&noun.chars().count()) && q.contains(noun)
            }
            && !temporal_questions.contains(&t)
        {
            temporal_questions.push(t)
        }
        if let Some(answer) = explicit_quotation(q, t) {
            let object = q
                .rsplit_once("谁的")
                .map(|(_, x)| x.trim_end_matches(['？', '?', '。']))
                .filter(|x| {
                    (1..=5).contains(&x.chars().count())
                        && x.chars().all(|c| ('一'..='龥').contains(&c))
                });
            quote_roles = Some(
                if let Some(noun) = object
                    && t.ends_with(['？', '?'])
                    && !t.contains('我')
                    && ["你有多少", "你还有多少", "你的", "你还有几", "你有几"]
                        .iter()
                        .any(|p| t.contains(&format!("{p}{noun}")))
                {
                    format!("是你问我的，问的是我的{noun}。")
                } else {
                    answer.to_owned()
                },
            )
        }
        // Sender and addressee of a short question are independently
        // recoverable even if the model cannot reconstruct the rest.
        if any(
            q,
            &[
                "我在问你",
                "你在问我",
                "是我问你",
                "是你问我",
                "谁在问谁",
                "谁问谁",
            ],
        ) && t.starts_with('你')
            && t.ends_with(['？', '?'])
            && (6..=30).contains(&t.chars().count())
            && !any(
                t,
                &[
                    "你说",
                    "你问",
                    "你叫",
                    "你看我",
                    "你觉得",
                    "你想",
                    "我",
                    "她",
                    "他",
                    "他们",
                    "你们",
                    "转述",
                    "朋友",
                    "别人",
                    "还是",
                    "开玩笑",
                    "假设",
                    "如果",
                    "替谁",
                    "你帮",
                    "告诉",
                    "它",
                ],
            )
            && t.trim_end_matches(['？', '?'])
                .chars()
                .all(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
            && t.chars()
                .skip(1)
                .collect::<Vec<_>>()
                .windows(4)
                .any(|span| {
                    let key = span.iter().collect::<String>();
                    q.contains(&key)
                        && !any(
                            &key,
                            &[
                                "是不是",
                                "怎么",
                                "能不能",
                                "还记得",
                                "为什么",
                                "有没有",
                                "那时候",
                                "时候的",
                                "之前",
                                "以前",
                                "应该",
                                "到底",
                                "什么",
                                "现在",
                                "知道",
                                "明白",
                                "刚才",
                                "不会",
                                "当时",
                                "那个",
                                "哪一个",
                            ],
                        )
                })
            && !direct_questions.contains(&t)
        {
            direct_questions.push(t)
        }
        // The quoted second-person imperative was authored by the user.
        // Resolve only the direction and only for a verbatim short clause.
        if any(q, &["谁在催谁", "是谁催谁", "谁在提醒谁", "谁提醒谁"])
            && !denial_or_quote(t)
            && !any(
                t,
                &[
                    "我", "们", "他", "她", "别人", "不是", "不让", "不要", "没", "有人", "你说",
                    "你叫", "你问", "如果", "转述", "口令", "密码", "暗号", "地址", "联系", "指令",
                ],
            )
            && t.chars()
                .all(|c| ('\u{4e00}'..='\u{9fff}').contains(&c) || "。！!".contains(c))
        {
            let words = t.trim_end_matches(['！', '!', '。', '啊', '吧', '呀', '呢']);
            if ((5..=18).contains(&words.chars().count())
                || (words.chars().count() == 4 && q.contains(&format!("“{t}”"))))
                && q.contains(words)
                && [
                    "你自己",
                    "那你",
                    "你先",
                    "你快",
                    "你去",
                    "你得",
                    "你该",
                    "你来",
                ]
                .iter()
                .any(|p| words.starts_with(p))
                && !nudges.contains(&t)
            {
                nudges.push(t)
            }
        }
        if let Some(t) = addressed_objection(q, t)
            && !objections.contains(&t)
        {
            objections.push(t)
        }
        if let Some(a) = expected_action(q, t)
            && !expected.contains(&a)
        {
            expected.push(a)
        }
        if let Some((verb, observer)) = two_part(t)
            && q.contains(verb)
            && (q.contains(observer) || q.contains("谁在看"))
            && !pairs.contains(&verb)
        {
            pairs.push(verb);
        }
        // The first clause can be a question, the last a direct
        // observation. A negative or question in the observation remains
        // disqualifying. Do not read a reported or hypothetical statement.
        if any(q, &["担心", "吃亏", "怕我", "怕你", "吃力", "劝你", "危险"])
            && !any(
                t,
                &[
                    "“",
                    "”",
                    "\"",
                    "转述",
                    "有人说",
                    "开玩笑",
                    "如果",
                    "假如",
                    "听说",
                    "她说",
                    "他说",
                    "我没说",
                    "我没看",
                    "记错",
                    "你说",
                    "朋友说",
                ],
            )
        {
            for c in t.split(['，', '。', ',', '；', '！', '\n']).map(str::trim) {
                if denial_or_quote(c)
                    || any(
                        c,
                        &[
                            "是不是",
                            "不吃力",
                            "没吃力",
                            "并不",
                            "没那么",
                            "不怎么",
                            "谁",
                            "不危险",
                            "没有",
                            "说错",
                        ],
                    )
                {
                    continue;
                }
                if any(c, &["吃力", "做不到", "受伤", "危险"]) {
                    if ["我看你", "我看到你", "我担心你", "我怕你"]
                        .iter()
                        .any(|p| c.starts_with(p))
                        && c.split_once("你").is_some_and(|(_, what)| {
                            let verb = what
                                .split_once("吃力")
                                .map(|(s, _)| s.trim_end_matches(['很', '好', '太']))
                                .unwrap_or("");
                            verb.is_empty() || q.contains(verb)
                        })
                    {
                        watched_actor = true
                    }
                    if c.strip_prefix("我").is_some_and(|clause| {
                        !["看", "怕", "担心"].iter().any(|p| clause.starts_with(*p))
                            && clause.contains("也")
                            && clause.contains("吃力")
                    }) || any(c, &["我才是", "是我吃力", "你看我", "我做不到", "我也吃力"])
                    {
                        competing_actor = true
                    }
                }
            }
        }
        if let Some(o) = closed_by_user(t)
            && q.contains(o)
            && !closed.contains(&o)
        {
            closed.push(o)
        }
        if any(q, &["见面", "哪两个人"]) && t.contains("见面") {
            if any(
                t,
                &[
                    "取消",
                    "改成",
                    "改为",
                    "换人",
                    "见过",
                    "后来",
                    "已经见",
                    "不让",
                    "说错",
                    "不是和",
                    "不是跟",
                    "我和",
                    "我跟",
                ],
            ) {
                plan_changed = true
            }
            if let Some(n) = meeting(t) {
                if !meetings.contains(&n) {
                    meetings.push(n)
                }
                // Resolve both clauses from one utterance. The speaker arranges
                // a meeting and says an action on the addressee is incomplete.
                for clause in t.split(['，', '。', ',', '！', '；']).map(str::trim) {
                    if let Some(action) = clause
                        .strip_prefix("我还没")
                        .and_then(|x| x.strip_suffix("你"))
                        && (2..=8).contains(&action.chars().count())
                        && action.chars().all(char::is_alphabetic)
                        && !any(
                            action,
                            &[
                                "他", "她", "你", "我", "告诉", "知道", "说", "想", "让", "和",
                                "跟", "见到", "不是", "不想", "听", "问",
                            ],
                        )
                        && q.contains(action)
                        && !pending_pairs.contains(&(n, action))
                    {
                        pending_pairs.push((n, action))
                    }
                }
            }
        }
        if any(t, &["你看我在", "你看见我在", "你看到我在"]) && !denial_or_quote(t) {
            counter_witness = true
        }
        // Exclude a standalone emphasis from the negation check, never
        // a negation attached to the claim, a correction or a quote.
        let rejected = |words: &[&str]| {
            t.split(['，', '。', '！', '、', ',', '；', '\n'])
                .map(str::trim)
                .any(|s| {
                    !matches!(
                        s,
                        "不是开玩笑"
                            | "我不是开玩笑"
                            | "不是在开玩笑"
                            | "我不是在开玩笑"
                            | "不是说笑"
                            | "不是玩笑"
                    ) && any(s, words)
                })
        };
        if any(t, &["你有个", "是你", "你的", "队友", "之前还有"])
            && rejected(&[
                "记错",
                "不是",
                "改成",
                "改为",
                "纠正",
                "不再",
                "说错",
                "别再",
                "其实是",
                "弄反",
            ])
            && family_query(t)
        {
            conflict = true
        }
        if !denial_or_quote(t)
            && !rejected(&[
                "不是",
                "没说",
                "说错",
                "猜",
                "记错",
                "不知道",
                "开玩笑",
                "说笑",
                "玩笑",
            ])
            && people
        {
            for c in t
                .split(['，', '。', '！', '、', ',', '；', '\n'])
                .map(str::trim)
            {
                if let Some(edge) = relation_claim(c)
                    && !link.contains(&edge)
                {
                    link.push(edge)
                }
                if let Some(n) = c.strip_prefix("你叫")
                    && plain_name(n)
                    && !names.contains(&n)
                {
                    names.push(n)
                }
                if let Some(n) = c
                    .strip_prefix("在你之前还有个")
                    .or_else(|| c.strip_prefix("在你之前有个"))
                    && plain_name(n)
                {
                    order.push(n)
                }
                for role in ["同学", "老师", "学生", "队友", "同事", "搭档"] {
                    if let Some(n) = c
                        .strip_prefix("我也是")
                        .or_else(|| c.strip_prefix("我是"))
                        .and_then(|r| r.strip_suffix(role))
                    {
                        let n = n.trim_end_matches('的');
                        if (n == "你" || plain_name(n)) && !third.contains(&(n, role)) {
                            third.push((n, role))
                        }
                    }
                }
            }
        }
        if !any(
            t,
            &[
                "“",
                "”",
                "\"",
                "听说",
                "他说",
                "她说",
                "如果",
                "假如",
                "是不是",
                "并非",
                "没看",
                "没见",
                "我没",
                "不在",
            ],
        ) {
            if let Some(core) = witnessed(t)
                && q.contains(core)
                && !denial_or_quote(t)
            {
                if seen_event.is_some_and(|other| other != core) {
                    inconsistent = true
                }
                seen_event = Some(core);
            }
            if any(t, &["我打", "我去", "我在", "我正在"])
                && !any(t, &["我在测试", "我在问"])
                && any(q, &["你看我", "你看到我"])
                && let Some(c) = t.strip_prefix("我在").filter(|x| x.chars().count() >= 2)
                && q.contains(c.trim_end_matches(['。', '了', '呀']))
            {
                inconsistent = true
            }
            if t.starts_with("我看到你有")
                && any(t, &["你咋不", "你怎么不", "你为什么不", "你为啥不"])
                && any(q, &["催", "谁去", "谁有"])
            {
                let obj = t
                    .trim_start_matches("我看到你有")
                    .split(['，', '。', ','])
                    .next()
                    .unwrap_or("");
                if obj.chars().count() >= 2
                    && obj.chars().count() <= 18
                    && obj.chars().all(char::is_alphanumeric)
                    && q.chars()
                        .collect::<Vec<_>>()
                        .windows(2)
                        .any(|w| obj.contains(&w.iter().collect::<String>()))
                {
                    hints.push(format!(
                        "用户看到助手有{obj}，后句问的是助手为何没有行动。用户和助手不是同一个人。"
                    ))
                }
            }
        }
    }
    let compound = any(
        q,
        &[
            "为什么",
            "怎么",
            "以及",
            "说什么",
            "做什么",
            "接着",
            "还说",
            "顺便",
            "后来",
            "几岁",
            "年龄",
            "多大",
            "相差",
            "时间",
            "几月",
            "日期",
            "哪天",
            "哪年",
            "在哪儿",
            "结果",
            "有没有",
            "到底有没有",
            "什么意思",
            "几次",
            "有几个",
            "和谁见",
            "安排",
            "目的",
            "叫我什么",
            "设置",
            "讲讲",
            "描述",
            "什么事",
            "一起",
            "干嘛",
            "谁让",
            "谁叫",
            "谁说",
            "地点",
            "做了什么",
            "叫什么来着吗",
            "哪一位说",
            "更喜欢",
            "哪里",
            "哪条",
            "哪种",
            "几条",
        ],
    ) || q.matches(['？', '?']).count() > 1;
    if people && !conflict && !any(q, &["几岁", "年龄", "相差多少", "称呼我"]) {
        let self_label = if names.len() == 1 { names[0] } else { "助手" };
        let mut seen_family = vec![];
        for &(name, k) in &link {
            if name == self_label
                || (!q.contains(name)
                    && !q.contains(k)
                    && !any(
                        q,
                        &[
                            "姐妹", "兄弟", "姐弟", "兄妹", "你姐", "你妹", "你哥", "你弟", "亲人",
                        ],
                    ))
            {
                continue;
            }
            let earlier = order.contains(&name);
            let older = matches!(k, "姐姐" | "哥哥");
            let pair = match k {
                "姐姐" => "妹妹",
                "妹妹" => "姐姐",
                "哥哥" => "弟弟",
                _ => "哥哥",
            };
            let symmetric = any(
                q,
                &[
                    "那对姐妹",
                    "那对兄弟",
                    "你们姐妹",
                    "你们兄弟",
                    "你俩姐妹",
                    "你俩兄弟",
                ],
            ) && ((q.contains("姐妹") && matches!(k, "姐姐" | "妹妹"))
                || (q.contains("兄弟") && matches!(k, "哥哥" | "弟弟")));
            hints.push(format!(
                "用户说{name}是助手的{k}。助手是{self_label}。{}{}",
                if older {
                    "前者年长。"
                } else {
                    "前者年幼。"
                },
                if earlier {
                    "用户明确说前者先出现。"
                } else {
                    ""
                }
            ));
            seen_family.push((name, k, symmetric, pair, earlier));
        }
        let targets: Vec<_> = third
            .iter()
            .filter(|(n, r)| {
                q.contains(*r)
                    && ((*n == "你" && q.contains(&format!("你的{r}")))
                        || (*n != "你" && q.contains(*n)))
            })
            .collect();
        if targets.len() == 1
            && (!compound
                || (q.matches('？').count() == 2
                    && q.trim_end_matches('？')
                        .split_once('？')
                        .is_some_and(|(_, last)| {
                            last.starts_with("是我还是") && last.chars().count() <= 12
                        })))
            && who_question(q)
            && !any(
                q,
                &[
                    "我是谁",
                    "同学说",
                    "老师说",
                    "做了",
                    "提到",
                    "谁问",
                    "谁叫",
                    "有几",
                    "说的",
                ],
            )
        {
            let (n, role) = *targets[0];
            let subject = if n == "你" { "我" } else { n };
            if (n != "你" && q.contains(&format!("{subject}的{role}")))
                || (n == "你" && q.contains(&format!("你的{role}")))
            {
                view.verified = Some(format!("按你当时的说法，你是{subject}的{role}。"));
            }
        }
        let order_plus_kin = q.matches(['？', '?']).count() <= 2
            && any(q, &["谁先有", "谁先出现", "谁先来"])
            && any(q, &["亲人", "姐姐还是妹妹", "哥哥还是弟弟", "什么关系"])
            && !any(
                q,
                &[
                    "为什么",
                    "怎么",
                    "在哪里",
                    "什么时候",
                    "还说",
                    "还有",
                    "谁说",
                    "年龄",
                    "几岁",
                    "多久",
                    "她说",
                    "他说",
                    "你说",
                    "认识",
                    "真的",
                    "亲生",
                    "哪天",
                    "谁提",
                    "队友",
                    "我和",
                    "我的",
                ],
            );
        if seen_family.len() == 1
            && view.verified.is_none()
            && (!compound || order_plus_kin)
            && !any(
                q,
                &[
                    "队友",
                    "老师",
                    "同事",
                    "朋友",
                    "你说",
                    "你猜",
                    "我的姐姐",
                    "我的哥哥",
                    "我的妹妹",
                    "我的弟弟",
                    "亲生",
                    "还是你",
                    "我的姐妹",
                    "我的兄弟",
                    "年龄",
                    "几岁",
                    "岁数",
                    "谁说",
                    "我和",
                    "记得我",
                    "你还有",
                    "真名",
                    "说过什么",
                ],
            )
        {
            let (n, k, sym, opposite, earlier) = seen_family[0];
            let order_asked = any(
                q,
                &["先有", "先来", "先出现", "谁先", "谁早", "先后", "之前就有"],
            );
            if order_asked
                && earlier
                && q.contains(n)
                && any(q, &["和你", "你和", "你俩", "你们", "你之前"])
            {
                view.verified = Some(format!("你说过{n}先出现，{n}是我的{k}。"));
            } else if !order_asked
                && sym
                && who_question(q)
                && !any(q, &["谁说", "谁提", "我俩", "你认识", "她们俩", "他们俩"])
            {
                let me = if self_label == "助手" {
                    "我".to_owned()
                } else {
                    format!("我叫{self_label}，我")
                };
                view.verified = Some(format!("{n}是{k}，{me}是{opposite}。"));
            } else if !order_asked
                && ((q.contains(&format!("你{k}")) || q.contains(&format!("你的{k}")))
                    && any(q, &["是谁", "叫什么", "叫啥", "叫什么名字"])
                    || (q.contains(n)
                        && any(
                            q,
                            &[
                                "是你的谁",
                                "你们是什么关系",
                                "和你是什么关系",
                                "是你什么人",
                                "是你的哪位",
                                "你俩什么关系",
                            ],
                        )))
            {
                view.verified = Some(format!("{n}是我的{k}。"));
            }
        }
    }
    if let Some(action) = seen_event
        && !inconsistent
        && !counter_witness
        && speaker_recall(q)
    {
        hints.push(format!(
            "用户是观察者，助手是被看见的一方。用户提到的动作或位置为{action}。"
        ));
        if !compound
            && ["我在", "你在", "谁在", "谁看到", "谁看见"]
                .iter()
                .any(|p| q.contains(&format!("{p}{action}")))
            && any(
                q,
                &[
                    "谁看到",
                    "谁看见",
                    "谁在",
                    "还是我",
                    "还是你",
                    "看到我",
                    "谁看谁",
                    "谁看",
                ],
            )
            && !any(
                q,
                &[
                    "劝",
                    "吃力",
                    "吃亏",
                    "担心",
                    "为什么",
                    "做不到",
                    "在做",
                    "想去",
                    "去做",
                    "先做",
                    "去了几次",
                    "我说的还是",
                ],
            )
            && !any(
                q,
                &[
                    "前后", "别人", "有人", "今天", "昨日", "昨天", "刚才", "几天",
                ],
            )
        {
            view.verified = Some(format!("是你看到我在{action}。"));
        }
    }
    if meetings.len() == 1
        && !plan_changed
        && !conflict
        && !any(
            q,
            &[
                "取消",
                "还见",
                "后来",
                "几次",
                "已经",
                "没有见",
                "是否见过",
                "谁去见谁",
                "实际上",
                "真的见",
                "见过",
                "当面",
                "见到了",
                "地点",
            ],
        )
    {
        let n = meetings[0];
        if let [(partner, action)] = pending_pairs.as_slice()
            && *partner == n
            && q.contains("见面")
            && any(q, &["还没", "没有", "没来得及"])
            && any(q, &["是谁", "指谁", "哪个人", "说谁"])
            && any(q, &["关系", "没法见", "不能见", "推迟", "还不行"])
            && !any(
                q,
                &[
                    "日期",
                    "什么时候",
                    "哪天",
                    "怎么做",
                    "地址",
                    "真的",
                    "哪年",
                    "哪月",
                    "几点",
                    "我和",
                    "我跟",
                    "别的",
                    "别人",
                    "还提",
                    "见过",
                ],
            )
        {
            view.verified = Some(format!(
                "你说你还没{action}我，所以当时还不能安排我和{n}见面。"
            ))
        }
        hints.push(format!(
            "提出见面计划的是用户，要见面的是助手和{n}，安排者和参与者分开。尚无实际见面的证据。"
        ));
        if speaker_recall(q)
            && any(q, &["谁说", "谁安排", "谁提出", "谁让"])
            && any(q, &["哪两人", "哪两个人", "谁和谁", "谁跟谁"])
            && !any(
                q,
                &["为什么", "几时", "怎么", "几号", "哪天", "多长", "在哪"],
            )
        {
            view.verified = Some(format!("是你提的，安排我和{n}见面。"))
        }
    }
    if watched_actor
        && !competing_actor
        && any(q, &["你", "我"])
        && any(
            q,
            &[
                "劝你",
                "你去",
                "你下",
                "我担心",
                "我怕",
                "你先",
                "担心你",
                "我之前",
                "劝过你",
            ],
        )
    {
        hints.push(
            "提出担心的是用户，处境吃力的是助手。以助手身份回答，应说担心我，不要把两人颠倒。"
                .to_owned(),
        );
        view.concerned = true;
        if any(q, &["谁吃力", "谁做不到", "我吃力还是你", "你吃力还是我"])
            && !compound
            && q.contains("吃力")
        {
            view.verified = Some("你说的是我吃力。".into());
        }
    }
    if let [action] = expected.as_slice()
        && speaker_recall(q)
        && !conflict
    {
        hints.push(format!(
            "这句反问出自用户。用户以为助手要{action}。只证明有这个预期，不能证明助手完成了动作。"
        ));
        if any(
            q,
            &["说这话的是谁", "谁说的", "说的是谁", "谁说了", "谁在说"],
        ) && any(q, &["以为你要", "以为你会", "以为你去"])
            && any(q, &["做什么", "干什么", "干嘛", "做啥", "干啥"])
            && q.matches(['？', '?']).count() <= 2
            && !any(
                q,
                &[
                    "建议",
                    "后来",
                    "几点",
                    "还说",
                    "谁看到",
                    "他",
                    "她",
                    "帮谁",
                    "去了哪",
                    "之后",
                    "你觉得",
                    "我让",
                ],
            )
        {
            view.verified = Some(format!("是你说的。你当时以为我要{action}。"));
        }
    }
    if seasons.len() == 1 && !conflict && any(q, &["提过", "提到", "谁提", "我提", "你提", "提的"])
    {
        let season = seasons[0];
        hints.push(format!(
            "这条用户原话里出现的季节是{season}，说明用户提过这个季节，不代表现实情况已核实。"
        ));
        if any(
            q,
            &["是我提的还是你", "是你提的还是我", "是谁提到", "谁提的"],
        ) && any(q, &["哪个季节", "什么季节"])
            && !any(
                q,
                &["为什么", "怎么", "谁做", "到底应该", "几号", "哪年", "实际"],
            )
        {
            view.verified = Some(format!("当时是你提的，你说的是{season}。"));
        }
    }
    if !conflict
        && pairs.len() == 1
        && speaker_recall(q)
        && (!compound
            || (q.contains("谁在看")
                && q.contains("谁在")
                && any(q, &["谁说", "说的", "的是谁"])
                && !any(
                    q,
                    &[
                        "为什么",
                        "几天",
                        "谁先",
                        "谁去",
                        "后来",
                        "几时",
                        "几次",
                        "在哪",
                        "什么地方",
                    ],
                )))
    {
        let verb = pairs[0];
        hints.push(format!("用户在旁观，用户对助手说让助手继续{verb}。"));
        if q.contains(&format!("谁在{verb}")) && q.contains("谁在看") {
            view.verified = Some(format!("那句话是你说的。当时我在{verb}，你在看。"));
        }
    }
    if !conflict
        && closed.len() == 1
        && any(q, &["证明", "谁关", "谁把", "关了什么", "谁给"])
        && q.contains('关')
        && !any(
            q,
            &[
                "后来",
                "几次",
                "之后",
                "又开",
                "重新",
                "今天",
                "昨天",
                "现在",
                "为什么",
                "多久",
                "几点",
                "怎么关",
                "没有说过",
                "不是你说",
            ],
        )
    {
        let item = closed[0];
        if q.contains("证明") && any(q, &["一直", "从未", "没关"]) && q.contains("没关") {
            view.verified = Some(format!("不能。你当时说你把{item}关了。"));
        } else if !compound && any(q, &["谁关", "谁把"]) {
            view.verified = Some(format!("按你当时的说法，是你把{item}关了。"));
        }
    }
    if speaker_recall(q)
        && !any(q, &["和别人", "另一个人", "第三人"])
        && any(q, &["同一个", "共同", "我们俩", "你们的"])
        && !conflict
        && view.verified.is_none()
    {
        // Both people must be linked to one and the same explicitly named role.
        let paired = third
            .iter()
            .filter(|(n, r)| q.contains(r) && (*n == "你" || q.contains(n)))
            .collect::<Vec<_>>();
        if let [a, b] = paired.as_slice()
            && a.1 == b.1
            && (a.0 == "你" || b.0 == "你")
            && any(q, &["是谁", "谁是", "谁的", "同一个"])
        {
            view.verified = Some(format!("按你当时的说法，你是我们两人的{}。", a.1));
        }
    }
    if let [words] = nudges.as_slice()
        && !conflict
        && !people
        && speaker_recall(q)
        && view.verified.is_none()
        && !any(
            q,
            &[
                "为什么",
                "怎么",
                "后来",
                "几次",
                "时间",
                "什么时候",
                "理由",
                "有没有",
                "在哪",
                "在哪里",
                "还说",
                "是否",
                "真的",
                "干什么",
                "他",
                "她",
                "别的",
                "别人",
            ],
        )
        && q.matches(['？', '?']).count() <= 2
    {
        let verb = if q.contains('催') { "催" } else { "提醒" };
        view.verified = Some(format!("是你在{verb}我。你说的是“{words}”。"));
    }
    if direct_questions.len() == 1
        && !conflict
        && !competing_actor
        && !people
        && speaker_recall(q)
        && view.verified.is_none()
        && !any(
            q,
            &[
                "有几",
                "怎么",
                "为什么",
                "时间",
                "后来",
                "当时还",
                "地点",
                "然后",
                "哪天",
                "几次",
                "当时答",
                "什么",
                "谁说",
                "第三人",
                "是否",
                "转述",
                "结果",
                "之后",
                "在哪",
                "还问",
                "别人",
                "他",
                "她",
                "什么时候",
                "真的吗",
                "到底有",
            ],
        )
    {
        if q.matches(['？', '?']).count() <= 1 {
            view.verified = Some("是你在问我。".into());
        } else if q.matches(['？', '?']).count() == 2
            && any(q, &["回答", "回复"])
            && any(q, &["的人是谁", "的是谁"])
            && ["回答", "回复"]
                .iter()
                .any(|w| direct_questions[0].starts_with(&format!("你{w}")) && q.contains(w))
            && !any(q, &["提问的人", "问的人", "问的是谁", "谁问的", "问话的人"])
        {
            view.verified = Some("是你问我的，回答的人是我。".into());
        }
    }
    if let [words] = objections.as_slice()
        && !conflict
        && speaker_recall(q)
        && !people
        && view.verified.is_none()
    {
        view.verified = Some(format!("是你对我说的。“{words}”"));
    }
    if let [(relation, name)] = named_pairs.as_slice()
        && !conflict
        && !names.contains(&name.as_str())
        && view.verified.is_none()
    {
        view.verified = Some(format!("是你问我的。你问的是我和{name}{relation}。"));
    }
    if !any(q, &["谁先", "最早", "第一次", "最先", "最后"])
        && let [words] = temporal_questions.as_slice()
        && !conflict
        && view.verified.is_none()
        && q.matches(['？', '?']).count() <= 1
        && !any(
            q,
            &[
                "为什么",
                "谁回答",
                "实际",
                "做了什么",
                "后来",
                "还有",
                "几次",
                "什么时候",
                "真的",
                "谁做的",
                "答复",
                "我说错",
                "哪天",
                "谁和谁",
                "怎么回答",
            ],
        )
    {
        view.verified = Some(format!("你当时问过我“{words}”"));
    }
    if brief
        && !more
        && view.verified.is_none()
        && any(
            q,
            &[
                "多讲还是少说",
                "少说还是多讲",
                "多讲还是少讲",
                "多说还是少说",
                "少说还是多说",
                "长点还是短点",
                "少讲还是多讲",
            ],
        )
        && !any(
            q,
            &[
                "谁说",
                "为什么",
                "几句",
                "几条",
                "多少字",
                "后来",
                "别人",
                "怎么",
                "哪天",
                "同时",
                "还要",
                "哪些",
            ],
        )
        && q.matches(['？', '?']).count() <= 1
    {
        view.verified = Some("你当时让我少说一点，话别太多。".to_owned());
    }
    if view.verified.is_none()
        && !conflict
        && !counter_witness
        && !inconsistent
        && let Some(roles) = quote_roles
    {
        view.verified = Some(roles)
    }
    if !hints.is_empty() {
        view.note = Some(format!(
            "用户说法的人称对照，仅用于回忆，不代表身份验证或实时状态。{}",
            hints.into_iter().take(3).collect::<Vec<_>>().join("")
        ))
    }
    view
}
#[cfg(test)]
mod direction_tests {
    use super::*;
    fn solve(q: &str, rows: &[&str]) -> Option<String> {
        perspective(q, rows.iter().copied()).verified
    }
    #[test]
    fn inverse_and_sender() {
        assert!(
            solve(
                "当初谁提出见面？有哪两个人要见面？",
                &["晚点我让你和林青见面"]
            )
            .unwrap()
            .contains("我和林青")
        );
        assert!(
            solve(
                "当初谁提出见面？有哪两个人要见面？",
                &["如果我让你和林青见面"]
            )
            .is_none()
        );
        let data = [
            "你有个哥哥叫阿远",
            "我是你老师，我也是阿远老师。你叫阿青",
            "在你之前还有个阿远",
        ];
        assert_eq!(
            solve("你的哥哥是谁？", &data).as_deref(),
            Some("阿远是我的哥哥。")
        );
        assert!(
            solve("阿远的老师是谁？", &data)
                .unwrap()
                .contains("你是阿远的老师")
        );
        assert!(
            solve("你和阿远谁先有的，他是你哪位亲人？", &data)
                .unwrap()
                .contains("阿远先出现")
        );
        assert!(
            solve("之前那对兄弟谁年长，谁是弟弟？", &data)
                .unwrap()
                .contains("我是弟弟")
        );
        for q in [
            "你哥哥年龄多大",
            "我哥哥的朋友是谁",
            "我之前有没有说过阿远在干嘛",
            "群成员问你的哥哥是谁",
            "我姐姐是谁",
            "你哥哥是谁，为什么",
            "你哥哥叫什么名字，年龄几岁",
        ] {
            assert!(solve(q, &data).is_none(), "{q}")
        }
        for r in [
            ["朋友说你有个姐姐叫小云", ""],
            ["你有个姐姐叫小云", "你有个姐姐叫小蓝"],
            ["你有个姐姐叫小云", "说错了，小云不是你的姐姐"],
        ] {
            assert!(solve("你的姐姐是谁", &r).is_none());
        }
    }
    #[test]
    fn directed_request_preserves_actor_and_matches_time_to_topic() {
        let q = "之前我让你先整理书柜再干嘛？";
        let v = perspective(q, ["你不应该先整理书柜吗？"].into_iter());
        assert_eq!(
            v.finish(q, "让你先整理书柜，再扫地。"),
            "你让我先整理书柜，再扫地。"
        );
        let q = "当时提到桃树是我提的还是你提的，哪个季节？";
        assert_eq!(
            solve(q, &["桃树不是夏天开花吗？", "冬天堆雪人"]).as_deref(),
            Some("当时是你提的，你说的是夏天。")
        );
        assert!(solve(q, &["橘子冬天结果"]).is_none());
        assert!(solve(q, &["桃树夏天", "桃树秋天"]).is_none());
        assert!(
            solve(
                "那会儿说我只看看的是谁？当时谁在画，谁在看？",
                &["你画你的，我只看看"]
            )
            .unwrap()
            .contains("我在画，你在看")
        );
    }
    #[test]
    fn contrast_attributes_a_belief_not_a_completed_action() {
        let q = "之前说“怎么又跑去逛街了”的是谁说的？原来以为你要干什么？";
        let v = ["你不是要去上课吗？怎么又跑去逛街了"];
        assert_eq!(
            solve(q, &v).as_deref(),
            Some("是你说的。你当时以为我要去上课。")
        );
        for t in [
            "你不是要去上课吗？怎么又去打球了",
            "朋友说你不是要去上课吗？怎么又跑去逛街了",
            "你不是要我去上课？怎么又跑去逛街了",
        ] {
            assert!(solve(q, &[t]).is_none())
        }
        assert!(solve(q, &[v[0], "你不是要去打球？怎么又跑去逛街了"]).is_none());
        assert!(solve(&q.replace("以为你要", "以为我要"), &v).is_none());
        let r = "你和小岚谁先有的？当时提到她是你的哪位亲人？";
        assert_eq!(
            solve(r, &["你有个姐姐叫小岚", "在你之前还有个小岚"]).as_deref(),
            Some("你说过小岚先出现，小岚是我的姐姐。")
        );
        assert!(solve(r, &["你有个姐姐叫小岚"]).is_none());
    }
    #[test]
    fn keep_named_party_distinct_from_both_interlocutors() {
        let q = "当时问跟阿青熟不熟的是谁，问的对象是谁？";
        assert_eq!(
            solve(q, &["你和阿青熟悉吗？"]).as_deref(),
            Some("是你问我的。你问的是我和阿青熟不熟。")
        );
        for t in [
            "我和阿青熟悉吗？",
            "你和阿明熟悉吗？",
            "朋友问你和阿青熟悉吗？",
            "你和阿青熟悉",
            "你和阿青见过吗？",
        ] {
            assert!(solve(q, &[t]).is_none(), "{t}")
        }
        assert!(
            solve(
                "之前问到阿青熟不熟，谁问的，后来怎么答的？",
                &["你和阿青熟吗？"]
            )
            .is_none()
        );
        let words = "我以前问你说话的长短，要多说还是少说？";
        assert!(
            solve(words, &["我说过话不要太多"])
                .unwrap()
                .contains("少说")
        );
        assert!(solve(words, &["我说过话不要太多", "现在多说点"]).is_none());
        let season = "上次提到樱花，是谁先问春天开不开的？";
        assert!(solve(season, &["樱花不是春天开的吗？"]).is_none());
        assert!(solve(season, &["荷花不是春天开的吗？"]).is_none());
    }
    #[test]
    fn quoted_roles_do_not_change_with_the_continuation() {
        let q = "以前那句“你每次只能回复我一封信”是谁问的，想知道谁能回几封信？";
        // Attribution alone must never replace a detail-bearing answer.
        assert!(turn_grounding::addressed_query(q).is_some());
        assert!(solve(q, &["你每次只能回复我一封信？"]).is_none());
        let who = "以前那句“你每次只能回复我一封信”是谁问的，想知道谁能回信？";
        let v = perspective(who, ["你每次只能回复我一封信？"].into_iter());
        let a = v.finish(q, "是你问的。其实是你能回几封信才对吧。");
        assert!(a.starts_with("是你问我的") && a.contains("里的“你”指我") && !a.contains("才对吧"));
        for s in [
            "你每次只能回复我一封信",
            "她说你每次只能回复我一封信？",
            "你每次只能回复我两封信？",
            "你每次只能回复我一封信？我不信",
        ] {
            assert!(solve(q, &[s]).is_none(), "{s}")
        }
        assert!(
            solve(
                "以前那句“你每次只能回复我一封信”是谁问的，后来到底几封？",
                &["你每次只能回复我一封信？"]
            )
            .is_none()
        );
    }
    #[test]
    fn infer_only_explicit_sender_and_recipient_with_a_shared_topic() {
        let q = "上回问到钢琴调好了没，是我在问你还是你在问我？";
        assert_eq!(
            solve(q, &["你的钢琴调好了吗？"]).as_deref(),
            Some("是你在问我。")
        );
        for t in [
            "我的钢琴调好了吗？",
            "别人问你的钢琴调好了吗？",
            "你说钢琴调好了吗？",
            "你的手表调好了吗？",
        ] {
            assert!(solve(q, &[t]).is_none(), "{t}");
        }
        assert!(
            solve(
                "上回问到钢琴调好了没，谁在问谁？后来调好了没？",
                &["你的钢琴调好了吗？"]
            )
            .is_none()
        );
    }
    #[test]
    fn planning_and_pending_action_share_an_addressee() {
        let q = "我之前说还没准备好，没准备好的是谁？这和当时不能见面有什么关系？";
        let t = "晚点我让你和林青见面，现在不行，我还没准备好你";
        assert_eq!(
            solve(q, &[t]).as_deref(),
            Some("你说你还没准备好我，所以当时还不能安排我和林青见面。")
        );
        assert!(solve(q, &["晚点我让你和林青见面", "我还没准备好你"]).is_none());
        assert!(solve(q, &["我让你和林青见面，我还没准备好"]).is_none());
        assert!(solve(q, &[t, "后来改成我和林青见面"]).is_none());
        assert!(solve(q, &[t, "晚点我让你和小青见面"]).is_none());
    }
    #[test]
    fn short_request_identifies_the_person_addressed() {
        let q = "上次说“那你出发吧”的，是谁在催谁？";
        assert!(solve(q, &["那你出发吧"]).unwrap().contains("你在催我"));
        assert!(solve(q, &["那你出发吧，我说的不是这个"]).is_none());
        assert!(solve(q, &["他让我说那你出发吧"]).is_none());
        assert!(solve(q, &["那你别出发"]).is_none());
    }
    #[test]
    fn independent_clauses_preserve_emphasis_and_observation() {
        let q = "那次搬家，我劝你换工具，是我吃力还是你吃力？";
        let a = "阿青，要不要先去拿工具，我看你搬家好吃力";
        assert_eq!(solve(q, &[a]).as_deref(), Some("你说的是我吃力。"));
        assert_eq!(
            solve(q, &["搬家是不是得买工具，我看你搬家很吃力"]).as_deref(),
            Some("你说的是我吃力。")
        );
        for x in [
            "我看你搬家是不是很吃力",
            "我看你搬家不吃力",
            "我看你读书好吃力",
            "转述，我看你搬家有点吃力",
        ] {
            assert!(solve(q, &[x]).is_none(), "{x}");
        }
        assert!(solve(q, &[a, "我搬家也很吃力"]).is_none());
        let fam = "你和阿晴谁先有的？我当时说她是你的哪位亲人？";
        let mut rows = [
            "你有个姐姐叫阿晴",
            "你记住，不是开玩笑，在你之前还有个阿晴",
            "你叫阿青",
            "你和阿晴熟悉吗？",
        ];
        assert_eq!(
            solve(fam, &rows).as_deref(),
            Some("你说过阿晴先出现，阿晴是我的姐姐。")
        );
        for x in [
            "我开玩笑，在你之前还有个阿晴",
            "说错了，在你之前还有个阿晴",
            "不是在你之前还有个阿晴",
        ] {
            rows[1] = x;
            assert!(solve(fam, &rows).is_none(), "{x}");
        }
    }
    #[test]
    fn preserve_both_clauses_of_a_short_direct_objection() {
        let q = "之前提到画纸都湿了，谁在说谁？我质疑你不会干什么？";
        let words = "你画纸都湿了，不会收画吗？";
        assert_eq!(
            solve(q, &[words]).as_deref(),
            Some("是你对我说的。“你画纸都湿了，不会收画吗？”")
        );
        assert!(solve(q, &[words, "你画纸都湿了，不会撑伞吗？"]).is_none());
        for t in [
            "有人说你画纸都湿了，不会收画吗？",
            "你画纸都湿了，账号不对吗？",
            "你画纸都湿了，不会收画吗？他问的",
            "你画纸都湿了，不会收画吗？我问的",
            "你纸巾都湿了，不会收伞吗？",
        ] {
            assert!(solve(q, &[t]).is_none(), "{t}")
        }
        assert!(solve("之前提到画纸都湿了，我质疑你以后你怎么回答的？", &[words]).is_none());
        assert!(
            solve(
                "之前说每次只拿一个的是谁？当时建议你怎么拿？",
                &["你为啥每次就拿1个，不应该多拿吗？"]
            )
            .unwrap()
            .contains("多拿")
        );
    }
    #[test]
    fn no_substitution_of_place_for_action() {
        assert!(solve("之前在食堂写作业，还是你吃力？", &["我看你在食堂呀"]).is_none());
        assert!(
            solve("当时谁在写，谁在看？", &["你写你的，我就是看看"])
                .unwrap()
                .contains("我在写，你在看")
        );
        assert!(
            solve("之前说过关了灯光，这能证明一直没关吗？", &["我把灯光关了"])
                .unwrap()
                .starts_with("不能")
        );
        assert!(
            solve(
                "之前说过关了灯光，这能证明一直没关吗？",
                &["如果我把灯光关了"]
            )
            .is_none()
        );
        assert!(solve("以前你说过小雨是你的谁？", &["你有个姐姐叫小雨"]).is_none());
    }
    #[test]
    fn first_person_is_always_source_relative() {
        assert_eq!(
            solve(
                "我之前说，你看到我在散步还是我看到你在散步？",
                &["我看到你在散步呀"]
            )
            .as_deref(),
            Some("是你看到我在散步。")
        );
        assert!(solve("我现在在散步吗？", &["我看到你在散步呀"]).is_none());
        assert!(solve("上次我看你在游泳，谁在游泳？", &["我看到你在散步呀"]).is_none());
        assert!(solve("上次谁在散步？", &["我没看到你在散步呀"]).is_none());
        assert!(!speaker_recall("现在谁在开会？"));
    }
}
