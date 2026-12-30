//! Kinship in a single utterance. Do not join people across records.
//! Roles are query hints, never identities, links or permission grants.
use super::any;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Role {
    Father,
    Mother,
    Grandfather,
    Grandmother,
    MothersFather,
    MothersMother,
    FathersBrother,
    FathersYoungerBrother,
    FathersOlderBrother,
    FathersSister,
    MothersSister,
    MothersBrother,
    Brother,
    YoungerBrother,
    Sister,
    YoungerSister,
    Siblings,
    Brothers,
    Sisters,
    Husband,
    Wife,
    Spouse,
    Child,
    Son,
    Daughter,
    SistersBoy,
    SistersGirl,
    BrothersBoy,
    BrothersGirl,
    BrotherWife,
    YoungerBrotherWife,
    SisterHusband,
    YoungerSisterHusband,
    OlderMaleCousin,
    YoungerMaleCousin,
    OlderFemaleCousin,
    YoungerFemaleCousin,
    OlderPatrilineal,
    YoungerPatrilineal,
    OlderPatrilinealGirl,
    YoungerPatrilinealGirl,
    AuntByMarriage,
    UncleByMarriage,
    Grandchild,
    Parents,
    Grandparents,
    Elder,
    Relative,
}
use Role::*;
// Long, unambiguous forms first. Avoid treating a lone 叔 or 爸 anywhere in an entity as an exact match.
const NAMES: &[(Role, &[&str])] = &[
    (MothersMother, &["外祖母", "外婆", "姥姥", "外姥姥"]),
    (MothersFather, &["外祖父", "外公", "姥爷", "外爷"]),
    (
        Grandparents,
        &["祖父母", "祖辈", "祖孙", "爷爷奶奶", "外公外婆"],
    ),
    (Grandfather, &["爷爷", "祖父"]),
    (Grandmother, &["奶奶", "祖母"]),
    (Parents, &["父母", "爸妈", "双亲", "爹妈", "家长"]),
    (
        Father,
        &["爸爸", "父亲", "老爸", "爹爹", "阿爸", "我爸", "我爹"],
    ),
    (
        Mother,
        &["妈妈", "母亲", "老妈", "娘亲", "阿妈", "我妈", "我娘"],
    ),
    (FathersOlderBrother, &["伯伯", "大伯", "伯父", "堂伯"]),
    (
        FathersYoungerBrother,
        &["叔叔", "叔父", "小叔", "二叔", "三叔"],
    ),
    (FathersSister, &["姑姑", "姑妈", "姑母", "小姑", "大姑"]),
    (MothersBrother, &["舅舅", "舅父", "大舅", "小舅", "我舅"]),
    (MothersSister, &["姨妈", "姨母", "小姨", "大姨", "阿姨"]),
    (AuntByMarriage, &["舅妈", "婶婶", "伯母", "婶子"]),
    (UncleByMarriage, &["姨夫", "姑父", "姨父", "姑丈"]),
    (Siblings, &["兄弟姐妹", "姐妹俩", "兄妹", "姐弟"]),
    (Brothers, &["兄弟"]),
    (Sisters, &["姐妹"]),
    (FathersBrother, &["叔伯", "伯叔"]),
    (Brother, &["哥哥", "兄长", "我哥", "大哥"]),
    (YoungerBrother, &["弟弟", "我弟", "小弟"]),
    (Sister, &["姐姐", "我姐", "大姐", "阿姐"]),
    (YoungerSister, &["妹妹", "我妹", "小妹"]),
    (Wife, &["妻子", "老婆", "太太", "媳妇", "夫人"]),
    (Husband, &["丈夫", "老公"]),
    (Spouse, &["爱人", "配偶", "另一半", "老伴", "伴侣"]),
    (Son, &["儿子", "儿郎"]),
    (Daughter, &["女儿", "闺女", "小女儿"]),
    (
        Child,
        &[
            "孩子",
            "小孩",
            "娃儿",
            "儿女",
            "子女",
            "宝宝",
            "小朋友",
            "小宝",
            "我娃",
        ],
    ),
    (SistersGirl, &["外甥女"]),
    (SistersBoy, &["外甥"]),
    (BrothersGirl, &["侄女"]),
    (BrothersBoy, &["侄子"]),
    (BrotherWife, &["嫂子", "嫂嫂", "大嫂", "我嫂"]),
    (YoungerBrotherWife, &["弟媳", "弟妹"]),
    (SisterHusband, &["姐夫"]),
    (YoungerSisterHusband, &["妹夫"]),
    (OlderMaleCousin, &["表哥", "表兄"]),
    (YoungerMaleCousin, &["表弟"]),
    (OlderFemaleCousin, &["表姐"]),
    (YoungerFemaleCousin, &["表妹"]),
    (OlderPatrilineal, &["堂哥", "堂兄"]),
    (YoungerPatrilineal, &["堂弟"]),
    (OlderPatrilinealGirl, &["堂姐"]),
    (YoungerPatrilinealGirl, &["堂妹"]),
    (Grandchild, &["孙子", "孙女", "外孙女", "外孙", "孙辈"]),
    (Elder, &["长辈", "长者", "老人家", "家里老人"]),
    (
        Relative,
        &["亲属", "亲人", "亲戚", "家里人", "家人", "家庭成员"],
    ),
];
fn compose(a: Role, b: Role) -> Option<Role> {
    Some(match (a, b) {
        (Father, Father) => Grandfather,
        (Father, Mother) => Grandmother,
        (Mother, Father) => MothersFather,
        (Mother, Mother) => MothersMother,
        (Father, Brothers) => FathersBrother,
        (Father, Brother) => FathersOlderBrother,
        (Father, YoungerBrother) => FathersYoungerBrother,
        (Father, Sister | YoungerSister | Sisters) => FathersSister,
        (Mother, Brother | YoungerBrother | Brothers) => MothersBrother,
        (Mother, Sister | YoungerSister | Sisters) => MothersSister,
        (Brother | YoungerBrother | Brothers, Son) => BrothersBoy,
        (Brother | YoungerBrother | Brothers, Daughter) => BrothersGirl,
        (Sister | YoungerSister | Sisters, Son) => SistersBoy,
        (Sister | YoungerSister | Sisters, Daughter) => SistersGirl,
        (Brother, Wife) => BrotherWife,
        (YoungerBrother, Wife) => YoungerBrotherWife,
        (Sister, Husband) => SisterHusband,
        (YoungerSister, Husband) => YoungerSisterHusband,
        (Son | Daughter, Son | Daughter | Child) => Grandchild,
        _ => return None,
    })
}
impl Role {
    fn includes(self, r: Role) -> bool {
        self == r
            || match self {
                Relative => true,
                Elder => matches!(
                    r,
                    Father
                        | Mother
                        | Parents
                        | MothersMother
                        | MothersFather
                        | Grandfather
                        | Grandmother
                        | Grandparents
                        | FathersBrother
                        | FathersOlderBrother
                        | FathersYoungerBrother
                        | FathersSister
                        | MothersBrother
                        | MothersSister
                        | UncleByMarriage
                        | AuntByMarriage
                ),
                Parents => matches!(r, Father | Mother),
                Grandparents => {
                    matches!(r, Grandfather | Grandmother | MothersMother | MothersFather)
                }
                FathersBrother => matches!(r, FathersOlderBrother | FathersYoungerBrother),
                Siblings => matches!(
                    r,
                    Brother | Sister | YoungerBrother | YoungerSister | Brothers | Sisters
                ),
                Brothers => matches!(r, Brother | YoungerBrother),
                Sisters => matches!(r, Sister | YoungerSister),
                Spouse => matches!(r, Wife | Husband),
                Child => matches!(r, Son | Daughter),
                _ => false,
            }
    }
    fn broad(self) -> bool {
        matches!(
            self,
            Relative
                | Elder
                | Child
                | Grandparents
                | Parents
                | Siblings
                | Brothers
                | Sisters
                | Spouse
                | FathersBrother
        )
    }
}

#[derive(Clone, Copy, Debug)]
struct Mention {
    role: Role,
    start: usize,
    end: usize,
}
fn matches_word(s: &str, word: &str, at: usize) -> bool {
    let tail = &s[at + word.len()..];
    match word {
        "小孩" => !tail.starts_with("子气"),
        "太太" => !tail.starts_with("多"),
        "孩子" => !s[..at].ends_with('毛'),
        "表姐" | "表哥" | "表弟" | "表妹" => !s[..at].ends_with("代表"),
        "外甥" => !tail.starts_with('女'),
        "我姐" => !tail.starts_with('妹'),
        // Collective nouns give no seniority. Standalone terms can be forms
        // of address or names of companies, bands and other organizations.
        "兄弟" | "姐妹" => {
            !tail.starts_with("公司")
                && !tail.starts_with("单位")
                && !tail.starts_with("学校")
                && !tail.starts_with("城市")
                && (tail.starts_with('的')
                    || tail.starts_with("家的")
                    || at == 0
                    || s[..at].ends_with('的'))
        }
        _ => true,
    }
}
// Prefer the longest token at the first position. In 我妈妈 the second 妈
// belongs to the first mention, not a second generation.
fn first(s: &str) -> Option<Mention> {
    type Index = std::collections::HashMap<char, Vec<(&'static str, Role)>>;
    static INDEX: std::sync::LazyLock<Index> = std::sync::LazyLock::new(|| {
        let mut index = Index::new();
        for &(role, words) in NAMES {
            for &word in words {
                index
                    .entry(word.chars().next().unwrap())
                    .or_default()
                    .push((word, role));
            }
        }
        for items in index.values_mut() {
            items.sort_by_key(|v| std::cmp::Reverse(v.0.len()));
        }
        index
    });
    for (start, c) in s.char_indices() {
        let Some(entries) = INDEX.get(&c) else {
            continue;
        };
        for &(word, role) in entries {
            if !s[start..].starts_with(word) || !matches_word(s, word, start) {
                continue;
            }
            let mut end = start + word.len();
            if word.starts_with('我')
                && let Some(last) = word.chars().last()
                && s[end..].starts_with(last)
            {
                end += last.len_utf8()
            }
            return Some(Mention { role, start, end });
        }
    }
    None
}
fn mention(s: &str) -> Option<Mention> {
    let mut a = first(s)?;
    let suffix = &s[a.end..];
    let rest = suffix
        .strip_prefix("家的")
        .or_else(|| suffix.strip_prefix('的'))
        .or_else(|| suffix.strip_prefix('家'));
    if let Some(rest) = rest
        && let Some(b) = first(rest).filter(|m| m.start == 0)
    {
        // A relative's child or partner is not necessarily the narrator's own.
        a.role = compose(a.role, b.role)?;
        a.end = s.len() - rest.len() + b.end;
    }
    Some(a)
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
enum Position {
    #[default]
    Neutral,
    Source,
    Receiver,
    Together,
}
fn position(s: &str, m: Mention) -> Position {
    let pre = &s[..m.start];
    let tail = &s[m.end..];
    if pre.ends_with(['和', '跟', '与']) && !tail.starts_with(['借', '学', '要']) {
        return Position::Together;
    }
    if pre.ends_with(['向', '从', '跟']) && any(tail, &["借", "拿", "学", "取", "接", "要"])
    {
        return Position::Source;
    }
    if pre
        .trim_end_matches(['了', '过', '我', '的'])
        .ends_with(['给', '替', '帮', '教', '为', '送', '托', '带', '让'])
    {
        return Position::Receiver;
    }
    if any(
        tail,
        &[
            "给我",
            "送我",
            "教我",
            "教会我",
            "教会了我",
            "教过我",
            "领我",
            "带我",
            "替我",
            "帮我",
            "告诉我",
            "寄我",
            "借我",
            "陪我",
            "领着我",
            "引我",
            "帮忙",
        ],
    ) {
        return Position::Source;
    }
    if any(
        tail,
        &[
            "我给他",
            "我给她",
            "给她买",
            "给他买",
            "我给这位",
            "我送她",
            "我送他",
            "我帮她",
            "我帮他",
            "我替她",
            "我替他",
            "我教他",
            "我教她",
        ],
    ) {
        return Position::Receiver;
    }
    if any(tail, &["和我", "跟我", "与我"]) {
        return Position::Together;
    }
    Position::Neutral
}

#[derive(Default)]
pub(super) struct Family {
    ask: Option<Role>,
    who: Position,
    own: bool,
    compare: bool,
    narrator: bool,
    reported: bool,
    possession: bool,
    pub(super) probes: Vec<&'static str>,
}
impl Family {
    pub(super) fn new(q: &str) -> Self {
        let Some(m) = mention(q) else {
            return Self::default();
        };
        let compare = any(
            q,
            &[
                "分别", "各自", "比较", "对比", "双方", "两个", "以及", "两位",
            ],
        ) || (any(q, &["和", "与", "一起", "还有", "或者", "还是"])
            && first(&q[m.end..]).is_some());
        let mut probes = Vec::new();
        if !compare {
            for &(role, words) in NAMES {
                if m.role.includes(role) {
                    probes.extend(words.iter().copied().filter(|w| !q.contains(w)));
                }
            }
        }
        let before = &q[..m.start];
        let tail = &q[m.end..];
        let own = !any(
            before,
            &[
                "邻居", "同事", "朋友", "同学", "他家", "她家", "别人", "老乡", "室友",
            ],
        );
        let mut who = position(q, m);
        if who == Position::Neutral && before.contains("我给") {
            who = Position::Receiver
        }
        if who == Position::Neutral
            && any(
                tail,
                &[
                    "的礼物",
                    "的生日礼",
                    "的寿礼",
                    "的生日礼物",
                    "收到的",
                    "得到的",
                    "买给",
                    "送给",
                ],
            )
        {
            who = Position::Receiver
        }
        Self {
            ask: Some(m.role),
            who,
            own,
            compare,
            probes,
            possession: tail.starts_with('的'),
            narrator: any(tail, &["说我", "讲我", "说的是我"]),
            reported: any(
                tail,
                &[
                    "说她",
                    "说他",
                    "提到她",
                    "提到他",
                    "她自己",
                    "他自己",
                    "说自己",
                ],
            ),
        }
    }
    pub(super) fn active(&self) -> bool {
        self.ask.is_some() && !self.compare
    }
    pub(super) fn concrete(&self) -> bool {
        self.active() && self.ask.is_some_and(|r| !r.broad())
    }
    pub(super) fn support(&self, s: &str) -> Option<(usize, usize)> {
        let r = self.ask.filter(|_| !self.compare)?;
        let m = mention(s)?;
        r.includes(m.role).then_some((m.start, m.end))
    }
    pub(super) fn score(&self, s: &str) -> i32 {
        let Some(want) = self.ask.filter(|_| !self.compare) else {
            return 0;
        };
        let Some(m) = mention(s) else {
            return if want.broad() { -18 } else { -22 };
        };
        let prefix = &s[..m.start];
        let other = any(
            prefix,
            &[
                "同事", "邻居", "朋友", "同学", "他家", "她家", "别人", "室友",
            ],
        );
        if !want.includes(m.role) {
            return if m.role.includes(want) { -4 } else { -30 };
        }
        let mut score = if want == m.role && !want.broad() {
            61
        } else {
            35
        };
        if self.own == other {
            score -= 50
        }
        let observed = position(s, m);
        if self.who != Position::Neutral {
            if observed == self.who {
                score += 28
            } else if observed != Position::Neutral {
                score -= 55
            }
        }
        if self.possession && self.who == Position::Neutral {
            let tail = &s[m.end..];
            if tail.starts_with('的') {
                score += 23
            }
            if any(
                tail,
                &[
                    "我的",
                    "帮我把",
                    "帮我拿",
                    "替我把",
                    "我自己",
                    "我那",
                    "我买的",
                ],
            ) {
                score -= 54
            }
        }
        if any(
            &s[m.end..],
            &[
                "的同事",
                "的朋友",
                "的同学",
                "的邻居",
                "的搭档",
                "的室友",
                "的同伴",
            ],
        ) {
            score -= 32
        }
        if self.reported || self.narrator {
            let head = &s[m.end..];
            if any(head, &["说我", "说的是我", "说的是我的", "说过我", "讲我"]) {
                score += if self.narrator { 34 } else { -62 }
            }
            if any(
                head,
                &[
                    "说她",
                    "说他",
                    "说自己",
                    "她自己",
                    "他自己",
                    "说过她",
                    "说过他",
                    "告诉我她",
                    "告诉我他",
                    "提到他",
                    "提到她",
                    "讲她",
                    "讲他",
                ],
            ) {
                score += if self.reported { 34 } else { -62 }
            }
        }
        score
    }
}
// The head of "X 的 Y" is not the subject if X and Y compose a
// different relative. Never collapse a comparison or infer a person's name.
pub(crate) fn relation_hint(q: &str) -> Option<&'static str> {
    let whole = mention(q)?;
    if whole.end == first(q)?.end || whole.role.broad() || first(&q[whole.end..]).is_some() {
        return None;
    }
    match whole.role {
        MothersMother => Some("外婆"),
        MothersFather => Some("外公"),
        Grandchild => None,
        role => NAMES
            .iter()
            .find(|(r, _)| *r == role)
            .map(|(_, words)| words[0]),
    }
}
// Only static language hints reach the system message. Avoid converting broad
// retrieval groups (e.g. relatives by marriage) to asserted identities.
fn kinship_rule(f: &Family) -> String {
    let Some(role) = f.ask.filter(|_| f.concrete()) else {
        return String::new();
    };
    let definition = match role {
        MothersMother => "妈妈的妈妈、外祖母、外婆、姥姥是同一亲属称谓。",
        MothersFather => "妈妈的爸爸、外祖父、外公、姥爷是同一亲属称谓。",
        Grandmother => "爸爸的妈妈即祖母、奶奶。",
        Grandfather => "爸爸的爸爸即祖父、爷爷。",
        FathersOlderBrother => "父亲的哥哥是伯父。",
        FathersYoungerBrother => "父亲的弟弟是叔叔。",
        FathersSister => "父亲的姐妹是姑姑。",
        MothersSister => "母亲的姐妹是姨妈。",
        MothersBrother => "母亲的兄弟是舅舅。",
        SistersBoy => "姐妹的儿子是外甥。",
        SistersGirl => "姐妹的女儿是外甥女。",
        BrothersBoy => "兄弟的儿子是侄子。",
        BrothersGirl => "兄弟的女儿是侄女。",
        BrotherWife => "哥哥的妻子是嫂子。",
        YoungerBrotherWife => "弟弟的妻子是弟媳。",
        SisterHusband => "姐姐的丈夫是姐夫。",
        YoungerSisterHusband => "妹妹的丈夫是妹夫。",
        _ => "",
    };
    let target = if definition.is_empty() {
        ""
    } else {
        NAMES
            .iter()
            .find(|(r, _)| *r == role)
            .map_or("", |(_, words)| words[0])
    };
    let specific = if target.is_empty() {
        String::new()
    } else {
        format!(
            "{definition}这一问的目标亲属是「{target}」，回答沿用原话对应的称呼或直接说所问的内容。"
        )
    };
    format!(
        "\n亲属关系以原话说话人为准。{specific}只答对应人物的动作和细节。不要把动作归给关系链中间的人，不列举其他人的信息。同名或同称呼仍须核对所属家庭和身份。"
    )
}

// Limit only supplemental snippets for a single, unambiguous question.
// Do not alter the retrieved list, correction records or the current thread.
pub(crate) fn reply_focus<'a>(
    q: &str,
    rows: &'a [&'a str],
) -> (std::borrow::Cow<'a, [&'a str]>, String) {
    use std::borrow::Cow;
    let f = Family::new(q);
    if f.ask.is_none() {
        return (super::clues::scene_focus(q, rows), String::new());
    }
    let rule = kinship_rule(&f);
    if rule.is_empty()
        || !f.own
        || f.reported
        || f.narrator
        || mention(q).is_some_and(|m| first(&q[m.end..]).is_some())
        || any(q, &["谁说", "转述", "纠正", "哪句", "原话", "他家", "她家"])
        || !rows.iter().any(|s| f.score(s) > 30)
    {
        return (Cow::Borrowed(rows), rule);
    }
    let keep = |s: &&str| {
        let Some(m) = mention(s) else { return true };
        f.ask == Some(m.role)
            || m.role.broad()
            || first(&s[m.end..]).is_some()
            || any(
                s,
                &[
                    "不是", "没有", "记错", "改成", "更正", "变更", "说过", "转告", "其实", "撤回",
                    "否认",
                ],
            )
    };
    (
        Cow::Owned(rows.iter().copied().filter(keep).collect()),
        rule,
    )
}

// Check only a plain personal reply that names the intermediate relative
// as the sole subject. No second generation, invented replacement or raw copy.
pub(crate) fn check_subject(q: &str, answer: String) -> String {
    let conflict = || -> Option<bool> {
        relation_hint(q)?;
        let f = Family::new(q);
        if !f.concrete()
            || !f.own
            || f.reported
            || f.narrator
            || any(
                q,
                &[
                    "比较",
                    "谁说",
                    "原话",
                    "关系",
                    "怎么称呼",
                    "是不是",
                    "转述",
                    "他家",
                    "她家",
                    "还是",
                    "分别",
                    "称谓",
                    "叫法",
                ],
            )
            || any(
                &answer,
                &[
                    "不是",
                    "没法",
                    "不确定",
                    "没有",
                    "无法",
                    "“",
                    "「",
                    "？",
                    "?",
                ],
            )
        {
            return None;
        }
        let intermediate = first(q)?;
        let stated = mention(&answer)?;
        let lead = answer[..stated.start].trim_matches([' ', '*', '，', ',', '。']);
        Some(
            stated.role == intermediate.role
                && Some(stated.role) != f.ask
                && first(&answer[stated.end..]).is_none()
                && matches!(
                    lead,
                    "" | "你" | "你的" | "你家" | "你家的" | "您" | "您的" | "您家" | "您家的"
                ),
        )
    };
    if conflict() == Some(true) {
        "这件事涉及哪位亲属，我没核对清楚。".into()
    } else {
        answer
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn no_intermediate_person_as_the_only_subject() {
        let q = "我爸的妈妈常用哪种笔？";
        assert!(super::check_subject(q, "你爸爸常用钢笔。".into()).contains("没核对"));
        for s in [
            "你奶奶常用钢笔。",
            "你爸爸的妈妈常用钢笔。",
            "你爸爸说你奶奶用钢笔。",
            "钢笔。",
        ] {
            assert_eq!(super::check_subject(q, s.into()), s);
        }
        assert_eq!(
            super::check_subject("爸爸和奶奶谁用钢笔？", "爸爸。".into()),
            "爸爸。"
        );
    }
    use super::*;
    #[test]
    fn reply_focus_respects_ambiguous_and_corrective_evidence() {
        let entries = [
            "妈妈在书店上班",
            "外婆在百货公司上班",
            "不是妈妈说的",
            "妈妈和舅舅上周回家",
        ];
        let (picked, rule) = reply_focus("我母亲的妈妈在哪工作", &entries);
        assert!(rule.contains("外婆"));
        assert_eq!(picked.as_ref(), &entries[1..]);
        for q in [
            "妈妈和姥姥在哪里工作",
            "我妈的爸爸在哪工作",
            "朋友的外婆在哪工作",
            "帮我查一下书店",
        ] {
            assert_eq!(reply_focus(q, &entries).0.as_ref(), &entries);
        }
    }
    #[test]
    fn collective_titles_compose_without_inventing_seniority() {
        for (q, relative) in [
            ("父亲的姐妹在哪上班", "姑姑"),
            ("老妈的兄弟有几位", "舅舅"),
            ("母亲的姐妹开的店", "姨妈"),
            ("我姐妹的儿子", "外甥"),
            ("我兄弟家的女儿", "侄女"),
        ] {
            assert_eq!(relation_hint(q), Some(relative), "{q}");
        }
        assert_eq!(relation_hint("爸爸的兄弟"), None);
        assert_eq!(relation_hint("我和我姐去跑步"), None);
        assert_eq!(relation_hint("兄弟公司的儿子"), None);
        assert_eq!(relation_hint("兄弟姐妹的孩子"), None);
        assert!(!Family::new("我妈的兄弟和舅妈分别从事什么工作").active());
    }
    #[test]
    fn ambiguous_people_are_not_merged() {
        let kinship_rule = |s| super::kinship_rule(&Family::new(s));
        let pair = Family::new("我的外公和爷爷分别在哪里上班");
        assert!(!pair.active());
        assert!(kinship_rule("我的外公和爷爷分别在哪里上班").is_empty());
        assert!(kinship_rule("新闻里说了什么").is_empty());
        let note = kinship_rule("我妈的爸爸最近去过哪家书店");
        assert!(note.contains("姥爷") && note.contains("外公") && !note.contains("书店"));
        assert!(note.contains("「外祖父」"));
        assert_eq!(relation_hint("我姐姐的儿子去哪了"), Some("外甥"));
        assert_eq!(relation_hint("亲戚的朋友"), None);
        assert_eq!(relation_hint("哥哥的车在哪儿"), None);
        assert_eq!(relation_hint("我妈的爸爸和我爸去哪了"), None);
        assert_eq!(note, kinship_rule("外祖父爱吃什么"));
        assert_eq!(pair.score("外公在镇上教书"), 0);
        assert!(Family::new("我儿子的女儿").score("孙女喜欢画画") > 0);
        assert!(
            Family::new("我送给小姨的是什么").score("我寄给小姨一套茶具")
                > Family::new("我送给小姨的是什么").score("小姨送我一套茶具")
        );
    }
    #[test]
    fn compound_and_single_references_are_distinct() {
        for (q, good, bad) in [
            (
                "老爸的母亲给我做了啥",
                "奶奶给我做了点心",
                "外婆给我做了点心",
            ),
            ("母亲的妹妹从事什么工作", "小姨在报社", "妹妹在电视台"),
            ("我妈妈的妹妹", "姨妈", "我妈妈"),
            ("我爸爸的哥哥", "伯父", "我爸爸"),
            ("谁教我书法，是哪位亲戚", "舅舅教我练字", "同事教我写字"),
            ("我妈说她想做什么", "妈妈说她要学外语", "妈妈说我想上课"),
            ("我的小孩念哪一班", "我女儿上了高一", "邻居家的孩子念初二"),
        ] {
            let f = Family::new(q);
            assert!(f.score(good) > f.score(bad), "{q}");
        }
    }
}
