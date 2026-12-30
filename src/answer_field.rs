//! A topic hit is not evidence of a requested value. This is a read-time
//! filter shared by the keyword, semantic, fact, and external memory lanes.
#[derive(Debug, Clone)]
pub(crate) struct Need {
    field: String,
    object: String,
    kind: Kind,
}
#[derive(Debug, Clone, Copy)]
enum Kind {
    Payment,
    Calendar(&'static str),
    Number(&'static str),
    Location,
    Hue,
    Phone,
    Named,
}
const TARGETS: &[&str] = &[
    "序列号",
    "座位号",
    "车厢号",
    "房间号",
    "门牌号",
    "工位号",
    "订单号",
    "追踪号",
    "航班号",
    "票号",
    "桌号",
    "编号",
    "席位",
    "页码",
    "邮编",
    "学号",
    "容量",
    "焦距",
    "度数",
    "距离",
    "长度",
    "身高",
    "体重",
    "金额",
    "预算",
    "单价",
    "价格",
    "电压",
    "频率",
    "温度",
    "功率",
    "重量",
    "速度",
    "尺寸",
    "色温",
    "海拔",
    "宽度",
    "高度",
    "转速",
    "分辨率",
    "厚度",
    "直径",
    "时长",
    "票价",
    "续航",
    "面积",
    "总价",
    "深度",
];
const UNITS: &[&str] = &[
    "毫米",
    "厘米",
    "千米",
    "公里",
    "公斤",
    "千克",
    "毫升",
    "分钟",
    "小时",
    "毫秒",
    "平方米",
    "度电",
    "万元",
    "瓦特",
    "英寸",
    "赫兹",
    "像素",
    "美金",
    "美元",
    "元钱",
    "个月",
    "gb",
    "mb",
    "mm",
    "cm",
    "kg",
    "km",
    "瓦",
    "米",
    "升",
    "斤",
    "克",
    "秒",
    "元",
    "岁",
];
fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}
fn has(s: &str, terms: &[&str]) -> bool {
    terms.iter().any(|t| s.contains(t))
}
fn num(c: char) -> bool {
    c.is_ascii_digit() || "０１２３４５６７８９一二三四五六七八九十百千万零两〇半".contains(c)
}
fn location(s: &str) -> bool {
    [
        "放在",
        "存放",
        "在",
        "放进",
        "放到了",
        "放到",
        "收进",
        "搁在",
        "留在",
        "挂在",
        "藏在",
        "位于",
        "保存在",
        "保管",
        "移到",
        "放回",
        "交给",
        "放入",
        "收在",
        "搬到",
        "放了",
        "放置",
        "：",
        ":",
        "存在",
    ]
    .iter()
    .any(|t| {
        s.split_once(t).is_some_and(|(_, v)| {
            !v.trim_matches(['了', '的', '呢']).is_empty()
                && !has(v, &["哪里", "哪儿", "不明", "未知", "不清楚"])
        })
    })
}
// Bind a color to a noun or its predicate, not a color word elsewhere in the clause.
fn describes_color(s: &str, object: &str) -> bool {
    let s = s.trim_end_matches(['。', '！', '!', ';', '；']);
    let color = |v: &str| {
        !v.is_empty()
            && v.chars().count() <= 7
            && !has(
                v,
                &[
                    "颜色", "角色", "色调", "本色", "没", "不", "吗", "什么", "好像", "应该",
                    "可能", "猜", "是否", "或者", "还是", "里", "装", "放", "旁边", "其他", "另外",
                ],
            )
            && !has(
                v,
                &[
                    "交给", "送给", "递给", "给了", "归还", "寄给", "借给", "拿给", "转给", "由",
                    "叫", "姓名", "称为", "名字", "付给",
                ],
            )
            && !(v.chars().count() == 2 && v.starts_with(['小', '阿', '老', '姓']))
            && (v.ends_with("色")
                || v.ends_with([
                    '红', '蓝', '黄', '绿', '紫', '橙', '黑', '白', '灰', '棕', '褐', '粉', '青',
                    '银', '金',
                ]))
    };
    s.match_indices(object).any(|(i, _)| {
        let before = s[..i].trim_end_matches('的');
        let after = s[i + object.len()..].trim_end_matches(['的', '了', '呀', '呢']);
        let before_color = before
            .split([
                '是', '个', '有', '了', '的', '把', '那', '这', '用', '只', '张', '台', '辆', '：',
                ':',
            ])
            .next_back()
            .unwrap_or("");
        if color(before_color) && !has(before, &["不是", "没用", "猜", "可能", "好像"]) {
            return true;
        }
        let mut tail = after;
        for w in [
            "的", "颜色", "配色", "当时", "原来", "现在", "已经", "就是", "是", "为", "刷成",
            "漆成", "涂成", "：", ":", "了",
        ] {
            tail = tail.strip_prefix(w).unwrap_or(tail)
        }
        color(tail)
            && !has(
                tail,
                &[
                    "上", "中", "外", "内", "和", "旁", "有", "下", "边", "让", "换", "拿", "盖子",
                    "把手",
                ],
            )
    })
}
pub(super) fn attribute_suffix(s: &str) -> Option<&'static str> {
    TARGETS.iter().copied().find(|word| s.ends_with(word))
}

fn attr_object(prefix: &str) -> String {
    let mut v = prefix
        .rsplit(['，', ',', '。', '？', '?', '：', ':'])
        .next()
        .unwrap_or("")
        .trim_end_matches(['的', '是']);
    v = super::event_frame::object(v);
    if v.starts_with(['《', '“', '「', '【', '『']) && v.ends_with(['》', '”', '」', '】', '』'])
    {
        return v.to_owned();
    }
    if let Some((_, last)) = v.rsplit_once('的') {
        v = last
    }
    for p in [
        "你还记得",
        "记不记得",
        "请问",
        "我之前",
        "之前",
        "我说过",
        "我说",
        "我的",
        "那个",
        "那台",
        "那把",
        "这台",
        "一台",
        "请查",
        "一下",
        "我",
        "你",
    ] {
        v = v.strip_prefix(p).unwrap_or(v)
    }
    v.to_owned()
}
fn cash_amount(s: &str) -> bool {
    if has(s, &["免费", "零元", "免单", "没花钱", "不收费", "无需付费"]) {
        return true;
    }
    let mut last = 0;
    for (i, c) in s.char_indices() {
        if !num(c) || i < last {
            continue;
        }
        let run = &s[i..];
        let end = run
            .char_indices()
            .find(|(_, d)| !num(*d) && !matches!(d, '.' | '点' | '．'))
            .map_or(run.len(), |(pos, _)| pos);
        last = i + end;
        let tail = &s[last..];
        let prefix = s[..i].trim_end_matches([
            '约', '了', '是', '为', '共', '计', '：', ':', '要', '大', '概', '花',
        ]);
        if tail.starts_with("块钱")
            || tail.starts_with("块整")
            || (tail.starts_with('块') && !tail.starts_with("块板") && !tail.starts_with("块地"))
            || [
                "元",
                "圆",
                "美元",
                "人民币",
                "欧元",
                "英镑",
                "港币",
                "美金",
                "日元",
            ]
            .iter()
            .any(|x| tail.starts_with(x))
            || (!tail.starts_with([
                '月', '号', '日', '个', '人', '天', '次', '件', '年', '点', '时', '张', '份', '台',
                '箱',
            ]) && [
                "￥", "¥", "$", "€", "价格", "定价", "预算", "花费", "支付", "总价", "开销",
                "单价", "费用", "总计", "付款", "成本", "金额", "实付", "花了", "买成", "收费",
                "售价", "标价",
            ]
            .iter()
            .any(|m| prefix.ends_with(m) || s[..i].ends_with(m)))
        {
            return true;
        }
    }
    false
}
fn temporal(s: &str, mode: &str) -> bool {
    let mut month = false;
    let mut day = false;
    let mut time = false;
    for (i, c) in s.char_indices() {
        if i > 0 && s[..i].ends_with(num) {
            match c {
                '月' => month = true,
                '号' | '日' => day = true,
                '时' | '点' => time = true,
                _ => {}
            }
        }
    }
    month |= has(
        s,
        &[
            "下月",
            "上月",
            "本月",
            "这个月",
            "下个月",
            "当月",
            "正月",
            "腊月",
        ],
    );
    day |= has(
        s,
        &[
            "今天", "明天", "昨日", "昨天", "后天", "前天", "星期", "周一", "周二", "周三", "周四",
            "周五", "周六", "周日", "礼拜", "月底", "月初", "周末", "明早", "明晚", "今晚", "每天",
        ],
    );
    time |= s
        .match_indices([':', '：'])
        .any(|(i, c)| s[..i].ends_with(num) && s[i + c.len()..].starts_with(num));
    match mode {
        "month" => month,
        "day" => day,
        "clock" => time,
        _ => false,
    }
}
fn subject_hint(p: &str) -> String {
    let mut s = p.trim_end_matches(['是', '有', '要', '的', '为', '了', '共', '用']);
    for _ in 0..4 {
        let prev = s;
        for v in [
            "一共",
            "总计",
            "购买",
            "需要",
            "买了",
            "花费",
            "总共",
            "花",
            "花了",
            "付",
            "支付",
            "价值",
            "价格",
            "票价",
            "多少钱",
            "售价",
            "收费",
            "成本",
            "开销",
            "预算",
            "单价",
            "费用",
            "总价",
            "实付",
            "价格为",
            "大概",
            "金额",
            "一共花费",
            "总金额",
        ] {
            if let Some(x) = s.strip_suffix(v) {
                s = x.trim_end_matches(['的', '是', '了', '共', '要', '有']);
                break;
            }
        }
        if prev == s {
            break;
        }
    }
    let object = attr_object(s);
    [
        "买了台",
        "买了个",
        "买了",
        "购买",
        "支付",
        "新买的",
        "买一台",
        "这台",
        "那台",
    ]
    .into_iter()
    .find_map(|p| object.strip_prefix(p))
    .unwrap_or(&object)
    .to_owned()
}
fn asks_value(q: &str) -> Option<Need> {
    if has(
        q,
        &[
            "如果",
            "可能",
            "建议",
            "划算",
            "预计",
            "一般要",
            "你认为",
            "怎么算",
            "怎么计算",
            "大约需要",
            "怎么选",
            "一般卖",
            "要不要",
            "能否",
            "假如",
            "大约要",
            "估计",
            "请估",
            "应该",
            "猜一猜",
        ],
    ) {
        return None;
    }
    let labels = super::context_rank::labels(q);
    let bind = labels.first().cloned().unwrap_or_default();
    for key in [
        "多少钱",
        "多少元",
        "几块钱",
        "多少块钱",
        "多少块",
        "售价多少",
        "单价多少",
        "总价多少",
        "价格多少",
        "花费多少",
        "成本多少",
        "实付多少",
        "花了多少",
        "支付了多少",
        "用了多少钱",
        "费用多少",
    ] {
        if let Some(left) = q.strip_suffix(key) {
            let object = subject_hint(left);
            if bind.is_empty() && object.chars().count() < 2 {
                return None;
            }
            return Some(Need {
                field: bind,
                object,
                kind: Kind::Payment,
            });
        }
    }
    let kind = if has(q, &["几月份", "哪个月", "哪一月", "几月"])
        && !has(q, &["哪天", "几号", "哪一天", "几月几日"])
    {
        "month"
    } else if has(
        q,
        &["哪天", "哪一天", "周几", "星期几", "几月几日", "哪一日"],
    ) {
        "day"
    } else if has(
        q,
        &[
            "几点钟",
            "是几点",
            "几点出发",
            "几点开始",
            "几点结束",
            "几点到",
        ],
    ) {
        "clock"
    } else {
        return None;
    };
    // Restrict only when the question is for a definite event or named object.
    if bind.is_empty()
        && !has(
            q,
            &[
                "交付",
                "验收",
                "交货",
                "预约",
                "预订",
                "出发",
                "结束",
                "发车",
                "到达",
                "会议",
                "开会",
                "见面",
                "抵达",
                "举办",
                "出差",
                "付款",
                "缴费",
                "费用",
                "到期",
                "支付",
                "开始",
                "开工",
                "续费",
                "报到",
                "发货",
                "交租",
                "签约",
                "合同",
                "发薪",
                "开学",
                "关门",
                "开门",
                "交钱",
                "交下一年",
                "哪天去",
                "哪天回",
            ],
        )
    {
        return None;
    }
    Some(Need {
        field: bind,
        object: String::new(),
        kind: Kind::Calendar(kind),
    })
}

impl Need {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let q = clean(text);
        let q = q.trim_end_matches([
            '?', '？', '!', '！', '。', '呀', '啊', '呢', '来', '着', '吗',
        ]);
        // Do not filter a request for what somebody asked, an instruction,
        // disambiguation, an open description or a multi-part recollection.
        if q.len() > 512
            || has(
                q,
                &[
                    "原话",
                    "那句话",
                    "我问",
                    "你问",
                    "怎么说",
                    "谁问",
                    "提到过",
                    "有没有说",
                    "我之前说",
                    "是否说",
                    "还说",
                    "还是",
                    "建议",
                    "提起",
                    "举例",
                    "举个例子",
                    "当时说",
                    "什么关系",
                    "我让你",
                    "要求你",
                    "怎么回答",
                    "我提醒",
                    "我当时问",
                    "我当时有",
                    "说的是",
                    "问过你",
                    "吗，",
                    "？",
                    "?",
                ],
            )
        {
            return None;
        }
        if super::event_frame::coordinated(q) {
            return None;
        }
        if let Some((object, field)) = super::event_frame::named_field(q) {
            return Some(Self {
                kind: Kind::Named,
                field,
                object,
            });
        }
        if ["手机号", "手机号码", "电话号码", "联系电话", "座机号码"]
            .iter()
            .any(|k| {
                ["多少", "是多少", "是什么", "是多少号", "几号"]
                    .iter()
                    .any(|s| q.strip_suffix(s).is_some_and(|prefix| prefix.ends_with(k)))
            })
        {
            return Some(Self {
                field: String::new(),
                object: String::new(),
                kind: Kind::Phone,
            });
        }
        if let Some(v) = asks_value(q) {
            return Some(v);
        }
        for marker in ["什么颜色", "哪种颜色", "啥颜色", "什么色", "什么配色"] {
            if let Some(p) = q.strip_suffix(marker) {
                let mut noun = p;
                for verbs in [
                    &[
                        "漆成",
                        "涂成",
                        "刷成",
                        "选择了",
                        "选用",
                        "用了",
                        "选了",
                        "定成",
                        "确定为",
                        "定为",
                        "采用了",
                        "选的是",
                    ][..],
                    &["最后", "最终", "起初", "最初", "原来", "现在"],
                    &["定稿", "设计稿", "成稿"],
                ] {
                    noun = verbs
                        .iter()
                        .find_map(|k| noun.strip_suffix(k))
                        .unwrap_or(noun);
                }
                let object = attr_object(noun);
                if object.chars().count() >= 2
                    && !has(
                        &object,
                        &[
                            "喜欢", "偏好", "推荐", "觉得", "适合", "想要", "想选", "最好", "建议",
                        ],
                    )
                {
                    return Some(Self {
                        field: String::new(),
                        object,
                        kind: Kind::Hue,
                    });
                }
            }
        }
        for marker in [
            "保存在哪里",
            "存放在哪里",
            "收在哪里",
            "放在哪里",
            "放在哪儿",
            "放在哪",
            "藏在哪里",
            "记在哪里",
            "存在哪儿",
            "在哪里",
            "在哪儿",
            "放哪儿了",
            "放哪了",
            "在哪",
            "放哪儿",
        ] {
            if let Some(p) = q.strip_suffix(marker) {
                let object = attr_object(p.trim_end_matches(['都', '又', '放', '藏', '存', '收']));
                // Concrete possession questions only. Locations of events and
                // paraphrases of a purpose use the regular lexical/semantic path.
                if object.chars().count() >= 2
                    && !has(
                        &object,
                        &[
                            "它", "什么", "怎么", "安排", "告诉", "找找", "准备", "希望", "觉得",
                            "帮忙", "建议",
                        ],
                    )
                    && ([
                        "钥匙",
                        "密钥",
                        "口令",
                        "密码",
                        "证件",
                        "合同",
                        "文件",
                        "档案",
                        "票据",
                        "证书",
                        "副本",
                        "凭据",
                        "相册",
                        "收据",
                        "发票",
                        "说明书",
                        "协议",
                        "图纸",
                        "雨伞",
                        "水杯",
                        "充电器",
                        "相机",
                        "耳机",
                        "手册",
                    ]
                    .iter()
                    .any(|x| object.ends_with(x))
                        || (p.contains('的')
                            && p.rsplit_once('的').is_some_and(|(_, name)| {
                                (2..=12).contains(&name.chars().count())
                                    && !has(
                                        name,
                                        &[
                                            "地点",
                                            "时间",
                                            "位置",
                                            "地址",
                                            "地方",
                                            "方向",
                                            "上哪",
                                            "存放点",
                                            "想法",
                                            "念头",
                                            "灵感",
                                            "观点",
                                            "配送地",
                                            "收件地",
                                            "收货地",
                                            "寄件地",
                                            "会合点",
                                            "集合点",
                                            "终点",
                                            "起点",
                                            "接头点",
                                            "目的地",
                                            "出发点",
                                            "碰头点",
                                            "聚会点",
                                            "换乘点",
                                            "集合地",
                                            "哪儿",
                                            "哪里",
                                            "安排",
                                            "会场",
                                            "路线",
                                            "工具",
                                            "物品",
                                            "用品",
                                            "东西",
                                        ],
                                    )
                            })))
                {
                    return Some(Self {
                        field: String::new(),
                        object,
                        kind: Kind::Location,
                    });
                }
            }
        }
        if let Some((left, tail)) = q.rsplit_once("多少").or_else(|| q.rsplit_once("几")) {
            let unit = UNITS.iter().copied().find(|u| tail == *u).unwrap_or("");
            let prefix =
                left.trim_end_matches(['有', '是', '为', '共', '了', '要', '值', '用', '约', '大']);
            let field = TARGETS
                .iter()
                .copied()
                .find(|t| prefix.ends_with(t))
                .unwrap_or("");
            if field.is_empty() && unit.is_empty() {
                // An explicit subject-property pair can carry a previously
                // unseen numeric attribute. Do not infer one from a loose verb.
                if tail.is_empty()
                    && let Some((object, field)) = super::event_frame::measured_property(q)
                {
                    return Some(Self {
                        field,
                        object,
                        kind: Kind::Number(""),
                    });
                }
                return None;
            }
            let object = attr_object(prefix.strip_suffix(field).unwrap_or(prefix));
            return Some(Self {
                field: field.into(),
                object,
                kind: Kind::Number(unit),
            });
        }
        for marker in ["是几号", "是几排", "是什么", "是啥", "是多少号", "几号"] {
            if let Some(p) = q.strip_suffix(marker)
                && let Some(t) = TARGETS.iter().copied().find(|t| p.ends_with(t))
            {
                return Some(Self {
                    field: t.into(),
                    object: attr_object(p.strip_suffix(t)?),
                    kind: Kind::Number(""),
                });
            }
        }
        None
    }
    /// The search UI can show an approximate match even if the literal
    /// subject cannot be aligned. Identifying the same entity alone says
    /// nothing about a missing typed value.
    pub(crate) fn lead_permitted(&self, body: &str) -> bool {
        let s = clean(body);
        match self.kind {
            Kind::Phone | Kind::Calendar(_) | Kind::Payment | Kind::Number(_) => false,
            Kind::Named => {
                // A lexical subject match with a different role is a hard
                // negative. For a paraphrase with no exact subject only a
                // labelled discovery lead is permitted, never a direct value.
                (!self.field.is_empty() && super::event_frame::supports_name(&s, &self.field))
                    || (!self.object.is_empty() && !s.contains(&self.object))
            }
            Kind::Hue | Kind::Location => self.field.is_empty() || s.contains(&self.field),
        }
    }

    pub(crate) fn permits(&self, text: &str) -> bool {
        let value = clean(text);
        value
            .split_inclusive(['。', '！', '!', '？', '?', '；', ';', '\n'])
            .any(|sentence| {
                if sentence.ends_with(['?', '？'])
                    || has(
                        sentence,
                        &[
                            "不知道",
                            "没提到",
                            "尚未",
                            "没写",
                            "未提供",
                            "不确定",
                            "没有说",
                            "未说明",
                            "保密",
                            "待定",
                            "未知",
                            "待确认",
                            "假设",
                            "如果",
                            "要不要",
                            "是否",
                            "什么颜色",
                            "哪里",
                            "哪儿",
                            "多少",
                        ],
                    )
                {
                    return false;
                }
                let clauses = sentence.split(['，', ',']);
                clauses.into_iter().any(|s| {
                    let target = &self.object;
                    let subject = target.chars().count();
                    let matched = subject < 2
                        || s.contains(target)
                        || super::event_frame::leading_adverb(target)
                            .is_some_and(|rest| s.contains(rest))
                        || (subject > 2
                            && target
                                .char_indices()
                                .rev()
                                .nth(1)
                                .is_some_and(|(i, _)| s.contains(&target[i..])));
                    match self.kind {
                        Kind::Named => {
                            s.contains(target) && super::event_frame::supports_name(s, &self.field)
                        }
                        Kind::Payment => {
                            let subject_ok = if self.field.is_empty() {
                                (matched && (subject <= 2 || s.contains(target) || subject > 5))
                                    || super::Aliases::equivalent_term(target, s)
                            } else {
                                s.contains(&self.field)
                            };
                            subject_ok && cash_amount(s)
                        }
                        Kind::Calendar(mode) => {
                            (self.field.is_empty() || s.contains(&self.field)) && temporal(s, mode)
                        }
                        Kind::Number(unit) => {
                            if !matched && subject <= 6 {
                                return false;
                            }
                            if !self.field.is_empty() {
                                if let Some((_, after)) = s.rsplit_once(&self.field) {
                                    let part: String = after.chars().take(20).collect();
                                    if part.chars().any(num)
                                        && !has(
                                            &part,
                                            &[
                                                "没有",
                                                "不是",
                                                "无记录",
                                                "不详",
                                                "未定",
                                                "不清楚",
                                                "未填",
                                                "其他",
                                            ],
                                        )
                                        && !TARGETS.iter().any(|t| {
                                            part.split(num).next().unwrap_or("").contains(t)
                                        })
                                    {
                                        return true;
                                    }
                                }
                                if (unit.is_empty() || !matched)
                                    && !(matched
                                        && self.field.ends_with("位号")
                                        && s.contains('排')
                                        && s.contains('座')
                                        && s.chars().any(num))
                                {
                                    return false;
                                }
                                if unit.is_empty() {
                                    return true;
                                }
                            }
                            !unit.is_empty()
                                && s.match_indices(unit).any(|(i, _)| s[..i].ends_with(num))
                                && (self.field.is_empty()
                                    || matched
                                        && !TARGETS
                                            .iter()
                                            .any(|other| *other != self.field && s.contains(other)))
                        }
                        Kind::Phone => {
                            has(s, &["电话", "手机", "座机", "联系", "拨打", "号码", "致电"])
                                && s.split(|c: char| {
                                    !c.is_ascii_digit()
                                        && !"０１２３４５６７８９-+()（）".contains(c)
                                })
                                .any(|piece| {
                                    (5..=16).contains(&piece.chars().filter(|c| num(*c)).count())
                                })
                        }
                        Kind::Hue => matched && describes_color(s, target),
                        Kind::Location => {
                            if subject >= 4
                                && !s.contains(target)
                                && [
                                    "东楼",
                                    "西楼",
                                    "南楼",
                                    "北楼",
                                    "东门",
                                    "西门",
                                    "南门",
                                    "北门",
                                    "前台",
                                    "一楼",
                                    "二楼",
                                    "三楼",
                                    "厨房",
                                    "卧室",
                                    "客厅",
                                    "车库",
                                    "仓库",
                                    "办公室",
                                    "书房",
                                ]
                                .iter()
                                .any(|p| target.starts_with(p) && !s.contains(p))
                            {
                                return false;
                            }
                            if !location(s) {
                                return false;
                            }
                            if matched {
                                return true;
                            }
                            // Preserve storage paraphrases when the subject is a description.
                            // Never substitute the location of a parent for its requested part.
                            subject >= 5
                                && has(
                                    s,
                                    &[
                                        "放在", "藏在", "挂在", "收在", "收进", "放回", "存放",
                                        "搬到", "移到",
                                    ],
                                )
                                && ![
                                    "钥匙",
                                    "密钥",
                                    "口令",
                                    "密码",
                                    "证件",
                                    "合同",
                                    "文件",
                                    "档案",
                                    "票据",
                                    "证书",
                                    "副本",
                                    "凭据",
                                    "相册",
                                    "收据",
                                    "发票",
                                    "说明书",
                                    "协议",
                                    "图纸",
                                    "手册",
                                ]
                                .iter()
                                .any(|k| target.ends_with(k))
                        }
                    }
                })
            })
    }
}
#[cfg(test)]
mod test {
    use super::*;
    #[test]
    fn numeric_attribute_and_revision_field_need_the_asked_value() {
        let eye = Need::parse("眼镜度数是多少").unwrap();
        assert!(!eye.permits("眼镜放在二楼"));
        assert!(eye.permits("眼镜度数是三百度"));
        let phone = Need::parse("讲座主办方的联系电话是多少？").unwrap();
        assert!(!phone.permits("讲座主办方工号是123456"));
        assert!(phone.permits("联系电话是010-00000000"));
        let hue = Need::parse("外套最后选了什么颜色").unwrap();
        assert!(hue.permits("外套最后选择深蓝色"));
        assert!(!hue.permits("外套口袋里放着白色的钥匙"));
    }
    #[test]
    fn handoff_to_a_person_is_not_a_color() {
        let n = Need::parse("围巾是什么颜色？").unwrap();
        assert!(!n.permits("围巾交给了小白。"));
        assert!(n.permits("围巾是乳白色。"));
        assert!(Need::parse("傍晚徒步团的集合点在哪？").is_none());
    }
    #[test]
    fn color_belongs_to_the_object_not_its_contents() {
        let n = Need::parse("我工作室的背包是什么颜色？").unwrap();
        for x in [
            "背包里装着蓝莓。",
            "背包里有红色的耳机。",
            "背包放在绿色的柜子旁。",
            "背包的把手是褐色。",
            "背包的颜色我不清楚。",
            "背包应该是红色。",
            "背包里装有金属餐具。",
        ] {
            assert!(!n.permits(x), "{x}")
        }
        for x in [
            "背包是深蓝色的。",
            "我那个黑色的背包还在楼上。",
            "背包的颜色是青灰色。",
            "背包：橙色。",
        ] {
            assert!(n.permits(x), "{x}")
        }
    }
    #[test]
    fn relation_required_not_just_a_nearby_number() {
        for (q, bad, good) in [
            (
                "烤箱的额定功率是多少瓦？",
                "烤箱的温度为 210 度。",
                "烤箱的额定功率为 1200 瓦。",
            ),
            (
                "二号展厅的票价是多少？",
                "二号展厅周六开放，票价不知道。",
                "二号展厅票价 60 元",
            ),
            (
                "仓库的门牌号是多少？",
                "仓库有9人，门牌号还没写。",
                "仓库门牌号是A12",
            ),
            (
                "展品柜钥匙在哪里？",
                "展品柜在礼堂入口。",
                "展品柜钥匙放在前台",
            ),
            (
                "同事的合同在哪里？",
                "同事在会议室等签字。",
                "同事的合同放在蓝柜",
            ),
            (
                "天文镜的镜头焦距是多少毫米？",
                "天文镜的镜头直径是40毫米。",
                "天文镜的镜头焦距是50毫米。",
            ),
            ("我的书架是什么颜色？", "书架在客厅门口。", "书架是胡桃木色"),
        ] {
            let n = Need::parse(q).unwrap();
            assert!(!n.permits(bad), "{q}");
            assert!(n.permits(good), "{q}")
        }
        assert!(Need::parse("你喜欢什么颜色？").is_none());
        assert!(Need::parse("我之前说的相机的原话是什么？").is_none());
    }
}

#[cfg(test)]
mod additional_evidence_checks {
    use super::*;
    #[test]
    fn evidence_for_amount_is_not_an_id_or_date() {
        for (q, yes, no) in [
            (
                "青云项目的设备总共花了多少钱？",
                "青云项目的设备花了五百元。",
                "青云项目的设备在5月20号到货。",
            ),
            (
                "这台咖啡机的价格多少？",
                "咖啡机卖了1299元。",
                "咖啡杯售价79元。",
            ),
            (
                "春雨项目交付是哪天？",
                "春雨项目在三月九日交付。",
                "暮云项目在三月九日交付。",
            ),
            (
                "蓝湾项目合同几月份到期？",
                "蓝湾项目合同六月到期。",
                "蓝湾项目签约编号625。",
            ),
            (
                "白沙项目实付多少？",
                "白沙项目实付4200。",
                "白沙项目实付还待定。",
            ),
            (
                "青云项目一共多少钱？",
                "青云项目免费。",
                "青云项目五月验收，白石项目收费五千元。",
            ),
        ] {
            let p = Need::parse(q).unwrap();
            assert!(p.permits(yes), "{q} {yes}");
            assert!(!p.permits(no), "{q} {no}")
        }
        assert!(Need::parse("你还记得我当时问你是多少钱的原话吗？").is_none());
    }
}
