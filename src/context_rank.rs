//! Soft evidence for reranking a bounded, already authorized candidate set.
//! These features never grant access and do not override identifier conflicts.
#[path = "event_rank.rs"]
mod event_rank;
use super::lexical_rank::Match;
pub(crate) use event_rank::Crowd;
#[derive(Clone, Copy, Debug)]
pub(crate) enum Signal {
    Word,
    Verified,
    Vector(f32),
}
impl Signal {
    pub(crate) fn tie(self) -> i32 {
        match self {
            Self::Word => 0,
            Self::Verified => 100001,
            Self::Vector(v) => (100000. * v) as i32,
        }
    }
    /// Preserve the score gap between neighbours instead of a reciprocal
    /// rank cliff. Penalties are bounded and never veto an exact match.
    pub(crate) fn base(self, score: u16, pairs: u8, body: &str, crowd: &Crowd) -> i32 {
        let lexical = if score == 0 {
            0
        } else {
            4 + i32::from(score.min(32))
        };
        let dense = match self {
            Self::Verified => 25,
            Self::Word => 0,
            Self::Vector(v) => ((v - 0.52) * 300.0).round().clamp(5.0, 122.0) as i32,
        };
        let penalty = if score >= 1000 || pairs > 0 || !matches!(self,Self::Vector(v) if v<=0.88) {
            0
        } else {
            crowd.penalty(body)
        };
        lexical + dense - penalty
    }
}

fn has(s: &str, f: &[&str]) -> bool {
    f.iter().any(|v| s.contains(v))
}
fn han(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{9fff}')
}
fn nonempty(s: &str) -> bool {
    !s.is_empty() && s.chars().count() >= 2
}
const EXCLUSIVE: &[&[&[&str]]] = &[
    &[
        &[
            "在家",
            "家里",
            "住处",
            "在我这里",
            "我这里",
            "我家",
            "家中",
            "家用",
            "住宅",
            "家里的",
            "自家",
            "我们家",
            "客厅",
            "卧室",
        ],
        &[
            "办公室",
            "单位",
            "在办公室",
            "公司",
            "工作室",
            "在岗",
            "工位",
        ],
        &["教室", "学校", "校内", "校外", "教学楼"],
    ],
    &[
        &[
            "小猫",
            "只猫",
            "的猫",
            "养猫",
            "猫儿",
            "猫的",
            "家猫",
            "猫咪",
            "养的猫",
            "猫粮",
            "猫砂",
            "猫看病",
            "幼猫",
            "猫罐",
            "猫不",
            "宠物猫",
        ],
        &[
            "小狗",
            "只狗",
            "的狗",
            "养狗",
            "狗的",
            "狗狗",
            "家犬",
            "养的狗",
            "狗粮",
            "幼犬",
            "爱犬",
        ],
        &["兔子", "家兔"],
        &["仓鼠", "豚鼠"],
    ],
    &[
        &["孩子", "小朋友", "儿童", "小孩", "宝宝", "小孩儿"],
        &["大人", "成人", "成年人"],
    ],
    &[
        &[
            "去程",
            "去的时候",
            "出发时",
            "去时",
            "去的路",
            "去那一程",
            "去的那一程",
            "去那程",
            "去的一程",
            "往程",
            "来时",
            "前往",
        ],
        &[
            "回程",
            "回来的时候",
            "返程",
            "回来的路",
            "回来的那一程",
            "回来那一程",
            "回那一程",
            "返回时",
            "返家",
            "回来时",
            "回去时",
            "回时",
        ],
    ],
    &[
        &["周六", "星期六", "礼拜六"],
        &["周日", "星期天", "星期日", "礼拜天"],
        &["周一", "星期一", "礼拜一"],
        &["周二", "星期二", "礼拜二"],
        &["周三", "星期三", "礼拜三"],
        &["周四", "星期四", "礼拜四"],
        &["周五", "星期五", "礼拜五"],
    ],
    &[
        &[
            "周末",
            "双休",
            "周六",
            "周日",
            "星期六",
            "星期日",
            "礼拜天",
            "星期天",
            "休息日",
        ],
        &["工作日", "周一到周五", "上班日"],
    ],
    &[
        &["上周", "上星期", "上礼拜"],
        &["本周", "本星期", "这周", "这星期"],
        &["下周", "下星期", "下礼拜"],
    ],
    &[&["户外", "室外", "露天", "野外"], &["室内", "屋里", "屋内"]],
    &[
        &["晴天", "晴朗", "出太阳"],
        &["雨天", "下雨", "雨季", "雨里"],
        &["雪天", "下雪", "雪地"],
    ],
    &[
        &["咖啡热", "热的", "热饮", "加热", "热水", "温热"],
        &["冷饮", "冰的", "冷的", "冰咖啡", "冷水", "凉的"],
    ],
    &[
        &["客厅", "起居室"],
        &["卧室", "卧房", "卧床", "寝室"],
        &["书房"],
        &["厨房", "灶台"],
        &["卫生间", "浴室", "洗手间"],
    ],
    &[
        &["定期每周", "每周", "每星期", "一周一次"],
        &["每月", "每个月", "一个月一次"],
        &["每年", "每一年", "一年一次"],
        &["每日", "每天", "天天", "一天一次"],
    ],
    &[&["入职", "上岗", "报到入职"], &["离职", "辞职", "退职"]],
    &[
        &["新买", "新款", "新装", "新版", "新的"],
        &["原先的", "旧的", "旧版", "老款", "旧款", "原装"],
    ],
    &[&["白天", "日间"], &["夜间", "夜晚", "夜里"]],
    &[
        &["前天"],
        &["昨天", "昨日"],
        &["今天", "今日"],
        &["明天", "明日"],
        &["后天"],
    ],
    &[&["去年", "上年"], &["今年", "本年"], &["明年", "下一年"]],
    &[
        &[
            "上午", "早上", "早晨", "清早", "早间", "早起", "清晨", "早餐",
        ],
        &["中午", "午间", "午休", "午餐"],
        &["下午", "午后"],
        &[
            "晚上", "傍晚", "晚间", "天黑", "夜里", "夜间", "睡前", "晚饭",
        ],
    ],
    &[
        &["本人", "我自己", "我个人", "我用的"],
        &["同事", "同学", "朋友的", "别人", "邻居"],
    ],
];
const RELATED: &[&[&str]] = &[
    &["差旅", "外地办公", "出差", "公出", "公务旅行"],
    &[
        "开支", "花销", "费用", "报销", "账单", "账本", "支出", "花费", "记账",
    ],
    &["网络套餐", "网络费", "上网费", "网费", "宽带", "网络服务"],
    &["续期", "续费", "到期", "交费", "缴费", "付费", "交钱"],
    &["给水", "补水", "灌溉", "补充水分"],
    &["植物", "绿植", "盆景", "盆栽", "花草", "花卉"],
    &[
        "检查身体",
        "看病",
        "诊治",
        "诊所",
        "医院",
        "看医生",
        "就诊",
        "身体不舒服",
        "生病",
    ],
    &["过敏", "忌口", "不能吃", "避开", "禁忌", "不耐受"],
    &["投递", "寄回", "寄到", "邮寄", "寄出", "快递", "寄件"],
    &["家电", "电源", "没电", "停电", "断电", "供电"],
    &["见面", "会合", "会面", "碰头", "聚会", "见到", "汇合"],
    &["合同", "协议", "条款", "合约"],
    &["签署", "签字", "签名", "签订"],
    &["交付", "验收", "交货", "发货", "交接"],
    &["预算", "限额", "上限", "额度"],
    &["保修", "质保", "维修期"],
    &["预约", "挂号", "预订", "订位", "约定"],
    &["报到", "签到", "登记", "注册"],
    &["订票", "机票", "票务", "车票"],
    &["住处", "酒店", "宾馆", "住宿", "旅馆", "民宿"],
    &["通勤", "上班", "下班", "上下班"],
    &["照相", "拍照", "摄影", "相机"],
    &["文档", "文件", "资料", "文献"],
    &["骑行", "单车", "自行车", "脚踏车"],
    &["配送", "送货", "送到", "运费", "邮费"],
    &["交通工具", "公交", "地铁", "汽车", "动车", "乘车"],
    &["保养", "护理", "维护", "养护"],
    &["日期", "什么时候", "何时", "哪天", "哪日", "几号"],
    &["时长", "多久", "几小时", "多长时间", "多少分钟"],
    &["联系方式", "联系电话", "电话", "手机号码"],
    &["失物", "落在", "丢失", "忘拿", "遗失"],
    &["培训", "课程", "上课", "学习", "报名"],
];
#[derive(Default)]
pub struct Context {
    groups: Vec<(usize, usize)>,
    topics: Vec<usize>,
    entities: Vec<String>,
    phrases: Vec<String>,
    personal: bool,
    frame: event_rank::Frame,
    when: bool,
    where_: bool,
}
fn chars2(s: &str) -> Option<String> {
    let start = s.char_indices().rev().nth(1)?.0;
    let pair = &s[start..];
    (pair.chars().all(han)
        && !pair.contains([
            '的', '哪', '个', '在', '有', '和', '了', '是', '谁', '那', '这', '该', '到', '说',
            '从', '查', '问', '买', '我', '你', '他', '她',
        ]))
    .then(|| pair.to_owned())
}
pub(crate) fn labels(q: &str) -> Vec<String> {
    let mut labels = Vec::new();
    for suffix in [
        "项目", "小组", "计划", "团队", "小区", "大厦", "型号", "工程", "小队", "小学", "校区",
        "套餐", "分店", "设备", "订单",
    ] {
        for (i, _) in q.match_indices(suffix) {
            if let Some(mut name) = chars2(&q[..i]) {
                if matches!(
                    name.as_str(),
                    "之前"
                        | "关于"
                        | "这个"
                        | "那个"
                        | "哪个"
                        | "上次"
                        | "负责"
                        | "当前"
                        | "所有"
                        | "最新"
                        | "一个"
                        | "我们"
                        | "网络"
                        | "工作"
                        | "手机"
                        | "我的"
                        | "交付"
                ) {
                    continue;
                }
                name.push_str(suffix);
                labels.push(name)
            }
        }
    }
    labels
}
impl Context {
    pub fn new(q: &str) -> Self {
        let mut c = Self::default();
        for (index, group) in EXCLUSIVE.iter().enumerate() {
            let mut selected = group.iter().enumerate().filter(|(_, v)| has(q, v));
            if let Some((j, _)) = selected.next()
                && selected.next().is_none()
            {
                c.groups.push((index, j))
            }
        }
        c.topics.extend(
            RELATED
                .iter()
                .enumerate()
                .filter_map(|(i, t)| has(q, t).then_some(i)),
        );
        c.entities = labels(q);
        // Longer uninterrupted overlap distinguishes a qualified noun from a
        // common head noun without a dictionary of specific names or products.
        let mut content = q.to_lowercase();
        for w in [
            "你还记得",
            "我记得",
            "时候",
            "的时候",
            "什么时间",
            "哪种",
            "那件",
            "那台",
            "那位",
            "那只",
            "我平时",
            "我通常",
            "我经常",
            "我一般",
            "我习惯",
            "我每次",
            "我常常",
            "告诉我",
            "我想知道",
            "在哪里",
            "在哪儿",
            "什么时候",
            "请问",
            "为什么",
            "放在",
            "是怎么",
            "怎么说",
            "的内容",
            "当时",
            "是不是",
            "有没有",
            "哪一个",
            "什么",
            "这个",
            "那个",
            "上次",
            "现在",
            "之前",
            "最近",
            "说过",
            "到底",
        ] {
            content = content.replace(w, " ");
        }
        for w in content
            .split(|c: char| !c.is_alphanumeric() || "你的我把了是和与跟还有呢吗".contains(c))
        {
            let chars = w.chars().take(36).collect::<Vec<_>>();
            for len in (3..=6).rev() {
                for piece in chars.windows(len) {
                    if c.phrases.len() < 72 {
                        c.phrases.push(piece.iter().collect())
                    }
                }
            }
        }
        for (i, ch) in q.char_indices() {
            if !matches!(ch, '阿' | '小' | '老') {
                continue;
            }
            let mut it = q[i..].chars();
            it.next();
            let Some(second) = it.next() else { continue };
            if !han(second) {
                continue;
            }
            let name = &q[i..i + ch.len_utf8() + second.len_utf8()];
            if matches!(
                name,
                "小时"
                    | "小组"
                    | "小区"
                    | "小朋"
                    | "小孩"
                    | "小狗"
                    | "小猫"
                    | "小队"
                    | "小车"
                    | "小名"
                    | "小学"
                    | "老师"
                    | "老板"
                    | "老爸"
                    | "老妈"
                    | "老人"
                    | "老家"
                    | "老公"
                    | "老婆"
                    | "老相"
                    | "小心"
            ) {
                continue;
            }
            let context = &q[..i];
            let tail = &q[i + name.len()..];
            if i == 0
                || context.ends_with([
                    '跟', '和', '给', '与', '问', '找', '向', '从', '托', '把', '替', '帮', '对',
                    '是', '让', '说', '、', '，',
                ])
                || tail.starts_with(['说', '的', '提', '问', '回', '讲', '告', '确'])
            {
                c.entities.push(name.to_owned())
            }
        }
        c.personal = q.contains('我')
            || has(
                q,
                &[
                    "我的",
                    "我自己",
                    "我家",
                    "我用",
                    "我给",
                    "我去",
                    "我每",
                    "家里",
                    "最爱",
                ],
            );
        c.when = has(
            q,
            &[
                "哪天",
                "哪一日",
                "几号",
                "哪年",
                "哪月",
                "几月",
                "什么时候",
                "何时",
                "几点",
                "哪晚",
                "哪一天",
                "多长时间",
                "多久",
            ],
        );
        c.where_ = has(
            q,
            &[
                "哪里",
                "在哪",
                "放哪",
                "去哪",
                "哪儿",
                "收哪",
                "藏哪",
                "哪家",
                "哪个地方",
                "什么地方",
            ],
        );
        c.frame = event_rank::Frame::new(q);
        c
    }
    // Use ordinal features only, never treat these values as probabilities.
    pub fn affinity(&self, s: &str, role: &str) -> i32 {
        let mut score = 0;
        let shared = self
            .phrases
            .iter()
            .filter(|t| s.contains(t.as_str()))
            .map(|t| t.chars().count())
            .max()
            .unwrap_or_default();
        score += (shared.saturating_sub(2) * 9) as i32;
        for &(i, j) in &self.groups {
            let g = EXCLUSIVE[i];
            if has(s, g[j]) {
                score += 27
            } else if g.iter().any(|v| has(s, v)) {
                score -= 54
            }
        }
        for &i in &self.topics {
            if has(s, RELATED[i]) {
                score += 12
            }
        }
        for key in &self.entities {
            if nonempty(key) && s.contains(key) {
                score += 42
            }
        }
        if self.personal
            && has(
                s,
                &[
                    "我家",
                    "我们家",
                    "我用",
                    "我给",
                    "我喜欢",
                    "我每",
                    "我的",
                    "我去",
                ],
            )
        {
            score += 7
        }
        if self.personal
            && has(
                s,
                &[
                    "朋友的",
                    "同事的",
                    "邻居",
                    "别人",
                    "朋友家",
                    "朋友说",
                    "同学的",
                ],
            )
        {
            score -= 38
        }
        if self.when
            && (has(
                s,
                &[
                    "星期", "周一", "周二", "周三", "周四", "周五", "周六", "周日", "礼拜", "月份",
                    "小时", "分钟", "月底", "月初", "每天", "每晚", "年底", "下旬", "早上", "晚上",
                ],
            ) || s
                .match_indices(['年', '月', '日', '号', '点', '时', '分', '天', '秒'])
                .any(|(at, _)| {
                    s[..at].ends_with(|c: char| {
                        c.is_ascii_digit() || "一二三四五六七八九十半两".contains(c)
                    })
                }))
        {
            score += 12
        }
        if self.where_
            && has(
                s,
                &[
                    "放在", "位于", "放进", "收在", "收进", "挂在", "留在", "藏在", "存放", "收到",
                    "保管", "柜子", "门口", "楼上", "楼下", "抽屉", "医院", "诊所", "背包", "在家",
                ],
            )
        {
            score += 6
        }
        score.clamp(-72, 120) + self.frame.affinity(s, role)
    }
    /// Two unrelated revisions cannot globally disable semantic ranking.
    /// The shared span must refer to the query and contain the same entities.
    pub fn same_focus(&self, query: &super::Query, a: &str, b: &str) -> bool {
        if !query.cues.compatible(a, b)
            || self.groups.iter().any(|&(i, j)| {
                let g = EXCLUSIVE[i];
                let conflicts = |s: &str| !has(s, g[j]) && g.iter().any(|other| has(s, other));
                (has(a, g[j]) && conflicts(b)) || (has(b, g[j]) && conflicts(a))
            })
        {
            return false;
        }
        if self.entities.iter().any(|x| a.contains(x) != b.contains(x)) {
            return false;
        }
        if self.frame.incompatible(a, b) {
            return false;
        }
        let common = self
            .phrases
            .iter()
            .filter(|v| a.contains(*v))
            .map(|v| v.chars().count())
            .max()
            .unwrap_or(0);
        if query
            .subject
            .as_ref()
            .is_some_and(|subject| a.contains(subject) != b.contains(subject))
        {
            return false;
        }
        // An update may scatter words of a formerly contiguous phrase.
        // Require the queried subject first, then look for shared anchors
        // or at least two independent concepts, never just a changed date.
        let shared = |w: &str| a.contains(w) && b.contains(w);
        // One isolated shared word is not enough to revise a more
        // specific subject. Preserve short questions and alternatives
        // phrased using more than one independently matching concept.
        let content = |w: &str| {
            w.chars().count() == 2
                && !w.contains([
                    '的', '了', '是', '我', '你', '时', '间', '期', '点', '位', '置', '前', '后',
                    '到', '在', '有', '天',
                ])
                && !matches!(
                    w,
                    "项目"
                        | "计划"
                        | "变更"
                        | "小组"
                        | "喜欢"
                        | "负责"
                        | "合约"
                        | "合同"
                        | "确认"
                        | "样品"
                )
        };
        let concept = query
            .aliases
            .0
            .iter()
            .filter(|g| super::hits(a, g) && super::hits(b, g))
            .take(2)
            .count()
            >= 2;
        if concept {
            return true;
        }
        let terms = query
            .terms
            .0
            .iter()
            .map(|(w, _)| w.as_str())
            .filter(|w| content(w) && a.contains(w));
        let mut count = 0;
        let mut omitted = false;
        for word in terms {
            if b.contains(word) {
                count += 1;
                if count >= 2 {
                    return true;
                }
            } else {
                omitted = true;
            }
        }
        if !omitted && query.anchors.iter().any(|w| shared(w)) {
            return true;
        }
        if common == 0 {
            return false;
        }
        self.phrases
            .iter()
            .filter(|v| v.chars().count() == common && a.contains(*v))
            .all(|v| b.contains(v))
    }
    pub(crate) fn opposing_participants(&self, first: &str, other: &str) -> bool {
        self.frame.opposite(first, other)
    }
    pub fn for_timeline(&self, body: &str, role: &str) -> i32 {
        self.frame.affinity(body, role)
    }
    pub fn fit(&self, query: &super::Query, s: &str, role: &str) -> i32 {
        let mut value = self.affinity(s, role);
        if s.len() <= 2048 {
            value += query.cues.bonus(s) + query.cues.family.score(s);
            if self.personal
                && !query.cues.family.active()
                && ["同学", "朋友", "同事", "邻居", "别人", "室友"]
                    .iter()
                    .any(|x| s.starts_with(x) && !query.q.contains(x))
            {
                value -= 32
            }
        }
        value
    }
    pub fn priority(
        &self,
        query: &super::Query,
        row: &super::Original,
        m: Match,
        signal: Signal,
        paired: bool,
        crowd: &Crowd,
    ) -> (bool, u8, i32) {
        let s = row.text.as_str();
        let fit = self.fit(query, s, &row.role);
        let rank = fit
            + if paired {
                // Soft lexical hints should not drown a strong paraphrase.
                // Keep structured matches, exact keys and temporal order intact.
                let semantic = match signal {
                    Signal::Vector(v)
                        if !query.cues.family.active()
                            && !(query.earliest || query.latest || query.previous)
                            && self.entities.is_empty()
                            && m.pairs == 0
                            && m.score < 1000 =>
                    {
                        ((v - 0.60) * 620.0).round().clamp(0.0, 145.0) as i32
                    }
                    _ => 0,
                };
                signal.base(m.score, m.pairs, s, crowd) + semantic
            } else {
                i32::from(m.score.min(18))
            };
        (m.score >= 1000, m.pairs, rank)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn single_field_in_a_different_revision_does_not_override_the_subject() {
        let q = "那台旧手机该买哪种配件";
        let c = Context::new(q);
        let query = super::super::Query::new(q);
        assert!(!c.same_focus(&query, "我的手机用红色配件", "南区上月取消配件"));
        assert!(c.same_focus(&query, "我的手机用红色配件", "后来手机改用绿色配件"));
    }
    #[test]
    fn separates_same_thing_by_owner_slot_and_direction() {
        for (q, a, b) in [
            (
                "家里的保险什么时候到期",
                "我家今年九月到期。",
                "办公室保险明年三月到期。",
            ),
            (
                "阿岚确认青云项目交付日了吗",
                "阿岚确认青云项目十月发货",
                "阿兰确认星河项目十月发货",
            ),
            ("回程的车票是周几", "星期三回程", "去程的车票是周五"),
            ("我上次说过的出差费用", "我个人的差旅账单", "家里的支出复核"),
        ] {
            let c = Context::new(q);
            assert!(c.affinity(a, "用户") > c.affinity(b, "用户"), "{q}")
        }
    }
}
