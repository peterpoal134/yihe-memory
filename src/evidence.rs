//! Read-time evidence ranking. Never changes, contradicts access policy for,
//! or writes labels into the journal. No calls to an embedding or chat provider.
use crate::{admin::Original, knowledge::RecallLexemes};

#[path = "answer_field.rs"]
pub(crate) mod answer_field;
#[path = "clues.rs"]
pub(crate) mod clues;
#[path = "context_rank.rs"]
pub(crate) mod context_rank;
#[path = "family.rs"]
mod family;
pub(crate) use family::{check_subject, relation_hint, reply_focus};
#[path = "lexical_rank.rs"]
pub(crate) mod lexical_rank;
#[path = "postings.rs"]
pub(crate) mod postings;

fn any(s: &str, list: &[&str]) -> bool {
    list.iter().any(|w| s.contains(w))
}
pub(crate) fn normalize(s: &str) -> String {
    s.trim()
        .trim_end_matches(['?', '？', '。', '!', '！'])
        .trim()
        .to_lowercase()
}

// Vocabulary groups are deliberately small. Expand a query once, never follow
// transitive links. Two independent concepts are required to match on aliases.
const VOCAB: &[&[&str]] = &[
    &[
        "地址", "地点", "位置", "场地", "地方", "在哪", "哪里", "哪儿", "哪边",
    ],
    &[
        "周末",
        "双休日",
        "休息日",
        "星期六",
        "星期天",
        "周六",
        "周日",
    ],
    &[
        "爱好", "兴趣", "喜好", "偏好", "喜欢", "最爱", "钟爱", "偏爱", "爱听", "偏向",
    ],
    &[
        "运动",
        "锻炼",
        "健身",
        "跑步",
        "游泳",
        "打球",
        "踢球",
        "羽毛球",
        "攀岩",
        "爬山",
        "骑行",
    ],
    &[
        "音乐",
        "歌单",
        "歌曲",
        "听歌",
        "曲风",
        "民谣",
        "爵士",
        "古典乐",
        "摇滚",
        "流行乐",
    ],
    &["停车", "车停", "停放", "车位", "车库"],
    &["地库", "地下", "楼层", "几层", "哪一层"],
    &[
        "会议", "开会", "碰头", "会面", "例会", "议事", "见面", "聚会",
    ],
    &["票据", "取票", "拿票", "领票", "兑换门票"],
    &["文件夹", "资料夹", "档案夹", "文件袋"],
    &[
        "开始时间",
        "起始时间",
        "开始于",
        "几点",
        "时间",
        "时刻",
        "钟点",
    ],
    &[
        "改期", "延期", "推迟", "挪到", "提前", "改到", "另约", "调整",
    ],
    &["颜色", "色号", "配色", "色彩"],
    &["尺寸", "大小", "规格", "长度", "多大"],
    &[
        "金额",
        "费用",
        "开销",
        "花费",
        "价钱",
        "多少钱",
        "预算",
        "价格",
    ],
    &["购买", "买了", "采购", "下单", "购入", "付款"],
    &["退款", "退钱", "退还", "返还"],
    &["医院", "诊所", "就诊", "看病", "挂号"],
    &["预约", "预订", "约好", "预定", "订好"],
    &["宠物", "小猫", "猫咪", "小狗", "狗狗", "爱犬"],
    &["称呼", "名字", "叫啥", "叫什么", "昵称"],
    &["出行", "旅行", "旅游", "出差", "旅程"],
    &["住宿", "旅馆", "酒店", "民宿"],
    &["咖啡", "拿铁", "美式咖啡", "卡布奇诺"],
    &["饮料", "饮品", "喝的", "喝什么", "喝啥", "爱喝", "喜欢喝"],
    &["冷藏", "保鲜", "冰箱"],
    &["午餐", "中饭", "午饭", "中餐"],
    &["晚饭", "晚餐", "晚膳"],
    &["文档", "文件", "资料", "档案"],
    &[
        "备份",
        "备份盘",
        "冷备",
        "备存",
        "备份副本",
        "备份文件",
        "多存一份",
        "留副本",
    ],
    &["离线", "断网", "脱机", "不联网"],
    &["笔记本", "手提电脑", "便携电脑", "笔电"],
    &[
        "编辑",
        "可修改",
        "修改",
        "继续改",
        "可改",
        "改动",
        "再加工",
        "可调整",
    ],
    &[
        "绘制", "绘图", "作图", "图稿", "手绘", "矢量", "图形", "画稿", "路径", "画图",
    ],
    &["导出", "输出", "格式", "另存", "保存为", "文件类型"],
    &[
        "寒冷", "防寒", "过冬", "严冬", "冬天", "冬夜", "低温", "冰冻", "零下", "冻伤", "霜冻",
        "结冰",
    ],
    &["植物", "绿植", "盆栽", "花盆", "盆花", "花草"],
    &["移动到", "搬到", "搬去", "移到", "转移到", "挪到"],
    &["显存", "显卡", "gpu", "vram", "图形处理器"],
    &["播报", "说话", "讲话", "朗读", "配音", "语音", "合成声音"],
    &[
        "大模型",
        "语言模型",
        "文本模型",
        "模型推理",
        "llm",
        "推理服务",
    ],
    &["空间", "容量", "腾出", "预留", "留出"],
    &["斜角", "斜着", "对角", "斜向", "斜邻"],
    &[
        "发货",
        "出库",
        "先出",
        "发给顾客",
        "发给客户",
        "发出商品",
        "先发",
        "拣货",
        "出货",
    ],
    &[
        "货物", "商品", "库存", "库房", "入库", "新货", "老货", "存货", "仓库", "货品",
    ],
    &[
        "快件", "快递", "包裹", "外箱", "物流", "邮包", "取件", "收件", "签收", "收货",
    ],
    &[
        "破损",
        "损坏",
        "损毁",
        "压坏",
        "压扁",
        "塌陷",
        "受损",
        "破裂",
        "包装异常",
    ],
    &["手机", "移动端", "移动设备", "移动电话", "手持设备"],
    &["域名", "站点", "网址", "网站", "网页"],
    &["代理", "分流", "流量", "路由", "隧道", "转发", "网关"],
    &["修复", "修好", "维修", "解锁", "恢复使用", "重新开放"],
    &["工匠", "木匠", "工人", "师傅"],
    &["机位", "摄像机", "镜头", "相机"],
    &["竖版", "竖拍", "竖屏", "纵向"],
    &["电话号码", "手机号码", "手机号", "电话号"],
    &["口令", "暗号", "接头词", "接头语"],
    &["航班", "飞机", "机票", "航班号"],
    &["车辆", "汽车", "轿车", "车子"],
    &["车次", "列车", "火车", "高铁", "动车"],
    &["出发", "发车", "启程", "动身"],
    &["到达", "到站", "抵达", "到家"],
    &["包邮", "运费", "邮费", "配送费", "运输费"],
    &["货款", "结账", "支付", "付款", "月结", "现金"],
    &["有限期", "有效期", "到期", "过期", "截止", "期限"],
    &["email", "邮箱", "邮件", "电子信箱"],
    &["账户", "账号", "帐号", "用户帐户"],
    &["访问权限", "权限", "授权", "许可", "允许访问"],
    &["审核", "审批", "批准", "核准"],
    &["username", "nickname", "display name"],
    &["meeting", "appointment", "conference"],
    &["venue", "location", "place"],
    &["rescheduled", "moved", "postponed"],
    &["favourite", "favorite", "prefer", "preference"],
    &["beverage", "drink", "drinking"],
];
fn hits(s: &str, g: &[&str]) -> bool {
    g.iter().any(|w| {
        if w.is_ascii() {
            s.match_indices(w).any(|(i, _)| {
                !s[..i]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_ascii_alphanumeric())
                    && !s[i + w.len()..]
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_alphanumeric())
            })
        } else {
            s.contains(w)
        }
    })
}
pub(crate) struct Aliases(Vec<&'static [&'static str]>);
impl Aliases {
    pub(super) fn equivalent_term(object: &str, s: &str) -> bool {
        VOCAB
            .iter()
            .any(|group| group.iter().any(|t| object.ends_with(t)) && hits(s, group))
    }
    pub(crate) fn new(q: &str) -> Self {
        let gs = VOCAB
            .iter()
            .copied()
            .filter(|g| hits(q, g))
            .take(10)
            .collect();
        Self(gs)
    }
    pub(crate) fn score(&self, body: &str) -> u16 {
        if self.0.len() < 2 {
            return 0;
        }
        let n = self.0.iter().filter(|g| hits(body, g)).count();
        if n >= 2 { n as u16 } else { 0 }
    }
}
#[derive(PartialEq, Eq, Clone, Copy, Debug)]
pub(crate) enum Kind {
    Secondary,
    Uncertain,
    Statement,
    Update,
}
impl Kind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Secondary => "转述或助手回复",
            Self::Uncertain => "疑问或未定",
            Self::Statement => "用户陈述",
            Self::Update => "用户变更说明",
        }
    }
}
pub(crate) fn kind(r: &Original) -> Kind {
    if r.role != "用户" {
        return Kind::Secondary;
    }
    let lowered = r.text.trim().to_ascii_lowercase();
    let s = lowered.as_str();
    if any(
        s,
        &[
            "不确定",
            "没确定",
            "没定",
            "还没定",
            "还没决定",
            "也许",
            "可能",
            "大概",
            "好像",
            "似乎",
            "猜测",
            "假如",
            "假设",
            "如果",
            "打算",
            "未确认",
            "想过要",
            "也没定",
            "有意改",
            "准备改",
            "曾考虑",
            "原先想",
            "只是试过",
            "试试看",
            "还没有定",
            "准备换",
            "据说",
            "听说",
            "要不要",
            "要不",
            "会不会",
            "是不是",
            "是否",
            "吗？",
            "吗?",
            "能不能",
            "计划改",
            "考虑",
            "建议",
            "暂定",
            "待定",
            "例如",
            "比如",
            "举例",
            "假装",
            "模拟",
            "没改",
            "没有改",
            "别改",
            "不改",
            "不要改",
            "先不",
            "改错",
            "也说不准",
            "maybe ",
            "might ",
            "perhaps ",
            "what if ",
            "not sure",
            "?",
            "？",
        ],
    ) || s
        .trim_end_matches(['。', '!', '！'])
        .ends_with(['吗', '呢'])
    {
        return Kind::Uncertain;
    }
    if any(
        s,
        &[
            "别人说",
            "他说",
            "她说",
            "对方说",
            "网友说",
            "你说过",
            "有人说",
            "原话是",
            "引用",
            "举个例子",
            "据他",
            "助手说",
        ],
    ) || s.starts_with(['“', '「', '『', '"'])
    {
        return Kind::Secondary;
    }
    if any(
        s,
        &[
            "更正",
            "纠正",
            "修正",
            "订正",
            "改成",
            "改到",
            "改在",
            "改用",
            "改为",
            "改回",
            "改放",
            "调整为",
            "调整到",
            "更新为",
            "变更",
            "改期",
            "换成",
            "改去",
            "恢复为",
            "搬回",
            "换回",
            "又改",
            "又换",
            "调至",
            "调整至",
            "更换为",
            "改排",
            "改由",
            "改名",
            "改选",
            "改设",
            "改订",
            "修改为",
            "调整成",
            "改作",
            "调到",
            "后来决定",
            "定为",
            "改叫",
            "改穿",
            "改约",
            "换到",
            "换了",
            "换为",
            "移到",
            "搬到",
            "挪到",
            "说错",
            "记错",
            "说反",
            "不再",
            "从现在",
            "今后",
            "以后都",
            "现在是",
            "现在最",
            "现在更",
            "现在固定",
            "现在改",
            "最新",
            "最终",
            "取消",
            "new time",
            "correction",
            "changed to",
            "moved to",
            "rescheduled",
            "instead of",
            "now prefer",
        ],
    ) {
        return Kind::Update;
    }
    Kind::Statement
}
pub(crate) fn strength(k: Kind) -> u8 {
    match k {
        Kind::Statement | Kind::Update => 2,
        Kind::Secondary => 1,
        Kind::Uncertain => 0,
    }
}
pub(crate) struct Query {
    q: String,
    terms: RecallLexemes,
    fields: lexical_rank::Fields,
    aliases: Aliases,
    cues: clues::Cues,
    pub(crate) latest: bool,
    pub(crate) previous: bool,
    pub(crate) earliest: bool,
    identifiers: Vec<String>,
    anchors: Vec<String>,
    subject: Option<String>,
    placement: bool,
    pub(crate) continuity: bool,
}
// "Before" describes the preceding value only when it is tied to
// a revision in the same clause. Ignore unrelated dates and conditions.
fn previous_revision(q: &str) -> bool {
    for part in q.split(['，', ',', '。', '？', '?', '；', ';', '！', '!']) {
        if any(
            part,
            &[
                "上一款",
                "前一款",
                "上一期",
                "上一个版本",
                "上一批",
                "上一轮",
                "上一个方案",
                "上一种",
            ],
        ) {
            return true;
        }
        let Some((before, _)) = part.rsplit_once('前') else {
            continue;
        };
        let before = before.trim_end_matches('之');
        let change = |s: &str| {
            any(
                s,
                &[
                    "更改", "改", "变更", "更新", "调整", "修改", "更换", "换", "搬", "迁", "挪",
                    "修订", "定稿", "定案", "确定", "敲定", "拍板", "恢复",
                ],
            )
        };
        if [
            "最近一次",
            "上一次",
            "上次",
            "最后一次",
            "最终",
            "这次",
            "最近",
            "本次",
        ]
        .iter()
        .any(|a| {
            before
                .rsplit_once(a)
                .is_some_and(|(_, s)| s.chars().take(15).count() <= 14 && change(s))
        }) {
            return true;
        }
        if before
            .rsplit_once("恢复")
            .is_some_and(|(_, rest)| rest.chars().take(11).count() <= 10)
        {
            return true;
        }
    }
    false
}
#[cfg(test)]
#[test]
fn distinguishes_prior_revisions_from_generic_dates() {
    for q in [
        "排班表最后一次调整班次之前是几点",
        "图书室恢复正常开放之前几点关门",
        "这个产品上一款是哪个型号",
        "最终确定前的安排",
    ] {
        let x = Query::new(q);
        assert!(x.previous && !x.latest && !x.earliest, "{q}");
    }
    for q in [
        "最后一次去海边之前下雨了吗",
        "上次取消了，搬家前谁来了",
        "今天早上出发前去了哪",
    ] {
        assert!(!Query::new(q).previous, "{q}");
    }
}
impl Query {
    pub(crate) fn new(s: &str) -> Self {
        let q = normalize(s);
        let previous = previous_revision(&q)
            || any(
                &q,
                &[
                    "倒数第二",
                    "上一个值",
                    "前一个版本",
                    "前一次",
                    "前一版",
                    "上一版",
                    "上一任",
                ],
            );
        let latest = !previous
            && any(
                &q,
                &[
                    "最新",
                    "目前",
                    "现在",
                    "最后",
                    "最终",
                    "如今",
                    "后来",
                    "更正后",
                    "改完后",
                    "改后",
                    "现任",
                    "当前",
                    "现用",
                    "现时",
                    "改回",
                    "改完",
                    "更改后",
                    "变成",
                    "改成了",
                    "调整后",
                    "新的",
                    "确定之后",
                    "确认之后",
                    "确定后",
                    "确认后",
                    "定下来的",
                    "定下来后",
                ],
            );
        let earliest = !previous
            && any(
                &q,
                &[
                    "最早",
                    "起初",
                    "最初定",
                    "以前是谁",
                    "初次",
                    "最开始",
                    "原本",
                    "第一次",
                    "第一版",
                    "最先",
                    "当初",
                    "原来的",
                    "最前面",
                    "刚开始",
                    "原定",
                    "起先",
                    "最初",
                    "一开始",
                    "更正前",
                    "更改前",
                    "改之前",
                    "改动前",
                    "调整前",
                    "原先",
                    "原来是",
                    "initially",
                    "originally",
                    "before the change",
                ],
            );
        let continuity = any(
            &q,
            &[
                "刚才",
                "上次",
                "接着",
                "继续",
                "前面",
                "刚刚",
                "上一句",
                "刚说",
                "上一条",
            ],
        );
        let identifiers = q
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|s| {
                s.len() >= 4
                    && s.bytes().any(|c| c.is_ascii_digit())
                    && (s.len() >= 6 || s.bytes().any(|c| c.is_ascii_alphabetic()))
            })
            .take(8)
            .map(String::from)
            .collect();
        let mut content = q.clone();
        for w in [
            "原定",
            "原先",
            "更改前",
            "起先",
            "调整前",
            "改动前",
            "我记得",
            "你还记得",
            "你记得",
            "我之前",
            "我现在",
            "我以前",
            "之前",
            "我一般",
            "我习惯",
            "我平时",
            "我常常",
            "我每次",
            "我经常",
            "我的",
            "我通常",
            "目前",
            "现在",
            "最近",
            "当时",
            "原来",
            "最新",
            "刚才",
            "到底",
            "最早",
            "最初",
            "起初",
            "更正前",
            "一开始",
            "曾经",
            "告诉我",
            "多少",
            "哪一个",
            "哪个",
            "在哪里",
            "在哪儿",
            "在哪个",
            "哪儿",
            "哪里",
            "在哪",
            "几点",
            "时间是",
            "最后",
            "请问",
            "是谁",
            "是不是",
            "我最喜欢的",
            "最喜欢的",
            "我最喜欢",
            "最喜欢",
            "我喜欢什么",
            "哪种",
            "哪天",
            "一般",
            "请只回答",
            "怎么",
            "如何",
            "什么",
            "了吗",
            "我想知道",
        ] {
            if content.contains(w) {
                content = content.replace(w, " ");
            }
        }
        // Preserve a named subject before a possessive. A shared property
        // ("负责人", for instance) must not transfer a correction to its neighbour.
        let subject = content.split_once('的').and_then(|(head, tail)| {
            let name = head
                .split(|c: char| !c.is_alphanumeric())
                .rfind(|x| !x.is_empty())?
                .trim_start_matches('我');
            (name.chars().count() >= 2
                && name.chars().count() <= 18
                // A verb from "where do I find ..." is not the item's name.
                && !name.starts_with(['找','拿','取','寻','买','借','去','看','要','用','做','给'])
                && !any(name,&["能找到","帮忙找","去找","想找","能拿","能买"])
                && tail.trim().chars().count() >= 2
                && !matches!(
                    name,
                    "之前"
                        | "原来"
                        | "之前说"
                        | "喜欢"
                        | "偏好"
                        | "相同"
                        | "相关"
                        | "你说"
                        | "说过"
                        | "最爱"
                        | "这次"
                        | "当时"
                ))
            .then(|| name.to_string())
        });
        let anchors = content
            .split(|c: char| !c.is_alphanumeric())
            .map(|t| t.trim_matches(['我', '的', '了', '在', '是', '去', '这', '个', '呢', '吗']))
            .filter(|t| {
                t.chars().count() == 2
                    && t.chars().all(|c| matches!(c as u32, 0x3400..=0x9fff))
                    && !matches!(
                        *t,
                        "喜欢"
                            | "知道"
                            | "怎么"
                            | "为什"
                            | "如何"
                            | "还是"
                            | "那个"
                            | "一般"
                            | "东西"
                            | "没有"
                            | "推荐"
                            | "觉得"
                            | "告诉"
                            | "记得"
                            | "问题"
                            | "哪个"
                            | "应该"
                            | "需要"
                            | "这样"
                            | "可以"
                            | "今天"
                            | "明天"
                            | "昨天"
                            | "一下"
                            | "时候"
                            | "上次"
                            | "多少"
                            | "叫啥"
                            | "情况"
                            | "时间"
                            | "位置"
                            | "地点"
                            | "哪里"
                            | "事情"
                            | "现在"
                            | "之前"
                            | "后来"
                            | "这里"
                            | "为啥"
                            | "你说"
                            | "安排"
                            | "什么"
                    )
            })
            .take(6)
            .map(String::from)
            .collect();
        let terms = RecallLexemes::new(&content);
        let aliases = Aliases::new(&q);
        let cues = clues::Cues::new(&q, &terms);
        // A two-generation phrase already supplies a precise relationship.
        // Do not award the named-subject boost to the intermediate person.
        let subject = subject.filter(|_| !cues.family.concrete() || relation_hint(&q).is_none());
        let placement = any(
            &q,
            &[
                "放哪",
                "放在哪",
                "收在哪",
                "放在什么",
                "存在哪",
                "保管在",
                "搁哪",
                "放到哪",
                "移到哪",
                "挪到哪",
            ],
        );
        Self {
            fields: lexical_rank::Fields::new(&q),
            placement,
            q,
            terms,
            aliases,
            cues,
            latest,
            previous,
            earliest,
            identifiers,
            subject,
            anchors,
            continuity,
        }
    }
    pub(crate) fn fields_matched(&self, s: &str) -> usize {
        self.cues.coverage(s)
    }
    pub(crate) fn first_statement(&self) -> bool {
        self.earliest
            && any(
                &self.q,
                &[
                    "第一次说",
                    "开始说",
                    "最早提",
                    "最早说",
                    "最初说",
                    "第一句",
                    "最早讲",
                    "第一次提",
                    "当初说",
                ],
            )
    }
    pub(crate) fn echo(&self, body: &str) -> bool {
        self.q == body
    }
    // Structured attributes and identifiers must not be broadened to nearby rows.
    pub(crate) fn dialogue_probes(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.cues.probes()
    }
    pub(crate) fn dialogue_support(&self, body: &str) -> u16 {
        self.cues.intersections(body)
    }
    pub(crate) fn dialogue_link(q: &str, body: &str) -> bool {
        clues::linked_phrase(q, body)
    }
    pub(crate) fn dialogue_eligible(&self) -> bool {
        self.identifiers.is_empty() && self.fields.is_empty() && !self.q.is_empty()
    }
    pub(crate) fn accepts_identifier(&self, s: &str) -> bool {
        self.identifiers.is_empty() || self.identifiers.iter().any(|key| hits(s, &[key.as_str()]))
    }
    pub(crate) fn score(&self, s: &str) -> u16 {
        self.measure(s).map_or(0, |m| m.score)
    }
    pub(crate) fn measure(&self, s: &str) -> Option<lexical_rank::Match> {
        if self.q.is_empty() || !self.accepts_identifier(s) {
            return None;
        }
        let pairs = self.fields.check(s)?;
        let (bits, term_score) = lexical_rank::features(&self.terms, s, !self.fields.is_empty());
        if lexical_rank::contains(s, &self.q) {
            return Some(lexical_rank::Match::words(bits, 1000, pairs));
        }
        let direct = term_score
            .max(if self.anchors.iter().any(|k| s.contains(k)) {
                3
            } else {
                0
            })
            .max(u16::from(pairs) * 4);
        let mut concepts = self.aliases.score(s);
        if concepts < 2 && self.identifiers.is_empty() && s.len() <= 2048 {
            let matches = self.cues.intersections(s);
            if matches >= 2 {
                concepts = matches;
            } else if direct == 0
                && matches == 1
                && self.q.chars().count() <= 24
                && self.cues.family.concrete()
                && any(
                    &self.q,
                    &[
                        "是谁",
                        "哪位",
                        "叫什么",
                        "什么",
                        "哪",
                        "上班",
                        "干嘛",
                        "谁的",
                        "送给",
                        "寄给",
                        "带我",
                        "说她",
                        "说他",
                        "什么人",
                    ],
                )
                && self.cues.family.support(s).is_some()
            {
                // Preserve a specific kinship reference like mother's father
                // in a short relation query with no second descriptive word.
                concepts = 1;
            }
        }
        if direct == 0 && concepts == 0 {
            return Some(lexical_rank::Match::default());
        }
        let spatial = self.placement
            && any(
                s,
                &[
                    "放在", "放到", "放回", "收在", "搁在", "保管", "放进", "移到", "挪到", "改放",
                    "搬到", "收进",
                ],
            );
        let score = direct
            .saturating_add(concepts * if concepts >= 2 && direct < 15 { 5 } else { 2 })
            .saturating_add(if spatial { 16 } else { 0 })
            .saturating_add(
                if self.subject.as_ref().is_some_and(|name| s.contains(name)) {
                    64
                } else {
                    0
                },
            );
        Some(lexical_rank::Match::words(bits, score, pairs))
    }
    // Within a relevance band use the distinguishing terms *before* time.
    // An issue date or a noisy repeated header cannot displace a specific hit.
    pub(crate) fn ranked(
        &self,
        r: &Original,
        m: lexical_rank::Match,
        relevance: u16,
    ) -> (u8, u8, u16, u8, u16, u64, u64, u16) {
        let (kind, band, place, time, serial, score) = self.order(r, m.score);
        let band = if score > 0
            && band < 8
            && self.identifiers.is_empty()
            && self.cues.family_match(&r.text)
        {
            band + 3
        } else {
            band
        };
        (m.pairs, kind, band, place, relevance, time, serial, score)
    }
    pub(crate) fn order(&self, r: &Original, score: u16) -> (u8, u16, u8, u64, u64, u16) {
        let k = kind(r);
        let (time, serial) = if self.earliest {
            (!r.recorded_at_ms, !r.archive_order)
        } else {
            (r.recorded_at_ms, r.archive_order)
        };
        // Strong subject overlap outranks a correction about a different thing.
        // A later explicit update competes within a narrow relevance band.
        // A repeated clear statement can also restore a value (A -> B -> A).
        let exact = score >= 1000;
        let strong = strength(k);
        // A terse correction often reverses word order. Recover the
        // relevance of a short, multi-token, explicit update without giving
        // it a permanent advantage over a later factual statement.
        let band = if exact {
            250
        } else if score < 16 {
            if score >= 6 || (score >= 3 && k == Kind::Update && !self.earliest) {
                1
            } else {
                0
            }
        } else {
            score / 8
        };
        (
            if score == 0 {
                0
            } else if exact && !self.identifiers.is_empty() {
                4
            } else {
                strong + 1
            },
            band,
            u8::from(self.placement && score >= 16),
            time,
            serial,
            score,
        )
    }
}

// This is a hint linking two already-visible quotes, not a persistent edit.
// Require both a shared named topic and a shared attribute. An unbound import,
// a different sender or an uncertain answer cannot revise another speaker.
fn same_issue(a: &Original, b: &Original) -> bool {
    if a.channel != b.channel || a.role != "用户" || b.role != "用户" {
        return false;
    }
    match (a.derivation_group(), b.derivation_group()) {
        (Some(x), Some(y)) if x == y => {}
        (None, None) if a.channel == "手动" => {}
        _ => return false,
    }
    fn subject(s: &str) -> &str {
        let mut t = s.trim_start_matches(['，', ',', ' ']);
        for p in [
            "记一下",
            "纠正一下",
            "更正一下",
            "上次说错了",
            "更正",
            "纠正",
            "订正",
            "修正",
            "更新",
            "我的",
            "我把",
        ] {
            t = t
                .strip_prefix(p)
                .unwrap_or(t)
                .trim_start_matches(['，', ',', '：', ':', ' ']);
        }
        t
    }
    let a = subject(&a.text);
    let b = subject(&b.text);
    let prefix = a
        .chars()
        .zip(b.chars())
        .take_while(|(x, y)| x == y)
        .take(48)
        .map(|(x, _)| x)
        .collect::<String>();
    if prefix.chars().count() < 4 {
        return false;
    }
    const SLOTS: &[&str] = &[
        "时间",
        "日期",
        "地点",
        "地址",
        "位置",
        "时刻",
        "负责人",
        "爱好",
        "昵称",
        "名字",
        "格式",
        "电话",
        "颜色",
        "预算",
        "偏好",
        "饮品",
        "容量",
        "号码",
        "门票",
        "集合点",
        "密码",
        "标记",
        "班次",
        "价格",
        "开销",
    ];
    let shared = SLOTS.iter().any(|k| prefix.contains(k));
    if !shared {
        return false;
    }
    // Refuse to guess a link solely from matching sentence scaffolding.
    ![
        "这个项目",
        "那个项目",
        "本次活动",
        "这个活动",
        "我们这次",
        "新的安排",
    ]
    .iter()
    .any(|p| prefix.starts_with(p))
}
pub(crate) fn revisions(rows: &[Original]) -> std::collections::HashMap<String, String> {
    let mut links = std::collections::HashMap::new();
    let candidates = rows
        .iter()
        .take(32)
        .map(|r| (r, kind(r)))
        .collect::<Vec<_>>();
    for &(r, k) in &candidates {
        if strength(k) != 2 {
            continue;
        }
        let later = candidates
            .iter()
            .filter(|(b, bk)| {
                *bk == Kind::Update
                    && (b.recorded_at_ms, b.archive_order) > (r.recorded_at_ms, r.archive_order)
                    && r.text != b.text
                    && same_issue(r, b)
            })
            .max_by_key(|(b, _)| (b.recorded_at_ms, b.archive_order));
        if let Some((b, _)) = later {
            links.insert(r.id.clone(), b.id.clone());
        }
    }
    links
}
pub(crate) fn status(
    r: &Original,
    updates: &std::collections::HashMap<String, String>,
) -> &'static str {
    if updates.contains_key(&r.id) {
        "有后续变更的旧陈述"
    } else {
        kind(r).label()
    }
}

#[path = "event_frame.rs"]
pub(crate) mod event_frame;
