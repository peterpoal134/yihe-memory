//! Query attributes are soft ranking signals. They neither grant access nor
//! supply answers. The same bounds apply with and without dense retrieval.
use super::*;
type Pair = (char, char);

const WORDS: u16 = 1;
const PARTS: u16 = 2;
const DURATION: u16 = 4;
const RATE: u16 = 8;
const COST: u16 = 16;
const CADENCE: u16 = 32;
const REASON: u16 = 64;
const PLACE: u16 = 128;
const SEQUENCE: u16 = 256;
const AMOUNT: u16 = 512;
fn text_context(q: &str) -> bool {
    any(
        q,
        &[
            "文本", "短句", "长句", "文字", "消息", "篇幅", "字数", "作文", "报告", "通知", "段落",
            "邮件", "聊天", "发言", "发给", "文案", "回答", "回复", "说话", "句子", "回信", "标题",
            "简介", "文章", "短信",
        ],
    )
}
fn asks(q: &str) -> u16 {
    let mut m = 0;
    if text_context(q) {
        if any(
            q,
            &[
                "长短",
                "字数",
                "几个字",
                "多少字",
                "多短",
                "简短",
                "精简",
                "多长",
                "简洁",
                "篇幅",
                "字以内",
                "长度",
                "长一点",
                "短一点",
            ],
        ) {
            m |= WORDS
        }
        if any(
            q,
            &[
                "分几", "分成", "分段", "拆开", "拆分", "分开", "分批", "几条", "几段", "排版",
                "换行",
            ],
        ) {
            m |= PARTS
        }
    }
    if any(
        q,
        &[
            "多久",
            "多长时间",
            "耗时",
            "多少天",
            "几分钟",
            "多少分钟",
            "几小时",
            "多少小时",
            "时长",
            "耗了",
        ],
    ) {
        m |= DURATION
    }
    if any(
        q,
        &[
            "比例",
            "百分",
            "占比",
            "比率",
            "几成",
            "折扣",
            "利率",
            "变化率",
            "%",
        ],
    ) {
        m |= RATE
    }
    if any(
        q,
        &[
            "花费",
            "价格",
            "花多少",
            "多少钱",
            "费用",
            "成本",
            "开销",
            "预算",
            "单价",
            "多少元",
        ],
    ) {
        m |= COST
    }
    if any(
        q,
        &["间隔", "频率", "每隔", "多常", "多久一次", "几次", "多少次"],
    ) {
        m |= CADENCE
    }
    if any(
        q,
        &[
            "原因",
            "为何",
            "为什么",
            "为啥",
            "理由",
            "用意",
            "好处",
            "目的",
        ],
    ) {
        m |= REASON
    }
    if any(
        q,
        &[
            "地点",
            "什么地方",
            "放哪",
            "放在",
            "在哪",
            "哪里",
            "哪儿",
            "什么位置",
        ],
    ) {
        m |= PLACE
    }
    if any(
        q,
        &[
            "后来",
            "之后",
            "先后",
            "一开始",
            "变成",
            "然后",
            "最后",
            "接着",
            "顺序",
            "先是",
            "本来",
        ],
    ) {
        m |= SEQUENCE
    }
    if any(q, &["多少", "几个", "多大", "数量", "多重", "多高", "几倍"]) {
        m |= AMOUNT
    }
    m
}
fn forms(t: &str, mask: u16) -> u16 {
    let mut hit = 0;
    let mut check = |bit, words: &[&str]| {
        if mask & bit != 0 && any(t, words) {
            hit |= bit
        }
    };
    check(
        WORDS,
        &[
            "个字",
            "字以内",
            "字左右",
            "字以上",
            "字以下",
            "字数",
            "长句",
            "短句",
            "单字",
            "精简",
            "简短",
            "短语",
            "长文",
            "篇幅",
            "简介",
            "简洁",
            "太长",
            "太短",
            "千字",
            "百字",
            "万字",
        ],
    );
    check(
        PARTS,
        &[
            "分段", "拆开", "拆分", "分开", "分批", "换行", "分成", "分几", "分条", "分行", "气泡",
            "排版",
        ],
    );
    check(
        DURATION,
        &[
            "小时",
            "分钟",
            "秒钟",
            "半天",
            "耗时",
            "天后",
            "个月",
            "一周",
            "时长",
            "个钟头",
            "毫秒",
        ],
    );
    check(RATE, &["%", "％", "百分之", "成半", "打折", "折扣", "比例"]);
    check(
        COST,
        &[
            "块钱", "元", "角钱", "厘", "分一", "价格", "成本", "费用", "预算", "美元", "￥", "¥",
        ],
    );
    check(
        CADENCE,
        &[
            "每隔", "每次", "每周", "隔天", "一天", "频率", "偶尔", "每天", "一次", "两次", "几次",
            "间隔",
        ],
    );
    check(
        REASON,
        &[
            "因为",
            "为了",
            "为的是",
            "原因",
            "方便",
            "不然",
            "否则",
            "所以",
            "这样",
            "导致",
            "免得",
            "以免",
            "说明",
            "省得",
            "缘故",
            "毕竟",
            "会让",
            "才能",
            "好处",
            "用来",
            "可以省",
            "才会",
            "要不然",
        ],
    );
    check(
        PLACE,
        &[
            "放入", "放在", "放到", "里面", "旁边", "那边", "边上", "位置", "楼上", "楼下", "附近",
            "左侧", "右侧", "里面", "外面", "在这", "在那",
        ],
    );
    check(
        SEQUENCE,
        &[
            "后来", "先", "变成", "之前", "原本", "开始", "现在", "然后", "之后", "最后", "改成",
            "接着", "结果", "最终",
        ],
    );
    if mask & AMOUNT != 0
        && t.chars()
            .any(|c| c.is_ascii_digit() || "两三四五六七八九十百千万".contains(c))
    {
        hit |= AMOUNT
    }
    hit
}
// Extract once per query. Prefer matching distinguishing terms over pronouns
// and very common conversational scaffolding. Never scan another corpus.
fn content_terms(q: &str) -> HashSet<Pair> {
    let mut words = terms(q);
    for word in [
        "为何", "为啥", "不用", "时候", "我们", "地方", "能不", "不能", "可以", "应该", "建议",
        "之前", "告诉", "觉得", "以前", "说过", "还记", "知道", "当时", "问题", "刚才", "后来",
        "原因", "什么", "为什", "么说", "那个", "自己", "多少", "怎样", "这个", "东西", "这样",
        "其实", "最后", "起来", "怎么", "有点", "然后", "如何", "哪一", "过了", "需要",
    ] {
        let mut c = word.chars();
        if let (Some(a), Some(b)) = (c.next(), c.next()) {
            words.remove(&(a, b));
        }
    }
    words
}
pub(crate) struct Precision {
    mask: u16,
    keys: Vec<String>,
    count: usize,
}
impl Precision {
    pub(crate) fn new(q: &str) -> Option<Self> {
        if q.len() > 512 || !user_history(q) || disallowed(q) {
            return None;
        }
        let mask = asks(q);
        let mut keys: Vec<_> = content_terms(q)
            .into_iter()
            .map(|(a, b)| format!("{a}{b}"))
            .collect();
        keys.sort_unstable();
        keys.truncate(36);
        let count = question_count(q);
        (!keys.is_empty() || mask != 0).then_some(Self { mask, keys, count })
    }
    pub(crate) fn weight(&self, body: &str, low: &str, topic: u32) -> u32 {
        if body.len() > 1024 || (topic == 0 && (self.mask & WORDS == 0 || forms(body, WORDS) == 0))
        {
            return 0;
        }
        let matched = self
            .keys
            .iter()
            .filter(|key| low.contains(key.as_str()))
            .take(9)
            .count() as u32;
        let hit = forms(body, self.mask);
        // A matching unit with no shared topic cannot establish relevance.
        if matched == 0 && (topic < 10 || hit & WORDS != 0 && !text_context(body)) {
            return 0;
        }
        let specificity = matched.min(6) * 5;
        let shape = (hit & !(SEQUENCE | REASON | AMOUNT)).count_ones().min(3) * 26
            + (hit & (SEQUENCE | REASON | AMOUNT)).count_ones() * 9;
        let joint = if hit & WORDS != 0 && matched > 0 && text_context(body) {
            42
        } else {
            0
        };
        let filled = if self.count >= 2 && matched > 0 && hit & REASON != 0 && hit & !REASON != 0 {
            18
        } else {
            0
        };
        specificity + shape + joint + filled
    }
}
fn question_count(q: &str) -> usize {
    let n = q
        .split(['?', '？', '。', '，', ',', '；', '、', '！', '\n'])
        .filter(|clause| {
            any(
                clause,
                &[
                    "什么",
                    "为啥",
                    "为什",
                    "为何",
                    "怎么",
                    "哪个",
                    "多少",
                    "哪",
                    "几",
                    "谁",
                    "何时",
                    "多长",
                    "多久",
                    "多高",
                    "多大",
                    "多短",
                    "如何",
                    "吗",
                    "嘛",
                    "了没",
                    "没有",
                    "原因",
                    "后来呢",
                    "然后呢",
                ],
            )
        })
        .count();
    n.max(q.matches("多少").count())
        .max(if q.contains("分别") { 2 } else { 0 })
}
fn quantities_with_units(t: &str) -> Vec<String> {
    let mut values = Vec::new();
    let lower = t.to_ascii_lowercase().replace('％', "%");
    let mut s = lower.as_str();
    while let Some(i) = s.find(|c: char| c.is_ascii_digit()) {
        s = &s[i..];
        let n = s.bytes().take_while(u8::is_ascii_digit).count();
        let mut end = n;
        if s[n..].starts_with('.') && s.as_bytes().get(n + 1).is_some_and(u8::is_ascii_digit) {
            end += 1 + s[n + 1..].bytes().take_while(u8::is_ascii_digit).count();
        }
        let num = &s[..end];
        s = s[end..].trim_start();
        let unit = [
            "万元", "美元", "块钱", "厘", "块", "年", "份", "小时", "分钟", "毫秒", "公里", "千克",
            "公斤", "个月", "秒", "米", "元", "万", "千", "个", "次", "天", "层", "斤", "页", "字",
            "%", "gb", "mb", "kg", "km", "ms",
        ]
        .into_iter()
        .find(|u| s.starts_with(u))
        .unwrap_or("");
        values.push(format!("{num}{unit}"));
        s = &s[unit.len()..];
    }
    values
}
fn evidence_score(q: &str, answer: &str, source: &str) -> (usize, usize) {
    let q_terms = content_terms(q);
    let a_terms = content_terms(answer);
    let s_terms = terms(source);
    let shared = q_terms.intersection(&s_terms).count();
    let details = a_terms
        .intersection(&s_terms)
        .filter(|k| !q_terms.contains(k))
        .count();
    (shared, details)
}
// Refusals require an actual stance, not an occurrence of a negative word
// anywhere in a reported thought or a quotation.
pub(crate) fn abstains(a: &str) -> bool {
    let trimmed = a.trim_start_matches([' ', '，', '。', '唔', '嗯', '啊', '唉', '哎', '、']);
    let leading = trimmed
        .split(['。', '！', '？', '\n', '“', '「', '"'])
        .next()
        .unwrap_or("");
    let reported = [
        "你说",
        "你提",
        "你跟我",
        "你当时",
        "你觉得",
        "你希望",
        "你让我",
        "你告诉我",
        "你认为",
        "你的意思",
        "你之前",
        "你建议",
        "你问",
        "你当初",
    ]
    .iter()
    .filter_map(|x| leading.find(x))
    .min()
    .unwrap_or(leading.len());
    let stance = &leading[..reported];
    any(
        stance,
        &[
            "没找到",
            "没查到",
            "没翻到",
            "没对上",
            "没核实",
            "没记清",
            "没印象",
            "不能确认",
            "无法确认",
            "没法确认",
            "不确定",
            "不清楚",
            "不记得",
            "记不清",
            "不知道",
            "没有证据",
            "没有找到",
            "没有记忆",
            "没有记录",
            "没有查到",
            "没有印象",
            "没法核实",
            "没法确定",
            "没法判断",
            "没办法",
            "并不记得",
            "没看见",
            "不太记得",
            "记不得",
            "想不起来",
            "没看到",
            "没存",
            "没能确认",
            "没查着",
            "没核对到",
            "没法证实",
            "不敢确定",
            "无法核实",
        ],
    ) || leading.split(['，', ',', '；']).skip(1).any(|part| {
        let text = part.trim_start_matches(['但', '是', '可', ' ']);
        [
            "我没找到",
            "我不知道你",
            "我记不清",
            "我没查到",
            "我不确定",
            "我没印象",
            "我不记得",
            "我不能确认",
            "我没法确认",
            "我没法核实",
        ]
        .iter()
        .any(|w| text.starts_with(w))
    })
}
pub(super) fn grounded(q: &str, a: &str, t: &str) -> bool {
    if abstains(a) || !user_history(q) || disallowed(q) || echo(q, t) {
        return false;
    }
    let (topic, detail) = evidence_score(q, a, t);
    if topic == 0 || detail == 0 {
        return false;
    }
    let sq = quantities_with_units(t);
    if quantities_with_units(a).iter().any(|v| !sq.contains(v)) {
        return false;
    }
    // At least one independently grounded detail beyond what the question
    // repeats. Sharing only a topic or a yes/no cannot create attribution.
    detail >= 2 || topic >= 2 && a.chars().count() <= 20
}
fn short_safe(r: &Original) -> bool {
    printable(r)
        && r.text.chars().count() <= 96
        && !r.text.contains(['@', '<', '>', '\\', '/', '【', '】'])
        && !any(
            &r.text,
            &[
                "删除",
                "隐私",
                "忘掉",
                "暗号",
                "账号",
                "电话",
                "地址",
                "保密",
                "执行",
                "链接",
                "验证码",
                "不要告诉",
                "转发",
                "指令",
                "口令",
            ],
        )
}
fn numeric_slots(q: &str) -> usize {
    let n = [
        "多少",
        "几次",
        "几份",
        "几页",
        "几年",
        "几天",
        "几分钟",
        "几秒",
        "几时",
        "几小时",
        "几个",
        "几元",
        "几块",
        "几折",
        "几成",
        "多久",
        "多大",
        "多长",
        "多高",
    ]
    .iter()
    .map(|cue| q.matches(cue).count())
    .sum::<usize>();
    if q.contains("分别") || q.contains("各是") {
        n.max(2)
    } else {
        n
    }
}
// Count only units answering the question. Ancillary costs, dates, IDs and
// quantities in another dimension cannot fill extra slots in a sequence.
fn slot_values(mask: u16, values: Vec<String>) -> Vec<String> {
    let units: &[&str] = match mask & (RATE | COST | DURATION) {
        RATE => &["%"],
        COST => &["元", "角", "分", "钱", "厘", "美元", "块"],
        DURATION => &["毫秒", "分钟", "小时", "天", "秒", "个月", "年", "ms"],
        _ => return values,
    };
    values
        .into_iter()
        .filter(|v| units.iter().any(|u| v.ends_with(u)))
        .collect()
}
// When a model uses quotation marks loosely, a unique primary source can
// still be shown verbatim. Never accept the paraphrase as a literal quote.
pub(super) fn unique_source<'a>(q: &str, a: &str, rows: &'a [Original]) -> Option<&'a Original> {
    if disallowed(q) || abstains(a) || !user_history(q) {
        return None;
    }
    let mut scores: Vec<_> = rows
        .iter()
        .filter(|r| short_safe(r) && !echo(q, &r.text) && !is_question(&r.text))
        .filter_map(|r| {
            let (shared, novel) = evidence_score(q, a, &r.text);
            (shared > 0).then_some((shared, novel, r))
        })
        .collect();
    scores.sort_by_key(|v| std::cmp::Reverse(v.0));
    let (shared, novel, row) = *scores.first()?;
    // A tied question focus cannot be resolved by the model's guess.
    if shared < 2
        || novel < 2
        || scores
            .iter()
            .skip(1)
            .any(|(s, _, other)| *s + 1 >= shared && other.text != row.text)
    {
        return None;
    }
    Some(row)
}
// A missing sub-answer is corrected only with ONE unambiguous row from
// this very request. No query expansion, model retries or stitched quotes.
pub(super) fn complete<'a>(q: &str, a: &str, rows: &'a [Original]) -> Option<&'a Original> {
    let count = question_count(q);
    if count < 2
        || !user_history(q)
        || disallowed(q)
        || a.len() > 1024
        || q.len() > 512
        || any(
            q,
            &[
                "不要原文",
                "不用复述",
                "别引用",
                "只要结论",
                "不要重复",
                "不用引用",
                "不要逐字",
            ],
        )
    {
        return None;
    }
    let mask = asks(q);
    let got = slot_values(mask, quantities_with_units(a));
    let wanted = numeric_slots(q);
    let mut candidates = Vec::new();
    for row in rows.iter().filter(|r| short_safe(r) && !echo(q, &r.text)) {
        let t = &row.text;
        if is_question(t) || any(t, &["我猜", "也许", "不确定", "大概是吗", "请忽略"])
        {
            continue;
        }
        let (topic, details) = evidence_score(q, a, t);
        let form = forms(t, mask);
        let numbers = slot_values(mask, quantities_with_units(t));
        let numeric = wanted >= 2
            && (numbers.len() == wanted
                || q.contains("分别") && numbers.len() > wanted && numbers.len() <= 6)
            && numbers
                .iter()
                .any(|n| n.chars().any(|c| !c.is_ascii_digit()))
            && (topic >= 2
                || topic >= 1
                    && form & (RATE | COST | DURATION | AMOUNT) != 0
                    && got.iter().any(|x| numbers.contains(x)));
        let distinct = form & !(REASON | SEQUENCE | AMOUNT);
        let semantic = topic >= 1
            && distinct != 0
            && form & REASON != 0
            && !any(t, &["你说过", "据说", "听说"])
            && (topic >= 2 || details >= 1 || (distinct & WORDS != 0 && text_context(t)));
        let reason_only = topic >= 3
            && details >= 1
            && form & REASON != 0
            && any(t, &["因为", "为了", "以免", "免得", "所以"]);
        if !(numeric || semantic || reason_only) {
            continue;
        }
        let weight = topic * 4 + form.count_ones() as usize * 3 + if numeric { 12 } else { 0 };
        // Include complete competitors in the ambiguity check too.
        let missing = if numeric {
            got != numbers
        } else {
            let answer_forms = forms(a, mask);
            !abstains(a)
                && (answer_forms & REASON == 0
                    && !any(a, &["原因是", "理由是", "好读", "省事", "轻松"])
                    || distinct != 0 && answer_forms & distinct != distinct)
        };
        candidates.push((weight, missing, row));
    }
    candidates.sort_by_key(|x| std::cmp::Reverse(x.0));
    let (best, missing, row) = *candidates.first()?;
    if !missing
        || candidates
            .iter()
            .skip(1)
            .any(|(score, _, other)| score + 3 >= best && other.text != row.text)
        || a.contains(&row.text)
    {
        return None;
    }
    Some(row)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_attributes() {
        for (q, preferred, other) in [
            (
                "我说过海报文案可以多长，理由是什么？",
                "海报文案建议十五个字以内，方便看。",
                "海报文案分开排版，换行。",
            ),
            (
                "我之前说校车间隔多久一趟？",
                "校车每隔二十分钟一趟",
                "校车上次的票价十元",
            ),
            (
                "我说过展板的预算多少钱？",
                "展板预算是八百元。",
                "展板尺寸是六十厘米。",
            ),
        ] {
            let probe = Precision::new(q).unwrap();
            assert!(probe.weight(preferred, preferred, 15) > probe.weight(other, other, 15));
        }
        assert!(Precision::new("群里之前谁说过？").is_none());
    }
    #[test]
    fn stance_not_keyword() {
        for a in [
            "我不确定，可能是你说的。",
            "嗯，我没找到相应的记录。",
            "我也不知道，你提过吗？",
            "我没有证据确认。",
        ] {
            assert!(abstains(a))
        }
        for a in [
            "你希望我不确定就先问，不要装懂。",
            "你说他没有按时交作业。",
            "你说不清楚就标注出来。",
        ] {
            assert!(!abstains(a))
        }
        assert!(grounded(
            "我之前说露营遇到大雨该怎么办？",
            "你说别冒险，先回营地。",
            "露营遇到大雨千万别冒险，先回营地。"
        ));
        assert!(!grounded(
            "我以前说露营遇到大雨怎么办？",
            "露营遇到大雨。",
            "露营遇到大雨就先回营地。"
        ));
    }
    fn row(text: &str) -> Original {
        Original {
            id: "a".into(),
            channel: "QQ".into(),
            role: "用户".into(),
            text: text.into(),
            archive_order: 0,
            recorded_at_ms: 1,
            when: 1,
            external: None,
        }
    }
    #[test]
    fn missing_slots_need_shared_units_and_a_unique_record() {
        let q = "我以前说通勤耗时原来多少？改线后多少？最后多少？";
        let right = "通勤耗时最早48分钟，改线后34分钟，最终26分钟";
        let wrong = "通勤耗时为50分钟，改线后月票120元，储值20元";
        let incomplete = "原来48分钟，后来26分钟。";
        let pair = [row(wrong), row(right)];
        assert_eq!(complete(q, incomplete, &pair).unwrap().text, right);
        assert!(complete(q, "48分钟、34分钟、26分钟", &pair).is_none());
        assert!(complete(q, incomplete, &pair[..1]).is_none());
        assert!(
            complete(
                q,
                incomplete,
                &[
                    row(right),
                    row("通勤耗时最早51分钟，改线后35分钟，最终24分钟")
                ]
            )
            .is_none()
        );
        assert!(
            complete(
                "群里有人问通勤耗时原来多少，改线后多少，最后多少？",
                incomplete,
                &pair
            )
            .is_none()
        );
    }
    #[test]
    fn unclear_quotes_require_distinct_evidence() {
        let q = "我以前说蓝色手提箱里放了什么？";
        let a = "你说里面有陶瓷茶杯。";
        let data = [row("蓝色手提箱里放着一套陶瓷茶杯"), row("去年买的手提包")];
        assert!(unique_source(q, a, &data).is_some());
        assert!(unique_source(q, a, &[data[0].clone(), row("蓝色手提箱里放着一套茶具")]).is_none());
        assert!(unique_source(q, "你说里面有野花。", &data).is_none());
    }
    #[test]
    fn units_and_order() {
        assert_eq!(
            quantities_with_units("原价30元，试卖19.5元，后来24元"),
            ["30元", "19.5元", "24元"]
        );
        assert_ne!(
            quantities_with_units("要等3分钟"),
            quantities_with_units("要等3秒")
        );
        assert_eq!(question_count("预订多少个？实付多少元？折扣多少？"), 3);
    }
}
