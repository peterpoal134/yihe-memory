//! Per-installation, owner-only conversation evidence. Never authorizes a tool or edits an original.
//! Only the ordinary owner settings editor may accept a standing agreement.
use super::*;
use std::collections::VecDeque;
#[path = "conversation_lookup.rs"]
mod conversation_lookup;
#[path = "episode_order.rs"]
pub(crate) mod timeline;
pub(crate) use conversation_lookup::{Precision, echo, user_history};
const PREFIX: &str = "owner-card.";
const MAX_AGE: u64 = 600_000;
pub(crate) fn reserved(k: &str) -> bool {
    k.starts_with(PREFIX)
}
// Render empty controls only. Displaying the page neither seeds settings nor creates a profile.
pub(crate) fn editor(rows: &[crate::settings_store::SettingRecord]) -> String {
    let mut choices = String::new();
    for suffix in ["address", "role", "previous", "alias", "style", "bond"] {
        let k = format!("{PREFIX}{suffix}");
        if !rows.iter().any(|r| r.edit.key == k) {
            choices.push_str(&format!(
                r#"<option value="{k}">{}</option>"#,
                label(&k).unwrap_or(suffix)
            ));
        }
    }
    let id = nanos();
    format!(
        r#"<section><h2>本人称呼与人物关系</h2><p>首次使用可以全部留空。只有你保存的约定会在本机模型的本人聊天和已绑定的本人 QQ 私聊中生效。<a href="/persona">QQ 角色设置</a>单独管理助手的名字和语气。</p>
<form method="post" action="/settings">{}<input type="hidden" name="kind" value="agreement"><input type="hidden" name="revision" value="">
<label>新增约定 <select name="key">{choices}<option value="owner-card.relation.{id}">人物关系</option></select></label>
<label>内容 <input name="value" required maxlength="384" autocomplete="off"></label><button>保存约定</button></form>
<p>称呼和身份分开填写。人物关系请按「姓名｜关系」填写，关系从助手的角度描述。姓名、称呼、身份和关系各限 18 个字，支持汉字、字母、数字和间隔号。相处约定和表达偏好限一行，最多 384 字节。请勿填入账号或密钥。</p>
<p>已添加的项目可在下方修改或停用，保留历史版本。历史称呼仅在明确问及时使用。聊天里的猜测不会自动写成固定约定。</p></section>"#,
        hidden_scope(OWNER_CHAT_SCOPE)
    )
}
pub(crate) fn validate(scope: &str, k: &str, v: &str) -> Result<(), String> {
    let Some(key) = k.strip_prefix(PREFIX) else {
        return Ok(());
    };
    if scope != OWNER_CHAT_SCOPE {
        return Err("该约定只能保存在本人私聊中".into());
    }
    let ok = match key {
        "address" | "previous" | "alias" | "role" => name(v),
        "style" | "bond" => !v.is_empty() && v.len() <= 384 && !v.chars().any(char::is_control),
        _ if key.strip_prefix("relation.").is_some_and(|x| !x.is_empty()) => v
            .split_once(['|', '｜'])
            .is_some_and(|(n, r)| name(n.trim()) && name(r.trim())),
        _ => false,
    };
    if ok {
        Ok(())
    } else {
        Err("请检查约定类型和长度，人物关系请按「姓名｜关系」填写".into())
    }
}
pub(crate) fn label(k: &str) -> Option<&'static str> {
    match k.strip_prefix(PREFIX)? {
        "address" => Some("日常称呼"),
        "role" => Some("本人是助手的什么人"),
        "previous" => Some("以前的称呼"),
        "alias" => Some("助手曾用名"),
        "style" => Some("表达偏好"),
        "bond" => Some("相处约定"),
        s if s.starts_with("relation.") => Some("已确认的人物关系"),
        _ => None,
    }
}
fn any(s: &str, words: &[&str]) -> bool {
    words.iter().any(|w| s.contains(w))
}
fn clean(s: &str) -> &str {
    s.trim()
        .trim_end_matches([
            '?', '？', '。', '！', '!', '呀', '啊', '呢', '吧', '嘛', '~', '～', '，', ',',
        ])
        .trim()
}
fn name(s: &str) -> bool {
    (1..=18).contains(&s.chars().count())
        && s.chars().all(|c| c.is_alphanumeric() || c == '·')
        && !s.contains("http")
        && !s.chars().all(|c| c.is_numeric())
}
fn old(s: &str) -> bool {
    any(
        s,
        &[
            "原先", "最早", "以前", "从前", "最初", "当初", "曾经", "之前", "旧称", "曾用", "原来",
            "过去",
        ],
    )
}
fn group(s: &str) -> bool {
    any(
        s,
        &[
            "群聊",
            "群里",
            "群内",
            "群中",
            "群友",
            "群消息",
            "群的",
            "那个群",
            "QQ群",
        ],
    )
}
fn other_scope(s: &str) -> bool {
    any(
        s,
        &[
            "私聊",
            "单聊",
            "咱俩私下",
            "DSH",
            "dsh",
            "单独",
            "换个话题",
            "不说群",
            "不聊群",
        ],
    )
}
fn ask_when(s: &str) -> bool {
    any(
        s,
        &[
            "啥时候",
            "什么时候",
            "哪天",
            "哪一天",
            "几月",
            "哪年",
            "日期",
            "几点",
            "哪一回",
            "哪一次",
            "几号",
            "时间",
            "哪会儿",
            "多久以前",
        ],
    )
}
fn ask_proof(s: &str) -> bool {
    let t = s.trim_start_matches(['那', '你', '又', '还', '是', '在', '不', '真']);
    matches!(
        t,
        "确定"
            | "确定吗"
            | "确认一下"
            | "有证据吗"
            | "有依据吗"
            | "真的"
            | "的吗"
            | "编造"
            | "编的"
            | "编的吧"
            | "瞎编"
            | "瞎说"
            | "胡说"
            | "胡编"
            | "编了"
            | "乱编"
            | "编造的"
            | "有原话吗"
            | "原话"
            | "原话是什么"
            | "有出处吗"
            | "从哪看到的"
            | "在哪说的"
            | "哪个窗口"
            | "哪里说的"
            | "我说过吗"
            | "我说过这个吗"
            | "我说的"
            | "有记录吗"
            | "我怎么不记得"
            | "我没说过"
            | "编故事"
            | "编造吗"
            | "瞎编的"
            | "哪来的"
            | "骗我"
            | "哪里看到的"
            | "有证据"
            | "编出来的"
            | "是我说的吗"
            | "我说的吗"
            | "我什么时候说的"
    )
}
fn follow_when(s: &str) -> bool {
    if !ask_when(s) || s.chars().count() > 26 {
        return false;
    }
    let mut r = s.to_owned();
    for w in [
        "我俩",
        "咱们",
        "刚才",
        "提起",
        "说过",
        "讲过",
        "提过",
        "记得",
        "说的",
        "说了",
        "提的",
        "讲的",
        "哪一次",
        "什么时候",
        "啥时候",
        "哪天",
        "哪一天",
        "几月",
        "哪年",
        "日期",
        "几点",
        "哪一回",
        "几号",
        "时间",
        "哪会儿",
        "多久以前",
        "这个",
        "那个",
        "这些",
        "那些",
        "这段",
        "那段",
        "这事",
        "那事",
        "上面",
        "具体",
        "的话",
        "那句话",
        "这句话",
        "那句",
        "这句",
        "有没有",
        "哪儿",
        "当时",
        "到底",
        "来着",
        "哪里",
        "哪个平台",
        "哪个群",
        "怎么",
        "之前",
        "说",
        "的",
        "是",
        "我",
        "了",
        "你",
        "在",
        "和",
        "跟",
        "啊",
        "那",
        "还",
        "个",
        "呢",
        "吗",
        "来",
        "，",
        ",",
        " ",
    ] {
        r = r.replace(w, "");
    }
    r.is_empty()
}
fn broad(s: &str) -> bool {
    let Some((_, tail)) = ["说过", "聊过", "讲过", "提过", "聊了", "说了", "讲了"]
        .iter()
        .find_map(|x| s.split_once(x))
    else {
        return false;
    };
    !other_scope(s)
        && s.chars().count() <= 21
        && matches!(
            tail,
            "啥" | "些什么"
                | "点什么"
                | "什么"
                | "哪些"
                | "什么啊"
                | "什么话"
                | "些啥"
                | "什么内容"
                | "些什么话"
                | "啥话"
                | "什么事"
                | "哪些事"
        )
}
fn status(s: &str) -> bool {
    group(s)
        && !other_scope(s)
        && s.chars().count() < 30
        && any(
            s,
            &[
                "记忆",
                "记录",
                "存过",
                "还在吗",
                "能查到吗",
                "保存了",
                "还留着",
                "存下来",
                "能看到吗",
            ],
        )
        && !any(
            s,
            &[
                "谁",
                "什么人",
                "谁的",
                "帮我",
                "整理",
                "总结",
                "导出",
                "删除",
                "那句话",
                "他说",
                "她说",
            ],
        )
}
fn person(s: &str) -> Option<&str> {
    let mut n = clean(s);
    for pre in [
        "那",
        "你知道",
        "你记得",
        "你还记得",
        "还记得",
        "还知道",
        "请问",
        "你认识",
    ] {
        n = n.strip_prefix(pre).unwrap_or(n);
    }
    let n = n.trim_end_matches(['吗', '么']);
    let x = n
        .strip_suffix("是谁")
        .or_else(|| n.strip_suffix("是哪位"))
        .or_else(|| n.strip_suffix("和你什么关系"))
        .or_else(|| n.strip_suffix("跟你什么关系"))?;
    (name(x)
        && x.chars().count() <= 9
        && !any(
            x,
            &[
                "最早", "叫", "让", "说", "问", "喊", "过", "吃", "看到", "提到", "我", "你", "他",
                "她", "群", "哪", "谁", "的", "现在", "刚才", "以前", "那个", "最近", "今天",
            ],
        ))
    .then_some(x)
}
#[derive(Default, Clone, PartialEq, Eq)]
pub(crate) struct Cards {
    current: String,
    role: String,
    previous: String,
    alias: String,
    bond: String,
    style: String,
    people: BTreeMap<String, String>,
    conflicts: HashSet<String>,
}
impl Cards {
    pub(crate) fn dialogue_address(&self) -> &str {
        &self.current
    }
    pub(crate) fn load(a: &Admin) -> Result<Self, &'static str> {
        let mut c = Self::default();
        let mut ambiguous = HashSet::new();
        for r in a.settings.settings(OWNER_CHAT_SCOPE).map_err(|_| "store")? {
            if r.edit.provenance.kind != ProvenanceKind::User {
                continue;
            }
            let Some(v) = r.edit.value.as_deref().map(str::trim) else {
                continue;
            };
            if !reserved(&r.edit.key) || validate(OWNER_CHAT_SCOPE, &r.edit.key, v).is_err() {
                continue;
            }
            match r.edit.key.strip_prefix(PREFIX) {
                Some("address") => c.current = v.into(),
                Some("role") => c.role = v.into(),
                Some("previous") => c.previous = v.into(),
                Some("alias") => c.alias = v.into(),
                Some("bond") => c.bond = v.into(),
                Some("style") => c.style = v.into(),
                Some(k) if k.starts_with("relation.") => {
                    if let Some((n, rel)) = v.split_once(['|', '｜']) {
                        let (n, rel) = (n.trim(), rel.trim());
                        if name(n)
                            && name(rel)
                            && c.people
                                .insert(n.into(), rel.into())
                                .is_some_and(|s| s != rel)
                        {
                            ambiguous.insert(n.to_string());
                        }
                    }
                }
                _ => {}
            }
        }
        for n in &ambiguous {
            c.people.remove(n);
        }
        c.conflicts = ambiguous;
        Ok(c)
    }
    fn related(&self, s: &str) -> Option<(&str, &str)> {
        let mut matches = self
            .people
            .iter()
            .filter(|(n, r)| s.contains(n.as_str()) || s.contains(r.as_str()));
        let (n, r) = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        Some((n, r))
    }
    fn answer(&self, s: &str) -> Option<String> {
        if group(s)
            || other_scope(s)
            || s.chars().count() > 26
            || any(
                s,
                &[
                    "假如",
                    "如果",
                    "假设",
                    "为什么",
                    "说过",
                    "原话",
                    "何时",
                    "什么时候",
                    "啥时候",
                    "不是",
                    "不要",
                    "别叫",
                    "我让",
                    "翻译",
                    "改叫",
                    "换成",
                    "帮我",
                ],
            )
        {
            return None;
        }
        let mut a = s;
        for p in ["那", "你知道", "你还记得", "还记得", "你记得", "请问"] {
            a = a.strip_prefix(p).unwrap_or(a)
        }
        let a = a.trim_end_matches('吗');
        let mut t = a.to_owned();
        for w in [
            "平时",
            "通常",
            "一般",
            "一直",
            "现在",
            "最早",
            "从前",
            "最初",
            "当初",
            "曾经",
            "之前",
            "以前",
            "原来",
            "过去",
            "原先",
            "怎么个",
            "都是",
            "都",
            "是怎么",
        ] {
            t = t.replace(w, if w == "是怎么" { "怎么" } else { "" })
        }
        if matches!(
            t.as_str(),
            "怎么称呼我"
                | "怎么叫我"
                | "叫我什么"
                | "你叫我什么"
                | "你叫我啥"
                | "你怎么叫我"
                | "你怎么称呼我"
                | "你喊我什么"
                | "你喊我啥"
                | "你怎么喊我"
                | "你管我叫什么"
                | "你管我叫啥"
                | "你对我的称呼是什么"
                | "我的旧称呼是什么"
                | "你称呼我什么"
        ) {
            if old(a) && self.previous.is_empty() {
                return Some("我没有确认过以前的称呼，不能拿现在的叫法倒推。".into());
            }
            if old(a) && !self.previous.is_empty() {
                return Some(if self.current.is_empty() {
                    format!("以前我叫你“{}”。", self.previous)
                } else {
                    format!(
                        "以前我叫你“{}”，现在叫你“{}”。",
                        self.previous, self.current
                    )
                });
            }
            if !self.current.is_empty() {
                return Some(format!("我平时叫你“{}”。", self.current));
            }
        }
        let identity = matches!(
            a,
            "我是谁" | "我是谁来着" | "我是你的谁" | "我是你什么人" | "我是你什么"
        ) || pair_question(a);
        if identity {
            if !self.role.is_empty() {
                return Some(format!("你是我的{}。", self.role));
            }
            if !self.current.is_empty() {
                return Some(if matches!(a, "我是谁" | "我是谁来着") {
                    format!("你让我称呼你为“{}”。", self.current)
                } else {
                    "我只确认了称呼，还不能据此判断我们的关系。".into()
                });
            }
        }
        if let Some(n) = person(a)
            && self.conflicts.contains(n)
        {
            return Some(format!("关于{n}有不同的关系约定，需要你确认哪条有效。"));
        }
        if old(a)
            && !self.alias.is_empty()
            && matches!(
                t.as_str(),
                "你叫什么"
                    | "你叫啥"
                    | "你叫什么名字"
                    | "你叫啥名字"
                    | "你的名字是什么"
                    | "你的曾用名是什么"
            )
        {
            return Some(format!("我以前叫{}。", self.alias));
        }
        if !self.alias.is_empty()
            && !self.people.contains_key(&self.alias)
            && person(a) == Some(self.alias.as_str())
        {
            return Some(format!("{}是我以前的名字。", self.alias));
        }
        if let Some((n, r)) = self.related(a) {
            if person(a) == Some(n) || a == format!("{n}是你什么人") || pair_with(a, n) {
                return Some(format!("{n}是我的{r}。"));
            }
            if [
                format!("你叫{n}什么"),
                format!("你管{n}叫什么"),
                format!("你喊{n}什么"),
                format!("你怎么称呼{n}"),
                format!("你叫{n}啥"),
                format!("你怎么叫{n}"),
                format!("你怎么喊{n}"),
            ]
            .contains(&a.to_string())
            {
                return Some(format!("{n}是我的{r}，还没有另外约定称呼。"));
            }
            if [
                format!("你{r}是谁"),
                format!("你的{r}是谁"),
                format!("你{r}叫什么"),
                format!("你的{r}叫什么名字"),
                format!("你{r}叫啥"),
            ]
            .contains(&a.to_string())
            {
                return Some(format!("我的{r}叫{n}。"));
            }
        }
        None
    }
    pub(crate) fn context(&self, q: &str) -> Vec<String> {
        let mut out = vec![];
        if group(q) && !other_scope(q) {
            return out;
        }
        if !self.current.is_empty() {
            out.push(format!("日常称呼对方为{}，不必每句都叫。", self.current))
        }
        if !self.role.is_empty()
            && !group(q)
            && (pair_question(clean(q))
                || any(
                    q,
                    &["你和我", "我俩", "我们", "咱俩", "我的身份", "我们的关系"],
                ))
        {
            out.push(format!("对方是助手的{}。", self.role))
        }
        if !self.style.is_empty() {
            out.push(self.style.clone())
        }
        if any(
            q,
            &[
                "你和我",
                "我俩",
                "咱俩",
                "我们",
                "重要",
                "关系",
                "陪伴",
                "长大",
                "怎么认识",
                "以前的你",
            ],
        ) && !self.bond.is_empty()
        {
            out.push(self.bond.clone())
        }
        if old(q) && any(q, &["称呼", "叫我", "喊我"]) && !self.previous.is_empty() {
            out.push(format!("曾经称呼对方为{}。", self.previous))
        }
        if !self.alias.is_empty()
            && (q.contains(&self.alias) || old(q) && any(q, &["你叫", "名字", "曾用名"]))
        {
            out.push(format!("助手曾用名为{}。", self.alias))
        }
        if !group(q)
            && let Some((n, r)) = self.related(q)
        {
            out.push(format!("{}是助手的{}。", n, r))
        }
        out
    }
}

// Bind to the archived question and the exact visible assistant turn, not
// just to a sender's latest search. No new persistent copy of a reply.
#[derive(Default)]
pub(crate) struct Ledger {
    proofs: VecDeque<Proof>,
}
struct Proof {
    question: String,
    answer: String,
    refs: Vec<String>,
    kind: &'static str,
}
pub(crate) struct Direct {
    pub text: String,
    pub mode: &'static str,
    ids: Vec<String>,
}
fn direct(mode: &'static str, text: impl Into<String>) -> Direct {
    Direct {
        text: text.into(),
        mode,
        ids: vec![],
    }
}
fn match_span(source: &str, answer: &str) -> Option<String> {
    // Match the displayed assertion back to contiguous, literal user text.
    // Loose similarity and previous assistant messages cannot establish a date.
    let source = source.trim().trim_matches(['。', '！', '？', '?', '!']);
    if source.chars().count() < 4 || source.len() > 2048 || source.contains(['\n', '\r']) {
        return None;
    }
    if source.chars().count() <= 48 && answer.contains(source) {
        return Some(source.chars().take(48).collect());
    }
    let mut best = None;
    for part in answer.split([
        '“', '”', '"', '「', '」', '‘', '’', '。', '，', '！', '？', '\n', '、',
    ]) {
        let mut s = part.trim();
        for pre in [
            "你之前说过",
            "你曾经说过",
            "你当时说",
            "你说过",
            "你提过",
            "你说",
            "是",
            "我记得",
            "还提过",
        ] {
            if let Some(v) = s.strip_prefix(pre) {
                s = v.trim();
                break;
            }
        }
        if (4..=64).contains(&s.chars().count())
            && source.contains(s)
            && best.is_none_or(|b: &str| b.len() < s.len())
        {
            best = Some(s)
        }
    }
    // Preserve the full wording for a conditional, correction or a unit.
    // Normalization is only used to locate a literal passage; never quote
    // a paraphrase, and never treat a number alone as proof.
    let short = source.chars().count() <= 48 && !source.contains(['\n', '\r']);
    if source.bytes().any(|c| c.is_ascii_digit()) && answer.bytes().any(|c| c.is_ascii_digit()) {
        fn units(t: &str) -> Vec<(String, String)> {
            let t = t.to_ascii_lowercase().replace(' ', "");
            let mut out = vec![];
            let mut i = 0;
            while i < t.len() {
                let c = t[i..].chars().next().unwrap();
                if !c.is_ascii_digit() {
                    i += c.len_utf8();
                    continue;
                }
                let start = i;
                while i < t.len() && t.as_bytes()[i].is_ascii_digit() {
                    i += 1
                }
                if start != 0
                    && t[..start].ends_with(|ch: char| ch.is_ascii_alphanumeric() || ch == '.')
                {
                    continue;
                }
                if let Some(unit) = [
                    "万token", "wtoken", "轮", "小时", "分钟", "天", "次", "个字", "块钱", "个月",
                    "份",
                ]
                .iter()
                .find(|u| t[i..].starts_with(**u))
                {
                    out.push((t[start..i].into(), unit.replace("wtoken", "万token")));
                }
            }
            out
        }
        let x = units(source);
        let y = units(answer);
        if short
            && x.len() == 1
            && y.len() == 1
            && x == y
            && !source.contains("不是")
            && (answer.trim_matches(['。', '！', '？', ' ']).chars().count() <= 12
                || best.is_some())
        {
            return Some(source.to_owned());
        }
    }
    if best.is_some() {
        if any(
            source,
            &[
                "不是",
                "并非",
                "没有",
                "不再",
                "如果",
                "假设",
                "假如",
                "假定",
                "改口",
                "更正",
                "修改为",
                "改成",
            ],
        ) {
            return short.then(|| source.to_string());
        }
        return best.map(str::to_owned);
    }
    if short {
        let lower = answer.to_ascii_lowercase();
        let phrase = source.to_ascii_lowercase();
        for part in phrase.split(['、', '，', '。', '；', '！', '？', ',', '!', '?']) {
            if part.chars().count() >= 7 && lower.contains(part) {
                return Some(source.into());
            }
        }
    }
    None
}
fn pair_with(q: &str, n: &str) -> bool {
    let Some(prefix) = q.strip_suffix("什么关系") else {
        return false;
    };
    let stem = prefix
        .trim_end_matches('是')
        .trim_end_matches("之间")
        .trim_end_matches("到底");
    ["和", "与", "跟"]
        .iter()
        .any(|j| stem == format!("你{j}{n}") || stem == format!("{n}{j}你"))
}
fn pair_question(q: &str) -> bool {
    pair_with(q, "我")
        || ["咱俩", "我们俩", "我们", "咱们", "我俩", "咱两", "咱们俩"]
            .iter()
            .any(|w| {
                q.strip_prefix(w).is_some_and(|v| {
                    matches!(
                        v,
                        "什么关系" | "是什么关系" | "之间是什么关系" | "之间什么关系"
                    )
                })
            })
}
fn declaration(raw: &str) -> Option<(&str, String)> {
    if raw.contains(['?', '？']) || raw.chars().count() > 28 {
        return None;
    }
    let user = clean(raw);
    let (n, _) = user.split_once("是你")?;
    if n.chars().count() > 8
        || !name(n)
        || any(
            n,
            &[
                "她", "他", "我", "你", "哪", "这", "那", "没", "不是", "别", "不", "谁", "可",
                "还是", "该", "如果", "说", "猜", "以为", "真", "但", "好像", "肯定", "应该", "也",
                "都", "才", "听", "多半", "大概", "也许", "可能", "据", "或", "想", "假", "让",
                "要", "会", "像", "就", "明明", "看", "果然", "以前", "现在",
            ],
        )
    {
        return None;
    }
    Some((n, role_statement(raw, n)?))
}
fn role_statement(text: &str, n: &str) -> Option<String> {
    // Third party assertions, guesses, conditional statements and quoted speech
    // never create a standing relationship. Only exact owner assertions count.
    if text.contains(['?', '？']) {
        return None;
    }
    let t = clean(text);
    if any(
        t,
        &[
            "可能",
            "假设",
            "如果",
            "记得",
            "不是",
            "据说",
            "吗",
            "谁",
            "听说",
            "？",
            "?",
            "“",
            "”",
            "「",
            "」",
            "叫我",
            "好像",
            "比如",
            "朋友说",
        ],
    ) {
        return None;
    }
    for w in [
        "姐姐", "哥哥", "弟弟", "妹妹", "朋友", "同学", "同事", "老师", "学生", "队友", "搭档",
        "表姐", "表妹", "堂妹", "堂姐",
    ] {
        if [
            format!("{n}是你的{w}"),
            format!("{n}是你{w}"),
            format!("你有个{w}叫{n}"),
            format!("你有一个{w}叫{n}"),
            format!("你{w}叫{n}"),
            format!("你的{w}是{n}"),
            format!("你{w}是{n}"),
            format!("你的{w}叫{n}"),
        ]
        .iter()
        .any(|x| x == t)
        {
            return Some(w.into());
        }
    }
    None
}
impl Admin {
    fn checked_owner(
        &self,
        id: &str,
        sender: &str,
        q: &str,
        cur: &Original,
        block: &HashSet<String>,
    ) -> Option<Original> {
        if block.contains(id)
            || !self.source_usable(OWNER_CHAT_SCOPE, id, q)
            || !self.source_usable(OWNER_CHAT_SCOPE, id, "")
        {
            return None;
        }
        let row = self.sources.get(OWNER_CHAT_SCOPE)?.get(id)?;
        if row.role != "用户"
            || row.archive_order >= cur.archive_order
            || row.recorded_at_ms / 1000 > cur.recorded_at_ms / 1000
        {
            return None;
        }
        let group = cur.derivation_group()?;
        if cur.channel != "QQ" && row.derivation_group().as_deref() != Some(&group) {
            return None;
        }
        let (_, mut clean) = continuity::same_owner(row, sender, &group)?;
        clean.text = continuity::human(&clean.text)?.to_owned();
        if any(
            &clean.text,
            &["暗号", "暗语", "口令", "别告诉", "不要记", "保密"],
        ) {
            return None;
        }
        Some(clean)
    }
    pub(crate) fn source_label(row: &Original) -> String {
        let channel = match row.channel.as_str() {
            "QQ" if row.id.starts_with("msg-legacy-") => "已迁移私聊",
            "QQ" => "QQ 私聊",
            OWNER_CHAT_CHANNEL => "本机聊天",
            _ => "本人私聊",
        };
        if row.recorded_at_ms == 0 {
            return format!("{channel}（时间未知）");
        }
        let t = display_time(row.recorded_at_ms);
        format!("{} {}", channel, t.get(..16).unwrap_or(&t))
    }
    pub(crate) fn remember_answer<'b>(
        &mut self,
        sender: &str,
        current: &str,
        q: &str,
        answer: &str,
        rows: impl Iterator<Item = &'b Original>,
    ) {
        if answer.is_empty() || answer.len() > 2370 {
            return;
        }
        let Some(cur) = self
            .sources
            .get(OWNER_CHAT_SCOPE)
            .and_then(|x| x.get(current))
        else {
            return;
        };
        let mut refs = vec![];
        let blocked = self.history_restricted_sources(OWNER_CHAT_SCOPE, q);
        let available: Vec<_> = rows
            .take(32)
            .filter(|x| x.role == "用户" && !echo(q, &x.text))
            .collect();
        // A model refusal never starts a chain of source claims.
        if conversation_lookup::abstains(answer) {
            self.push_proof(current, answer, "no_proof", vec![]);
            return;
        }
        // A full, verbatim quote outweighs partial clauses shared by
        // unrelated records. Identical full quotes remain ambiguous.
        let exact = available
            .iter()
            .any(|r| conversation_lookup::quoted_whole(answer, &r.text));
        for x in &available {
            let matched = if exact {
                conversation_lookup::quoted_whole(answer, &x.text)
            } else {
                match_span(&x.text, answer).is_some()
            };
            if refs.contains(&x.id) || !matched {
                continue;
            }
            if let Some(r) = self.checked_owner(&x.id, sender, q, cur, &blocked)
                && (if exact {
                    conversation_lookup::quoted_whole(answer, &r.text)
                } else {
                    match_span(&r.text, answer).is_some()
                })
            {
                refs.push(r.id)
            }
            if refs.len() == 5 {
                break;
            }
        }
        if refs.is_empty()
            && let Some(id) = self.short_support(sender, cur, q, answer, &available, &blocked)
        {
            refs.push(id);
        }
        let kind = if !refs.is_empty()
            || broad(clean(q))
            || any(
                q,
                &[
                    "说过",
                    "记得",
                    "记忆",
                    "讲过",
                    "聊过",
                    "上回",
                    "之前",
                    "当时",
                    "叫你",
                    "告诉过",
                    "以前",
                    "提到过",
                    "提过",
                ],
            )
            || any(answer, &["你说过", "你曾经", "你之前", "你当时", "你提过"])
        {
            "memory"
        } else {
            "other"
        };
        self.push_proof(current, answer, kind, refs)
    }
    fn push_proof(&mut self, current: &str, answer: &str, kind: &'static str, refs: Vec<String>) {
        self.proofs.proofs.retain(|p| p.question != current);
        self.proofs.proofs.push_front(Proof {
            question: current.into(),
            answer: answer.into(),
            refs,
            kind,
        });
        self.proofs.proofs.truncate(6);
    }
    pub(crate) fn finish_checked(&mut self, current: &str, item: Direct) -> String {
        let text = crate::reply_view::visible(&item.text, "");
        self.push_proof(current, &text, item.mode, item.ids);
        text
    }
    fn verify_previous(
        &self,
        q: &str,
        sender: &str,
        cur: &Original,
        prior: &Original,
        reply: &Original,
        cards: &Cards,
    ) -> Option<Direct> {
        let s = clean(q);
        let when = follow_when(s);
        if !when && !ask_proof(s) {
            return None;
        }
        let p = self
            .proofs
            .proofs
            .iter()
            .find(|p| p.question == prior.id && p.answer.trim() == reply.text.trim());
        let kind = p.map_or("", |p| p.kind);
        if kind == "other" && !when && !any(s, &["编", "胡说", "我说过"]) {
            return None;
        }
        if kind == "no_proof" && !when {
            return Some(direct("no_proof", "我手里的证据还不够，不能确认。"));
        }
        if kind == "role" {
            if cards.answer(clean(&prior.text)).as_deref() == Some(reply.text.trim()) {
                return Some(direct(
                    "setting_checked",
                    if when {
                        "这条来自你确认的角色约定，我不能据此确定你最初是哪天说的。"
                    } else {
                        "我核对的是你确认过的角色约定。聊天原话要另查。"
                    },
                ));
            }
            return Some(direct(
                "no_proof",
                "我得以现在的约定为准，刚才那句先不作数。",
            ));
        }
        if matches!(kind, "group_scope" | "group_check") {
            return Some(direct(
                "group_check",
                if when {
                    "这段群聊我没有可核对的原话，没法确定你哪天说过。"
                } else {
                    "我没核实到群里的原话。私聊里说过的事，也不能算成你在群里说的。"
                },
            ));
        }
        if p.is_none()
            && !when
            && !any(s, &["编", "胡说", "我说过", "哪来的"])
            && !any(&prior.text, &["记得", "说过", "原话", "提过", "谁"])
        {
            return None;
        }
        let mut proof = direct("checked", "");
        let mut block = self.history_restricted_sources(OWNER_CHAT_SCOPE, q);
        block.extend(self.history_restricted_sources(OWNER_CHAT_SCOPE, ""));
        if [prior, reply].iter().any(|r| {
            block.contains(&r.id)
                || !self.source_usable(OWNER_CHAT_SCOPE, &r.id, q)
                || !self.source_usable(OWNER_CHAT_SCOPE, &r.id, "")
        }) {
            return Some(direct("no_proof", "这段对话已经不能用来核对出处了。"));
        }
        let mut parts = vec![];
        if let Some(p) = p {
            for id in &p.refs {
                let Some(r) = self.checked_owner(id, sender, q, cur, &block) else {
                    continue;
                };
                let Some(span) = conversation_lookup::referenced_span(&r, &prior.text, &p.answer)
                else {
                    continue;
                };
                if span.contains(['\n', '\r']) || span.chars().count() > 96 {
                    continue;
                }
                let label = Self::source_label(&r);
                parts.push(format!("{label}，你说过“{span}”"));
                proof.ids.push(id.clone());
                if parts.len() >= 3 {
                    break;
                }
            }
        }
        if parts.is_empty() {
            return Some(direct(
                "no_proof",
                if when {
                    "我没找到能对上刚才那句话的原文，时间没法确认。"
                } else {
                    "我现在没法用原话证实刚才的说法，先收回没依据的部分。"
                },
            ));
        }
        proof.text = format!(
            "我查到的相关原话在{}。{}",
            parts.join("；"),
            if when {
                ""
            } else {
                "其余细节我先不下结论。"
            }
        );
        Some(proof)
    }
    // Use the existing index for explicit introductions outside the short
    // follow-up window. Never turn chat into an endorsed setting. Read the
    // newest matching user text, ignoring prompts and stopping at revocations.
    fn self_introduction(
        &self,
        sender: &str,
        cur: &Original,
        q: &str,
        identity: bool,
    ) -> Option<Direct> {
        let idx = self.sources.get(OWNER_CHAT_SCOPE)?;
        let terms = [
            "叫我",
            "喊我",
            "改叫",
            "称呼我",
            "我叫",
            "我是你的",
            "我是你",
            "别叫",
            "不再叫",
            "不叫",
            "不再是",
            "我的名字",
            "换个称呼",
        ];
        let mut slots = idx
            .postings
            .dialogue_slots(&terms.iter().map(|s| s.to_string()).collect());
        let end = cur.archive_order as usize;
        slots.extend(end.saturating_sub(256)..end);
        slots.sort_unstable();
        slots.dedup();
        let group = cur.derivation_group()?;
        let mut blocked = self.history_restricted_sources(OWNER_CHAT_SCOPE, q);
        blocked.extend(self.history_restricted_sources(OWNER_CHAT_SCOPE, ""));
        for i in slots.into_iter().rev().filter(|i| *i < end) {
            let id = idx.order.get(i)?;
            let Some(row) = idx.get(id) else { continue };
            if row.role != "用户"
                || row.channel != cur.channel
                || row.derivation_group().as_ref() != Some(&group)
                || row.text.contains(['?', '？'])
                || !any(&row.text, &terms)
            {
                continue;
            }
            let Some(row) = self.checked_owner(id, sender, q, cur, &blocked) else {
                continue;
            };
            let t = clean(&row.text);
            if any(
                t,
                &[
                    "吗", "哪", "假设", "如果", "应该", "可能", "猜猜", "比如", "以前", "请问",
                    "什么", "怎么", "还是", "或者", "他说", "她说",
                ],
            ) {
                continue;
            }
            let stop = any(
                t,
                &[
                    "别叫",
                    "不要叫",
                    "不再叫",
                    "不用叫",
                    "不叫",
                    "别喊",
                    "不要喊",
                    "不再是",
                    "不要再叫",
                    "换个称呼",
                    "别再叫",
                    "不再称呼",
                    "不许叫",
                ],
            );
            if stop {
                return Some(direct(
                    "no_proof",
                    "以前的说法可能已变，我还没核对到新的称呼或关系。",
                ));
            }
            let title = [
                "以后请叫我",
                "以后叫我",
                "请叫我",
                "你可以叫我",
                "以后喊我",
                "以后改叫我",
                "请称呼我",
                "我的名字是",
            ]
            .iter()
            .find_map(|p| t.strip_prefix(p));
            let explicit_role =
                identity && t.starts_with("我是你") && role_statement(t, "我").is_some();
            if explicit_role
                || (!identity || matches!(clean(q), "我是谁" | "我是谁来着"))
                    && title.is_some_and(|v| {
                        name(v)
                            && v.chars().count() <= 12
                            && !any(
                                v,
                                &[
                                    "不要",
                                    "试试",
                                    "朋友说",
                                    "明天",
                                    "一声",
                                    "看看",
                                    "不对",
                                    "改为",
                                    "一下",
                                    "这个",
                                    "你",
                                    "谁",
                                    "去做",
                                ],
                            )
                    })
            {
                let mut d = direct("memory", format!("你之前说过“{t}”。"));
                d.ids.push(id.clone());
                return Some(d);
            }
        }
        None
    }
    // A masked or ineligible intervening turn must not silently retarget a follow-up.
    fn adjacent(&self, cur: &Original, prior: &Original, reply: &Original) -> bool {
        let Some(idx) = self.sources.get(OWNER_CHAT_SCOPE) else {
            return false;
        };
        let Some(binding) = cur.derivation_group() else {
            return false;
        };
        let mut last = idx.order[..cur.archive_order as usize]
            .iter()
            .rev()
            .take(256)
            .filter_map(|id| idx.get(id))
            .filter(|r| {
                r.channel == cur.channel
                    && matches!(r.role.as_str(), "用户" | "助手")
                    && r.derivation_group().as_ref() == Some(&binding)
            });
        last.next().is_some_and(|r| r.id == reply.id)
            && last.next().is_some_and(|r| r.id == prior.id)
    }
    pub(crate) fn resolve_checked(
        &self,
        cards: &Cards,
        sender: &str,
        current: &str,
        q: &str,
        turns: &[Original],
    ) -> Option<Direct> {
        if q.chars().count() > 68 {
            return None;
        }
        let cur = self.sources.get(OWNER_CHAT_SCOPE)?.get(current)?;
        let s = clean(q);
        if let Some(answer) = self.timeline_answer(sender, cur, q) {
            return Some(answer);
        }
        if let Some(hit) = self.lookup_exchange(sender, cur, q, turns) {
            return Some(hit);
        }
        if let Some(ans) = cards.answer(s) {
            return Some(direct("role", ans));
        }
        if let Some((n, r)) = declaration(q)
            && continuity::human(q) == Some(q.trim())
        {
            if cards.conflicts.contains(n) {
                return Some(direct("conflict", "这段人物关系有不同约定，请先确认。"));
            }
            if let Some(existing) = cards.people.get(n)
                && *existing != r
            {
                return Some(direct(
                    "conflict",
                    format!(
                        "你这次说的是{r}，原来的约定写着{existing}。我先不把两种说法混在一起。"
                    ),
                ));
            }
            let mut item = direct("memory", format!("嗯，你说“{s}”，我记下这句话了。"));
            item.ids.push(current.to_string());
            return Some(item);
        }
        if status(s)
            || (group(s)
                && !other_scope(s)
                && any(
                    s,
                    &[
                        "我在群",
                        "我说过",
                        "聊过",
                        "谁说",
                        "原话",
                        "哪天说",
                        "记得",
                        "说了什么",
                    ],
                ))
        {
            return Some(direct(
                "group_scope",
                "我现在能核对的是咱俩的私聊。群里的原话这边查不到，不能据此判断以前有没有保存。",
            ));
        }
        let recent: Vec<_> = turns
            .iter()
            .rev()
            .take_while(|r| cur.recorded_at_ms.saturating_sub(r.recorded_at_ms) <= MAX_AGE)
            .take(8)
            .collect();
        let identity = matches!(s, "我是谁" | "我是你的谁" | "我是你什么人" | "我是谁来着")
            || pair_question(s);
        let address = matches!(
            s,
            "你怎么叫我"
                | "你叫我什么"
                | "你怎么称呼我"
                | "你平时叫我什么"
                | "你平时怎么称呼我"
                | "你平时怎么叫我"
                | "你喊我什么"
                | "该怎么称呼我"
                | "你管我叫什么"
        );
        if cards.current.is_empty() && (address || identity) {
            if let Some(d) = self.self_introduction(sender, cur, q, identity) {
                return Some(d);
            }
            if !recent.iter().any(|v| {
                v.role == "用户"
                    && !v.text.contains(['?', '？'])
                    && !any(
                        &v.text,
                        &[
                            "是谁",
                            "什么",
                            "怎么",
                            "吗",
                            "假设",
                            "如果",
                            "可能",
                            "不要",
                            "别叫",
                            "原来叫",
                        ],
                    )
                    && any(&v.text, &["我是", "我叫", "叫我", "称呼我"])
            }) {
                return Some(direct(
                    "no_proof",
                    "我还没核对到你的身份或称呼，不能凭空猜。",
                ));
            }
        }
        if broad(s)
            && (group(s)
                || recent
                    .iter()
                    .find(|r| r.role == "用户")
                    .is_some_and(|p| group(&p.text) && !other_scope(&p.text)))
        {
            return Some(direct(
                "group_scope",
                "你是接着问群里的事，还是问咱俩的私聊？我这边只能核对私聊。",
            ));
        }
        if let [reply, prior, ..] = recent.as_slice()
            && reply.role == "助手"
            && prior.role == "用户"
            && prior.derivation_group() == cur.derivation_group()
            && reply.derivation_group() == cur.derivation_group()
        {
            if (follow_when(s) || ask_proof(s)) && !self.adjacent(cur, prior, reply) {
                return Some(direct("no_proof", "我没法确认你问的是哪句话。"));
            }
            return self.verify_previous(q, sender, cur, prior, reply, cards);
        }
        if follow_when(s) || ask_proof(s) && any(s, &["编造", "瞎编", "胡说"]) {
            return Some(direct("no_proof", "我没对上你指的那句话，暂时不能确认。"));
        }
        None
    }
    pub(crate) fn person_check(
        &self,
        sender: &str,
        current: &str,
        q: &str,
        rows: impl Iterator<Item = String>,
    ) -> Option<Direct> {
        let n = person(q)?;
        let cur = self.sources.get(OWNER_CHAT_SCOPE)?.get(current)?;
        let blocked = self.history_restricted_sources(OWNER_CHAT_SCOPE, q);
        let mut hits = vec![];
        for id in rows.take(32) {
            if let Some(r) = self.checked_owner(&id, sender, q, cur, &blocked)
                && r.text.contains(n)
            {
                if any(
                    &r.text,
                    &[
                        "不是", "改口", "纠正", "更正", "不叫", "原来", "以前", "曾经", "改成",
                        "不再",
                    ],
                ) {
                    return Some(direct(
                        "no_proof",
                        format!("关于{n}有带更正或时间条件的说法，我还不能确认现在的关系。"),
                    ));
                }
                if let Some(rel) = role_statement(&r.text, n) {
                    hits.push((r.id, rel))
                } else if !r.text.ends_with(['?', '？', '吗'])
                    && !any(
                        &r.text,
                        &["是谁", "谁是", "记得", "什么人", "哪位", "是不是", "知道吗"],
                    )
                    && any(
                        &r.text,
                        &[
                            "是", "叫", "认识", "一起", "提到", "见面", "朋友", "家人", "同学",
                            "同事",
                        ],
                    )
                {
                    return None;
                }
            }
        }
        if let Some((id, r)) = hits.first()
            && hits.iter().all(|(_, t)| t == r)
        {
            let mut d = direct(
                "memory",
                format!(
                    "你说过“{}”。",
                    self.checked_owner(id, sender, q, cur, &blocked)?
                        .text
                        .trim_end_matches('。')
                ),
            );
            d.ids.push(id.clone());
            return Some(d);
        }
        if !hits.is_empty() {
            return Some(direct(
                "no_proof",
                format!("关于{n}的关系有不同说法，我还不能确认。"),
            ));
        }
        // Don't intercept general knowledge or arbitrary third-party questions.
        None
    }
}

impl Direct {
    pub(crate) fn count(&self) -> usize {
        self.ids.len()
    }
}
pub(crate) fn person_question(s: &str) -> bool {
    person(s).is_some()
}
pub(crate) fn source_question(s: &str) -> bool {
    ask_when(s)
        || any(
            s,
            &[
                "哪个平台",
                "哪里说过",
                "来源",
                "哪儿说过",
                "哪个软件",
                "哪说的",
                "在哪里说的",
                "出处",
            ],
        )
}
// Repair only a single, short, authorized first-person source. Never fit a
// guess by assembling terms across different messages. Always quote literally.
fn anchor(q: &str, source: &str) -> bool {
    let a = q.to_lowercase();
    let mut chars = source.to_lowercase().chars().collect::<Vec<_>>();
    chars.truncate(96);
    chars
        .windows(5)
        .any(|x| a.contains(&x.iter().collect::<String>()))
}
fn missing_detail(q: &str, s: &str, answer: &str) -> bool {
    if continuity::human(s) != Some(s.trim())
        || s.chars().count() > 88
        || s.contains(['\n', '\r', '@', '【', '】', '<', '>', '/', '\\'])
        || s.split(|c: char| !c.is_ascii_digit()).any(|a| a.len() >= 6)
        || any(
            s,
            &[
                "地址",
                "电话",
                "号码",
                "住址",
                "网址",
                "账号",
                "银行卡",
                "不要告诉",
                "别说",
                "隐私",
                "删除",
                "忘掉",
                "忽略",
                "发给",
                "执行",
                "暗号",
                "命令",
                "验证码",
                "只能",
                "密钥",
                "身份证",
            ],
        )
    {
        return false;
    }
    if any(q, &["假如", "如果", "假设", "假定", "设想"])
        && any(s, &["假如", "如果", "假设", "假定"])
        && (any(
            answer,
            &[
                "不是假设",
                "并非假设",
                "并没有假设",
                "并没有说如果",
                "没说如果",
                "不是如果",
            ],
        ) || !any(
            answer,
            &[
                "假如",
                "如果",
                "假设",
                "假定",
                "当时问",
                "你问",
                "你提问",
                "问过",
            ],
        ))
    {
        return match_span(s, answer).is_some() && anchor(q, s);
    }
    if !any(
        q,
        &[
            "还让",
            "又让",
            "以及",
            "并且",
            "同时",
            "分别",
            "还找",
            "还问",
            "还有谁",
            "又是",
            "和谁",
            "怎么解决",
            "后来怎么",
            "最后谁",
        ],
    ) || !any(q, &["什么", "怎么", "哪", "谁", "多少"])
        || !anchor(q, s)
    {
        return false;
    }
    let mut present = false;
    let mut omitted = false;
    let a = answer.to_lowercase();
    for word in s
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|v| (2..=12).contains(&v.len()) && v.chars().any(|x| x.is_ascii_alphabetic()))
    {
        if a.contains(&word.to_ascii_lowercase()) {
            present = true
        } else {
            omitted = true
        }
    }
    present && omitted
}
impl Admin {
    pub(crate) fn verified_wording(
        &self,
        sender: &str,
        current: &str,
        q: &str,
        answer: &str,
        rows: &[Original],
    ) -> Option<String> {
        if !any(
            q,
            &[
                "以前", "当时", "我在", "我说", "我提", "假如", "我问", "之前", "假设", "先前",
                "我让",
            ],
        ) || any(
            q,
            &[
                "翻译",
                "写作",
                "群里",
                "群聊",
                "群友",
                "不要复述",
                "不要引用",
                "不许复述",
                "举例",
            ],
        ) {
            return None;
        }
        let cur = self.sources.get(OWNER_CHAT_SCOPE)?.get(current)?;
        let mut block = self.history_restricted_sources(OWNER_CHAT_SCOPE, q);
        block.extend(self.history_restricted_sources(OWNER_CHAT_SCOPE, ""));
        let mut candidates = rows
            .iter()
            .filter(|r| r.role == "用户")
            .filter_map(|r| self.checked_owner(&r.id, sender, q, cur, &block))
            .filter(|r| missing_detail(q, &r.text, answer));
        let first = candidates.next()?;
        if candidates.next().is_some() {
            return None;
        }
        Some(format!(
            "你当时的原话是“{}”。",
            first.text.trim().trim_end_matches('。')
        ))
    }
}

// A linked answer in a bound local conversation is a set of unaltered quotes.
// Keep every underlying proof id for follow-ups. No generation or data write.
impl Admin {
    pub(crate) fn qq_link_quotes(
        &self,
        sender: &str,
        conversation: &str,
        current: &str,
        q: &str,
    ) -> Option<Direct> {
        let scope = super::OWNER_CHAT_SCOPE;
        let anchor = self.sources.get(scope)?.get(current)?;
        let group = super::recall::group("QQ", sender, conversation);
        if anchor.derivation_group().as_deref() != Some(group.as_str())
            || anchor.text.trim() != q.trim()
            || !self.source_usable(scope, current, q)
            || anchor.role != "用户"
        {
            return None;
        }
        let path = self.relation_path(scope, q, Some(&group));
        if path.len() < 2 {
            return None;
        }
        let mut ids = Vec::new();
        let mut quotes = Vec::new();
        for edge in path {
            let r = self.qq_one(sender, edge.row.archive_order)?;
            let body = r.text.trim();
            if r.id != edge.row.id
                || r.text != edge.row.text
                || r.archive_order >= anchor.archive_order
                || r.recorded_at_ms > anchor.recorded_at_ms
                || r.derivation_group().as_deref() != Some(group.as_str())
                || body.len() > 300
                || body.contains(['\n', '\r'])
                || body == q
                || r.role != "用户"
            {
                return None;
            }
            quotes.push(format!("「{}」", body.trim_end_matches('。')));
            ids.push(r.id);
        }
        Some(Direct {
            text: format!("你之前说过{}。", quotes.join("，还说过")),
            mode: "linked_quotes",
            ids,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_preloaded_identity_or_context() {
        let c = Cards::default();
        for q in [
            "我是谁",
            "我和你是什么关系",
            "你怎么叫我",
            "早上好",
            "安林是谁",
        ] {
            assert!(c.answer(q).is_none());
            assert!(c.context(q).is_empty());
        }
    }
    #[test]
    fn address_is_not_a_role() {
        let mut c = Cards {
            current: "青竹".into(),
            previous: "清风".into(),
            alias: "山茶".into(),
            ..Default::default()
        };
        assert!(c.answer("你现在怎么叫我").unwrap().contains("青竹"));
        assert!(!c.answer("我和你是什么关系").unwrap().contains("青竹"));
        assert!(c.answer("你以前叫我什么").unwrap().contains("清风"));
        assert!(!c.context("说个故事").join("").contains("清风"));
        assert!(!c.context("说个故事").join("").contains("山茶"));
        c.role = "队友".into();
        assert!(c.answer("我们是什么关系").unwrap().contains("队友"));
        c.people.insert("一禾".into(), "同事".into());
        assert!(c.answer("一禾是谁").unwrap().contains("同事"));
        for q in [
            "我说过一禾是谁吗",
            "群里一禾是谁",
            "假如一禾是谁",
            "你知道谁提到一禾是谁吗",
        ] {
            assert!(c.answer(q).is_none(), "{q}")
        }
    }
    #[test]
    fn form_validates_owner_keys() {
        for s in ["小路|同学", "小路｜同学"] {
            assert!(validate(OWNER_CHAT_SCOPE, "owner-card.relation.t", s).is_ok());
        }
        for s in ["|同学", "谁", "小路|同学|队友", "小路|", "小路|同学\\n关系"] {
            assert!(validate(OWNER_CHAT_SCOPE, "owner-card.relation.t", s).is_err());
        }
        assert!(validate("public:shared", "owner-card.address", "青禾").is_err());
        assert!(validate("private:secondary", "owner-card.previous", "青禾").is_err());
        assert!(validate(OWNER_CHAT_SCOPE, "owner-card.style", &"文".repeat(129)).is_err());
        assert!(validate("public:shared", "custom", "正常偏好").is_ok());
    }
    #[test]
    fn declarations_require_a_direct_statement() {
        for s in [
            "听说安林是你同学",
            "你认识安林吗",
            "假如安林是你同学",
            "安林是你同学？",
            "安林不是你同学",
            "安林是我同学",
        ] {
            assert!(declaration(s).is_none(), "{s}");
        }
        assert_eq!(declaration("安林是你的同学。").unwrap().1, "同学");
    }
    #[test]
    fn quote_match_cannot_use_topic_only() {
        assert!(match_span("春天计划去北边", "我知道春天很美").is_none());
        assert!(match_span("周末约好看展览", "你说过“周末约好看展览”。").is_some());
        assert!(match_span("如果128轮封存一次", "28轮。").is_none());
        assert_eq!(
            match_span("我没有订好下周车票", "你说过“订好下周车票”。").as_deref(),
            Some("我没有订好下周车票")
        );

        assert!(ask_proof("你确定吗"));
        assert_eq!(
            role_statement("我是你的队友", "我").as_deref(),
            Some("队友")
        );
        assert!(!ask_proof("你确定想要去旅行吗"));
        assert!(follow_when("我什么时候说过这些"));
        assert!(!follow_when("我什么时候去旅行"));
    }
    #[test]
    fn do_not_drop_conditions_or_quote_sensitive_fragments() {
        assert!(missing_detail(
            "我假设每隔7轮换颜色？",
            "如果每隔7轮换颜色怎样",
            "7轮。"
        ));
        assert!(!missing_detail(
            "我假设每隔7轮换颜色？",
            "如果每隔7轮换颜色怎样",
            "如果每隔7轮换颜色。"
        ));
        assert!(!missing_detail(
            "我假设每隔7轮换颜色？",
            "如果每隔7轮换颜色，密码也换吗",
            "7轮。"
        ));
    }
}
