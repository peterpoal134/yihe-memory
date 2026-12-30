//! Last-mile evidence checks, applied only inside the original authorization boundary.
//! No calls to a provider. No derived statements are written to the archive.
use super::{Admin, Fields, Original, h, picked, query_component};
use std::{fs, io::Write, path::Path};
fn has(s: &str, a: &[&str]) -> bool {
    a.iter().any(|w| s.contains(w))
}

#[derive(Clone, Copy)]
enum Attribute {
    Brand,
    Material,
    Price,
    Duration,
    Person,
    QuantityOfMoney,
}
pub(super) struct Intent<'a> {
    q: &'a str,
    field: Option<Attribute>,
    version: i8,
    link: bool,
}
fn number(s: &str) -> bool {
    s.chars()
        .any(|c| c.is_numeric() || "〇零一二三四五六七八九十百千万两".contains(c))
}
fn named(s: &str) -> bool {
    let n = s.chars().count();
    (2..=6).contains(&n)
        && s.chars().all(|c| c.is_alphanumeric())
        && !has(
            s,
            &[
                "谁",
                "什么",
                "哪个",
                "怎么",
                "我俩",
                "以前",
                "当时",
                "关于",
                "有没有",
                "记得",
                "哪里",
                "几时",
                "如何",
            ],
        )
}
fn clauses(s: &str) -> impl Iterator<Item = &str> {
    s.split(['。', '，', ',', '；', ';', '！', '？', '\n'])
        .map(str::trim)
        .filter(|t| !t.is_empty())
}
impl<'a> Intent<'a> {
    pub(super) fn new(q: &'a str) -> Self {
        let historical = has(
            q,
            &[
                "怎么问",
                "谁问",
                "谁提",
                "说过什么",
                "问过什么",
                "怎么说",
                "原话",
                "哪句",
                "问了什么",
                "说的什么",
            ],
        );
        let field = if historical {
            None
        } else if has(
            q,
            &[
                "什么牌子",
                "哪个牌子",
                "哪家品牌",
                "什么品牌",
                "品牌是什么",
                "哪个品牌",
            ],
        ) {
            Some(Attribute::Brand)
        } else if has(
            q,
            &[
                "什么材质",
                "哪种材料",
                "哪种纸",
                "什么纸",
                "材质是什么",
                "用的什么材料",
                "用什么面料",
            ],
        ) {
            Some(Attribute::Material)
        } else if has(
            q,
            &[
                "单价",
                "价格多少",
                "多少钱",
                "费用是多少",
                "学费多少",
                "花了多少",
                "启动资金",
                "造价多少",
            ],
        ) {
            Some(if q.contains("启动资金") {
                Attribute::QuantityOfMoney
            } else {
                Attribute::Price
            })
        } else if has(
            q,
            &[
                "买了多久",
                "用了多久",
                "买来多久",
                "多长时间了",
                "用了几年",
                "用了几个月",
                "买了几年",
            ],
        ) {
            Some(Attribute::Duration)
        } else if has(
            q,
            &["姓什么", "全名是", "叫什么全名", "叫什么名字", "哪位医生"],
        ) && has(
            q,
            &[
                "医生",
                "老师",
                "饲主",
                "负责人",
                "司机",
                "同事",
                "店员",
                "护士",
                "作者",
                "收件人",
                "联系人",
            ],
        ) {
            Some(Attribute::Person)
        } else {
            None
        };
        let old = has(
            q,
            &[
                "原先",
                "原定",
                "起初",
                "最初",
                "一开始",
                "最早",
                "原计划",
                "刚开始",
                "原本",
                "第一版",
            ],
        );
        let current = has(
            q,
            &[
                "目前",
                "最新",
                "最后",
                "最终",
                "现在",
                "如今",
                "改成了",
                "更正后",
                "当前",
            ],
        );
        let version = if has(
            q,
            &[
                "上一版",
                "倒数第二",
                "变更前",
                "上一次",
                "改之前",
                "分别",
                "先后",
                "顺序",
                "还是",
                "之前和",
            ],
        ) {
            0
        } else {
            current as i8 - old as i8
        };
        Self {
            q,
            field,
            version,
            link: has(
                q,
                &[
                    "谁", "给", "把", "向", "借", "收到", "从", "送", "提醒", "叮嘱", "告诉",
                    "推荐", "邀请", "寄", "转交", "交给",
                ],
            ),
        }
    }
    pub(super) fn version_query(&self) -> bool {
        self.version != 0
    }
    pub(super) fn constrained(&self) -> bool {
        self.field.is_some()
    }
    pub(super) fn permits(&self, body: &str) -> bool {
        let Some(k) = self.field else { return true };
        clauses(body).any(|s| {
            if s.ends_with(['吗', '呢', '么', '？', '?'])
                || has(
                    s,
                    &[
                        "什么牌子",
                        "多少钱",
                        "不知道",
                        "没有说",
                        "不确定",
                        "没说明",
                        "不记得",
                        "哪种纸",
                        "姓什么",
                        "没写",
                        "忘了",
                        "暂不清楚",
                    ],
                )
            {
                return false;
            }
            match k {
                Attribute::Brand => {
                    has(
                        s,
                        &["牌子", "品牌", "厂商", "出品", "牌的", "牌产品", "制造商"],
                    ) || s.contains("的")
                        && s.chars().filter(char::is_ascii_alphabetic).count() >= 2
                }
                Attribute::Material => {
                    has(
                        s,
                        &[
                            "材质",
                            "材料",
                            "面料",
                            "棉",
                            "丝绸",
                            "羊毛",
                            "塑料",
                            "金属",
                            "玻璃",
                            "木制",
                            "木质",
                            "陶瓷",
                            "纸张",
                            "铜版",
                            "牛皮纸",
                            "卡纸",
                            "胶版",
                            "宣纸",
                            "纸印",
                            "印刷纸",
                            "涂布",
                            "再生纸",
                            "硫酸纸",
                            "相纸",
                            "哑粉",
                        ],
                    ) || s.ends_with('纸')
                }
                Attribute::Duration => {
                    number(s)
                        && has(
                            s,
                            &["天", "周", "星期", "月", "年", "小时", "分钟", "日", "礼拜"],
                        )
                        || has(
                            s,
                            &[
                                "去年",
                                "前年",
                                "上个月",
                                "上周",
                                "刚买",
                                "昨天",
                                "前天",
                                "半年",
                                "半个月",
                            ],
                        )
                }
                Attribute::Price | Attribute::QuantityOfMoney => {
                    if !number(s)
                        || !has(
                            s,
                            &[
                                "¥", "￥", "元", "块", "钱", "角", "美元", "金", "价", "费用",
                                "预算", "花了", "万", "亿",
                            ],
                        )
                    {
                        return false;
                    }
                    let focus = [
                        "启动", "开店", "创业", "开办", "筹资", "起步", "投入", "资金", "投资",
                    ];
                    (!matches!(k, Attribute::QuantityOfMoney) || has(body, &focus))
                        && (!self.q.contains("单价")
                            || has(
                                body,
                                &[
                                    "单价", "每", "一个", "一份", "一斤", "售价", "卖价", "每件",
                                    "一盒", "一张",
                                ],
                            ))
                }
                Attribute::Person => [
                    "医生",
                    "老师",
                    "饲主",
                    "负责人",
                    "司机",
                    "同事",
                    "店员",
                    "护士",
                    "作者",
                    "收件人",
                    "联系人",
                ]
                .iter()
                .any(|t| {
                    self.q.contains(t)
                        && s.split_once(t).is_some_and(|(l, r)| {
                            has(r, &["姓", "叫", "是", "名字", "名为"])
                                || l.chars()
                                    .last()
                                    .is_some_and(|c| c >= '一' && !"这那的个找请位了问".contains(c))
                        })
                }),
            }
        })
    }
    // Use explicit source and receiver markers. Avoid guessing the direction of
    // an isolated "借", ambiguous pronouns, negations or reported speech.
    pub(super) fn direction(&self, body: &str) -> i8 {
        if !self.link || self.q.len() > 768 || body.len() > 2048 {
            return 0;
        }
        let mut result = 0;
        for s in clauses(body).take(8) {
            if has(
                s,
                &[
                    "不是", "没有", "没给", "听说", "据说", "假如", "如果", "并未", "是否", "打算",
                    "可能", "也许",
                ],
            ) {
                continue;
            }
            let mut arms = None;
            for sep in [
                "提醒",
                "叮嘱",
                "通知",
                "邀请",
                "告诉",
                "委托",
                "拜托",
                "向",
                "从",
                "给",
                "寄给",
                "转交给",
                "送给",
                "交给",
            ] {
                let Some((l, r)) = s.split_once(sep) else {
                    continue;
                };
                let l = l
                    .split(['把', '将'])
                    .next()
                    .unwrap_or(l)
                    .trim_start_matches("后来");
                if !named(l) || !self.q.contains(l) {
                    continue;
                }
                let Some(b) = r
                    .char_indices()
                    .map(|(i, c)| &r[..i + c.len_utf8()])
                    .take(6)
                    .filter(|b| named(b) && self.q.contains(b) && *b != l)
                    .last()
                else {
                    continue;
                };
                let reverse = matches!(sep, "向" | "从");
                arms = Some((l, b, reverse));
                break;
            }
            let Some((a, b, rev)) = arms else { continue };
            for q in clauses(self.q) {
                let (Some(x), Some(y)) = (q.find(a), q.find(b)) else {
                    continue;
                };
                if x == y || q.matches(a).count() != 1 || q.matches(b).count() != 1 {
                    continue;
                }
                let middle = if x < y {
                    q.get(x + a.len()..y)
                } else {
                    q.get(y + b.len()..x)
                };
                let Some(m) = middle else { continue };
                let recv = has(m, &["从", "向", "收到", "接到", "被", "收了", "收下", "找"]);
                let give = has(
                    m,
                    &[
                        "给", "告诉", "提醒", "叮嘱", "通知", "邀", "拜托", "委托", "赠", "送",
                        "寄", "转交",
                    ],
                );
                if recv == give {
                    continue;
                }
                let v = if (x < y) ^ rev ^ recv { 1 } else { -1 };
                if result != 0 && result != v {
                    return 0;
                }
                result = v;
            }
        }
        result
    }
    // Rerank a bounded set. Compare changed versions only in one conversation
    // with a shared concrete anchor and no competing subject/attribute.
    pub(super) fn order(&self, rows: &mut [&Original]) {
        let limit = rows.len().min(12);
        let rows = &mut rows[..limit];
        if rows.len() < 2 {
            return;
        }
        if self.link && self.q.chars().any(|c| ('一'..='龥').contains(&c)) {
            rows.sort_by_cached_key(|r| std::cmp::Reverse(self.direction(&r.text)));
        }
        if self.version == 0 || rows[0].text.len() > 2048 {
            return;
        }
        let first = rows[0];
        let group = first.derivation_group();
        if group.is_none() {
            return;
        }
        let mut anchors = Vec::new();
        for section in clauses(self.q) {
            let cs: Vec<_> = section.chars().take(96).collect();
            for part in cs.windows(3) {
                let word = String::from_iter(part);
                if first.text.contains(&word)
                    && !has(
                        &word,
                        &[
                            "现在",
                            "当时",
                            "记得",
                            "哪个",
                            "最初",
                            "原先",
                            "什么",
                            "时候",
                            "一开始",
                            "是多少",
                            "在哪里",
                            "后来",
                            "怎么",
                            "最后",
                            "最早",
                            "之前",
                            "我们",
                            "我俩",
                            "可以",
                            "以前",
                        ],
                    )
                {
                    anchors.push(word);
                }
                if anchors.len() >= 24 {
                    break;
                }
            }
        }
        let doubles: Vec<String> = clauses(self.q)
            .flat_map(|c| {
                c.chars()
                    .take(96)
                    .collect::<Vec<_>>()
                    .windows(2)
                    .map(String::from_iter)
                    .collect::<Vec<_>>()
            })
            .filter(|x| {
                first.text.contains(x)
                    && !has(
                        x,
                        &[
                            "我", "你", "是", "了", "的", "在哪", "哪里", "最后", "最初", "现在",
                            "原先", "时候", "当时", "什么", "以前", "之前", "还是", "后来", "怎么",
                            "刚才", "一下",
                        ],
                    )
            })
            .take(32)
            .collect();
        if anchors.is_empty() && doubles.len() < 2 {
            return;
        }
        let update = |t: &str| {
            has(
                t,
                &[
                    "改为",
                    "改成",
                    "变成",
                    "改到",
                    "改约",
                    "换成",
                    "改放",
                    "换到",
                    "调整",
                    "挪到",
                    "挪位置",
                    "改叫",
                    "重新定",
                    "不再",
                    "更正",
                    "现改",
                    "改在",
                    "换了",
                    "调整为",
                    "后来改",
                    "现在是",
                    "改用",
                ],
            )
        };
        let explicit = |t: &str| {
            has(
                t,
                &[
                    "打算", "原先", "原定", "计划", "准备", "约的", "预约", "原来", "当初", "先放",
                    "说好",
                ],
            )
        };
        let mut selected = 0;
        for (i, r) in rows.iter().enumerate().skip(1) {
            if r.role != first.role
                || r.channel != first.channel
                || r.text.len() > 2048
                || r.derivation_group() != group
                || r.recorded_at_ms == 0
                || first.recorded_at_ms == 0
                || r.text.trim_end().ends_with(['?', '？'])
                || has(
                    &r.text,
                    &[
                        "据说",
                        "要不要",
                        "可能",
                        "听说",
                        "也许",
                        "说不准",
                        "好像",
                        "假如",
                        "如果",
                        "是否",
                        "没定",
                    ],
                )
                || !(anchors.iter().any(|w| r.text.contains(w))
                    || doubles
                        .iter()
                        .filter(|w| r.text.contains(w.as_str()))
                        .take(2)
                        .count()
                        == 2)
                || self.direction(&r.text) != self.direction(&first.text)
            {
                continue;
            }
            let (before, after) = if (first.recorded_at_ms, first.archive_order)
                < (r.recorded_at_ms, r.archive_order)
            {
                (first, *r)
            } else {
                (*r, first)
            };
            if !update(&after.text) || !(explicit(&before.text) || update(&before.text)) {
                continue;
            }
            let diverges =
                |keys: &[&str]| has(self.q, keys) && has(&first.text, keys) && !has(&r.text, keys);
            if diverges(&["时间", "几点", "上午", "下午", "晚上", "周", "星期"])
                || diverges(&["上限", "费用", "预算", "价格", "多少钱", "元"])
                || diverges(&["颜色", "红色", "蓝色", "绿色"])
            {
                continue;
            }
            let current = rows[selected];
            let cmp = (r.recorded_at_ms, r.archive_order)
                .cmp(&(current.recorded_at_ms, current.archive_order));
            if (self.version < 0 && cmp.is_lt()) || (self.version > 0 && cmp.is_gt()) {
                selected = i
            }
        }
        rows[..=selected].rotate_right(1)
    }
}

// Votes are explicit console actions. Store only keyed associations under the
// current OS account; they cannot grant access or fetch a previously hidden row.
#[derive(Clone, Default)]
pub(super) struct Votes(Vec<(String, i8)>);
const FILE: &str = "recall-quality-v1.dpapi";
fn hash(scope: &str, q: &str, id: &str) -> Option<String> {
    crate::history_projection::BodyHash::sha256(&format!(
        "{scope}\0{}\0{id}",
        crate::evidence::normalize(q)
    ))
    .ok()
    .map(|h| h.hex())
}
impl Votes {
    pub(super) fn active(&self) -> bool {
        !self.0.is_empty()
    }
    pub(super) fn load(root: &Path) -> Result<Self, ()> {
        let f = root.join(FILE);
        if !f.try_exists().map_err(|_| ())? {
            return Ok(Self::default());
        }
        if fs::metadata(&f).map_err(|_| ())?.len() > 512 * 1024 {
            return Err(());
        }
        let data = crate::dpapi::unprotect(&fs::read(f).map_err(|_| ())?).map_err(|_| ())?;
        let mut rows = Vec::new();
        for line in std::str::from_utf8(&data)
            .map_err(|_| ())?
            .strip_prefix("v1\n")
            .ok_or(())?
            .lines()
        {
            if line.len() != 65
                || !line.is_ascii()
                || !line[1..].bytes().all(|b| b.is_ascii_hexdigit())
                || rows.len() >= 4096
            {
                return Err(());
            }
            rows.push((
                line[1..].to_owned(),
                match &line[..1] {
                    "+" => 1,
                    "-" => -1,
                    _ => return Err(()),
                },
            ));
        }
        Ok(Self(rows))
    }
    fn persist(&self, root: &Path) -> Result<(), ()> {
        let mut plaintext = String::from("v1\n");
        for (k, v) in &self.0 {
            plaintext.push(if *v == 1 { '+' } else { '-' });
            plaintext.push_str(k);
            plaintext.push('\n')
        }
        let sealed = crate::dpapi::protect(plaintext.as_bytes()).map_err(|_| ())?;
        let tmp = root.join(format!(
            "feedback-{}.tmp",
            crate::session::random_token().map_err(|_| ())?
        ));
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|_| ())?;
        let saved = f.write_all(&sealed).and_then(|_| f.sync_all());
        drop(f);
        if saved
            .and_then(|_| fs::rename(&tmp, root.join(FILE)))
            .is_err()
        {
            let _ = fs::remove_file(tmp);
            return Err(());
        }
        Ok(())
    }
    pub(super) fn get(&self, scope: &str, q: &str, id: &str) -> i8 {
        if self.0.is_empty() {
            return 0;
        }
        hash(scope, q, id)
            .and_then(|k| self.0.iter().rev().find(|p| p.0 == k).map(|p| p.1))
            .unwrap_or(0)
    }
}
pub(super) fn record(a: &mut Admin, f: &Fields) -> Result<String, String> {
    let (scope, q, id) = (picked(f, "scope"), picked(f, "q").trim(), picked(f, "id"));
    if q.is_empty()
        || q.len() > 1024
        || q.chars().any(char::is_control)
        || !a.source_usable(scope, id, q)
        || a.history_restricted_sources(scope, q).contains(id)
    {
        return Err("原话已不可用或查询无效".into());
    }
    let key = hash(scope, q, id).ok_or("无法标记")?;
    let mut next = Votes::load(&a.root).map_err(|_| "反馈文件不可读，原记录保持不变")?;
    let score = match picked(f, "vote") {
        "up" => 1,
        "down" => -1,
        "reset" => 0,
        _ => return Err("请选择反馈".into()),
    };
    next.0.retain(|(k, _)| k != &key);
    if score != 0 {
        next.0.push((key, score))
    }
    if next.0.len() > 4096 {
        next.0.remove(0);
    }
    next.persist(&a.root).map_err(|_| "未能保存反馈")?;
    a.votes = next;
    let engine = match picked(f, "engine") {
        "lexical" => "lexical",
        "hybrid" => "hybrid",
        _ => "default",
    };
    Ok(format!(
        "/recall?scope={}&q={}&engine={engine}",
        query_component(scope),
        query_component(q)
    ))
}
pub(super) fn controls(a: &Admin, scope: &str, q: &str, id: &str, engine: &str) -> String {
    if q.is_empty() {
        return String::new();
    }
    let label = match a.votes.get(scope, q, id) {
        1 => "已标有用",
        -1 => "已标无关",
        _ => "调整本问题的结果顺序",
    };
    format!(
        r#"<form class="mc-vote" method="post" action="/recall-feedback"><input type="hidden" name="scope" value="{}"><input type="hidden" name="id" value="{}"><input type="hidden" name="q" value="{}"><input type="hidden" name="engine" value="{}"><small>{label}</small><button name="vote" value="up">有用</button><button name="vote" value="down">无关</button><button name="vote" value="reset">撤销标记</button></form>"#,
        h(scope),
        h(id),
        h(q),
        h(engine)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(t: &str, i: u64, room: &str) -> Original {
        Original {
            id: format!("e{i}"),
            when: 0,
            recorded_at_ms: 2000 + i,
            archive_order: i,
            channel: "QQ".into(),
            role: "用户".into(),
            text: t.into(),
            external: Some(format!(r#"["QQ","sender","{room}","{i}","用户"]"#)),
        }
    }
    #[test]
    fn explicit_action_direction_and_reversed_question() {
        for (q, t, b) in [
            (
                "沈华收到陈芳寄来的书是什么",
                "陈芳给沈华寄了一本书",
                "沈华给陈芳寄来一本书",
            ),
            (
                "邓老师提醒唐师傅做什么",
                "邓老师叮嘱唐师傅带伞",
                "唐师傅叮嘱邓老师带茶",
            ),
            (
                "陈浩从孔彦那里借了什么",
                "陈浩向孔彦借了行李箱",
                "孔彦向陈浩借了录像机",
            ),
        ] {
            let ask = Intent::new(q);
            assert_eq!(ask.direction(t), 1, "{t}");
            assert_eq!(ask.direction(b), -1, "{b}");
        }
        assert_eq!(
            Intent::new("陈浩与孔彦的对话").direction("陈浩向孔彦借过东西"),
            0
        );
        assert_eq!(
            Intent::new("陈浩从孔彦借了什么").direction("陈浩没有向孔彦借过东西"),
            0
        );
    }
    #[test]
    fn distinct_event_versions() {
        let x = row("年会接待处原定在南楼。", 1, "red");
        let y = row("年会接待处改到西楼。", 2, "red");
        let z = row("年会接待处改到北楼。", 3, "green");
        let mut list = vec![&x, &z, &y];
        Intent::new("年会接待处最终在哪里").order(&mut list);
        assert_eq!(list[0].id, "e2");
        Intent::new("年会接待处原定在哪里").order(&mut list);
        assert_eq!(list[0].id, "e1");
    }
    #[test]
    fn explicit_attribute_not_just_a_topic() {
        for (q, no, yes) in [
            ("手册用什么纸", "手册印好四百本", "手册使用哑粉纸"),
            ("耳机买了多久", "耳机放在桌上", "耳机买了三个月"),
            ("门票多少钱", "门票周五取", "门票每人五十元"),
            ("该找的医生姓什么", "这是诊疗时间", "王医生明天到"),
            ("外套什么材质", "试了三件外套", "外套为纯棉"),
        ] {
            let n = Intent::new(q);
            assert!(!n.permits(no), "{no}");
            assert!(n.permits(yes), "{yes}")
        }
    }
    #[cfg(windows)]
    #[test]
    fn vote_is_local_to_a_query_and_scope() {
        let root = std::env::temp_dir().join(format!(
            "yihe-qa-{}",
            crate::session::random_token().unwrap()
        ));
        fs::create_dir(&root).unwrap();
        let mut v = Votes::default();
        v.0.push((hash("a", "车库在哪里", "reference").unwrap(), 1));
        v.persist(&root).unwrap();
        let w = Votes::load(&root).unwrap();
        assert_eq!(w.get("a", "车库在哪里？", "reference"), 1);
        assert_eq!(w.get("b", "车库在哪里", "reference"), 0);
        assert_eq!(w.get("a", "车库在哪里", "other"), 0);
        assert_eq!(w.get("a", "车库原来在哪里", "reference"), 0);
        let blob = fs::read(root.join(FILE)).unwrap();
        assert!(!String::from_utf8_lossy(&blob).contains("车库"));
        fs::write(root.join(FILE), b"broken").unwrap();
        assert!(Votes::load(&root).is_err());
        fs::remove_file(root.join(FILE)).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
