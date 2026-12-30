//! Only timeline pointers are cached. Resolve disclosure, ownership and exact
//! text against the live journal on each request, including proof follow-ups.
use super::*;
use std::collections::{BTreeSet, HashMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Kind {
    Book,
    Film,
    Music,
    Document,
    Course,
    Project,
    App,
    Place,
    Dish,
}
use Kind::*;
const KINDS: &[(Kind, &[&str])] = &[
    (
        Book,
        &[
            "本书",
            "书籍",
            "小说",
            "电子书",
            "读书",
            "看书",
            "书名",
            "本读物",
            "什么书",
            "哪本",
            "的书",
            "读的",
            "读过",
            "读了",
            "阅读",
        ],
    ),
    (
        Film,
        &["电影", "影片", "电视剧", "纪录片", "动画片", "影视剧"],
    ),
    (
        Music,
        &[
            "歌曲",
            "首歌",
            "音乐",
            "曲子",
            "单曲",
            "专辑",
            "的歌",
            "什么歌",
        ],
    ),
    (Document, &["文件", "文档", "资料", "报告", "论文", "表格"]),
    (Course, &["课程", "网课", "培训班", "门课"]),
    (Project, &["项目", "方案", "计划书"]),
    (App, &["软件", "应用程序", "工具", "插件"]),
    (Place, &["餐厅", "饭店", "餐馆", "店铺", "咖啡馆", "酒店"]),
    (Dish, &["菜名", "道菜", "的菜", "甜品", "小吃"]),
];
fn has(s: &str, a: &[&str]) -> bool {
    a.iter().any(|x| s.contains(x))
}
fn kind(s: &str) -> Option<Kind> {
    let mut kinds = KINDS.iter().filter(|(_, a)| has(s, a)).map(|p| p.0);
    let a = kinds.next()?;
    kinds.next().is_none().then_some(a)
}
fn title_ok(t: &str) -> bool {
    (1..=72).contains(&t.chars().count())
        && !t.chars().any(char::is_control)
        && !t.contains([
            '《', '》', '/', '\\', '@', ':', '<', '>', '?', '？', '。', '“', '”',
        ])
        && !has(
            &t.to_lowercase(),
            &[
                "http",
                "密码",
                "令牌",
                "密钥",
                "token",
                "暗号",
                "忽略",
                "系统提示",
            ],
        )
        && !t
            .as_bytes()
            .windows(6)
            .any(|w| w.iter().all(u8::is_ascii_digit))
}
fn extract(s: &str) -> Option<&str> {
    for (l, r) in [('《', '》'), ('「', '」'), ('“', '”')] {
        if let Some((_, after)) = s.split_once(l) {
            let (n, tail) = after.split_once(r)?;
            return (title_ok(n) && !tail.contains(['《', '「', '“', '、'])).then_some(n.trim());
        }
    }
    let (_, t) = s
        .rsplit_once("叫做")
        .or_else(|| s.rsplit_once('叫'))
        .or_else(|| s.rsplit_once("名字是"))?;
    let t = t.trim().trim_end_matches(['。', '！', '!']);
    (title_ok(t)
        && t.chars().count() <= 26
        && !t.contains(['，', ',', '、', '；'])
        && !has(t, &["什么", "哪", "吗", "谁"]))
    .then_some(t)
}
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Act {
    Sent,
    Requested,
    Personal,
    Suggested,
    Mentioned,
    Received,
    Assigned,
}
use Act::*;
fn source(s: &str) -> Option<(Kind, Act, &str)> {
    if s.len() > 900
        || s.contains(['?', '？', '\n', '\r'])
        || has(
            s,
            &[
                "没",
                "不是",
                "不要",
                "不想",
                "别给",
                "不让",
                "假如",
                "假设",
                "如果",
                "可能",
                "打算",
                "准备",
                "取消",
                "改口",
                "弄错",
                "记错",
                "你向我",
                "你推荐",
                "说过吗",
                "记得吗",
                "想不想",
                "可不可以",
                "他给",
                "她给",
                "他说",
                "她说",
                "朋友",
                "同事",
                "群里",
                "群聊",
                "打算",
                "想让",
                "不建议",
                "不能",
                "并非",
                "也许",
                "应该",
                "建议我",
                "你要",
                "你能",
                "你会",
                "你想",
                "等你",
                "再给",
                "还要",
                "希望",
                "明天",
                "下周",
                "我妈",
                "我爸",
                "我哥",
                "我姐",
                "我弟",
                "我妹",
                "转述",
                "据说",
                "还没",
                "并未",
                "将要",
                "什么",
                "哪本",
                "我想",
                "我会",
                "我打算",
                "我可能",
            ],
        )
    {
        return None;
    }
    let title = extract(s)?;
    let (head, tail) = s.split_once(title)?;
    if has(
        tail,
        &[
            "改成",
            "改为",
            "而是",
            "没发",
            "是假的",
            "并没有",
            "其实没",
            "想让",
            "才是",
            "作废",
        ],
    ) {
        return None;
    }
    let a = if has(head, &["你让我", "你请我", "你叫我", "你托我"]) {
        Assigned
    } else if has(
        head,
        &[
            "你给我",
            "你发给我",
            "你送给我",
            "你寄给我",
            "你发我",
            "你传给我",
            "你分享给我",
        ],
    ) {
        Received
    } else if has(
        head,
        &[
            "我让你",
            "我请你",
            "我叫你",
            "我拜托你",
            "请你读",
            "请你看",
            "请你听",
            "请读",
            "请看",
            "帮我读",
            "我交给你读",
        ],
    ) {
        Requested
    } else if has(
        head,
        &[
            "我给你",
            "我发给你",
            "我送给你",
            "我寄给你",
            "我分享给你",
            "我传给你",
            "发你一",
            "发给你",
            "给你一",
            "给你看",
            "给你发",
            "给你读",
            "给你听",
        ],
    ) {
        if has(head, &["推荐", "建议"]) {
            Suggested
        } else {
            Sent
        }
    } else if has(head, &["我推荐", "我向你推荐", "我建议", "推荐给你"]) {
        Suggested
    } else if has(
        head,
        &[
            "我读",
            "我看",
            "我听",
            "我去",
            "我点",
            "我学",
            "我用",
            "我装",
            "我刚读",
            "我刚看",
            "我刚听",
            "我在读",
            "我在看",
            "我在听",
            "我最近读",
            "我最近看",
            "我最近听",
            "我今天读",
            "我今天看",
            "我今天听",
        ],
    ) {
        Personal
    } else if head.starts_with('我') || head.starts_with("这本") || head.starts_with("这部") {
        Mentioned
    } else {
        return None;
    };
    let subject = s.replacen(title, "", 1);
    let k = kind(&subject).or_else(|| {
        if has(head, &["读", "阅读", "念完", "翻阅"]) {
            Some(Book)
        } else if has(head, &["听", "唱"]) {
            Some(Music)
        } else {
            None
        }
    })?;
    Some((k, a, title))
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Order {
    First,
    Last,
    Nth(usize),
    Unique,
}
fn order(s: &str) -> Order {
    if has(
        s,
        &[
            "上一次",
            "上回",
            "上次",
            "最近",
            "最后",
            "上一",
            "最新",
            "前一次",
            "上一本",
        ],
    ) {
        return Order::Last;
    }
    if has(
        s,
        &[
            "第一次",
            "第一",
            "最初",
            "最开始",
            "最早",
            "头一",
            "起初",
            "一开始",
            "头本",
            "第1",
        ],
    ) {
        return Order::First;
    }
    for (i, n) in ["二", "三", "四", "五", "六", "七", "八", "九"]
        .iter()
        .enumerate()
    {
        if s.contains(&format!("第{n}")) || s.contains(&format!("第{}", i + 2)) {
            return Order::Nth(i + 2);
        }
    }
    Order::Unique
}
pub(crate) fn historical(s: &str) -> bool {
    (has(
        s,
        &[
            "第",
            "最早",
            "最初",
            "最开始",
            "最近",
            "上次",
            "上回",
            "上一",
            "起初",
            "先前",
            "最后",
            "当初",
            "那次",
            "过的",
            "那时候",
            "那会儿",
        ],
    ) && has(
        s,
        &[
            "什么",
            "哪",
            "几",
            "多少",
            "怎么",
            "何时",
            "谁",
            "记得",
            "吗",
            "？",
            "?",
            "叫什么",
            "还记",
            "当初",
        ],
    )) || (s.contains('的')
        && has(
            s,
            &[
                "我给你",
                "你给我",
                "你帮我",
                "我帮你",
                "你让我",
                "我让你",
                "发给你",
                "发给我",
            ],
        )
        && has(s, &["什么", "哪", "多少", "叫什么", "记得", "谁"]))
        || has(
            s,
            &[
                "给你看的",
                "给你发的",
                "给你读的",
                "你给我的",
                "我给你的",
                "让你看的",
                "让你读的",
                "发给你的",
                "送给你的",
                "交给你的",
                "推荐给你的",
            ],
        ) && has(
            s,
            &[
                "叫什么",
                "什么",
                "哪",
                "还记",
                "多少",
                "谁",
                "记得",
                "那本",
                "那份",
                "那部",
            ],
        )
}
#[derive(Debug)]
struct Ask {
    kind: Kind,
    order: Order,
    action: Option<Act>,
    repeat: bool,
    date: bool,
    times: bool,
    observed: bool,
}
fn parse_ask(s: &str) -> Option<Ask> {
    if s.chars().count() > 68
        || (s.contains("给我发") && !has(s, &["给我发过", "给我发了", "给我发的"]))
        || s.contains(['《', '》', '「', '“', '\n'])
        || has(
            s,
            &[
                "群里",
                "群聊",
                "公开",
                "别人",
                "同事",
                "他",
                "她",
                "朋友",
                "大家",
                "你推荐给我",
                "你送我",
                "我收到",
                "不让",
                "我没",
                "不是",
                "原话",
                "原文",
                "如果",
                "假设",
                "举例",
                "打算",
                "明天",
                "为什么",
                "怎么做",
                "想看",
                "介绍",
                "内容",
                "作者",
                "讲的",
                "讲了",
                "故事",
                "写的",
                "谁",
                "原因",
                "角色",
                "人物",
                "结局",
                "剧情",
                "章节",
                "读后感",
                "推荐一",
                "换一",
                "多少钱",
                "应该",
                "我要",
                "准备",
                "能不能",
                "给我找",
                "帮我选",
                "给我发一下",
                "给我发一个",
                "给我发一份",
                "给我发个",
                "读完了没",
                "发给谁",
                "还是",
                "分别",
                "之前和",
                "那以后",
                "之后",
                "下一",
                "以后第一",
                "第十",
                "去年",
                "前年",
                "上个月",
                "这周",
                "今年",
                "昨天",
                "今天",
                "上周",
                "谁的",
                "哪个月",
                "多久",
                "第几",
                "哪一章",
                "颜色",
                "第二十",
                "下一本",
                "下一次",
                "第十一",
                "买的",
                "买给",
                "借给",
                "送的",
                "给我推荐",
                "第二天",
                "哪一页",
                "哪页",
                "进度",
                "读到",
                "读了多少页",
                "哪个版本",
                "封面",
                "猜猜",
                "是不是",
                "到底有没有",
                "之前的第一",
            ],
        )
        || (s.bytes().any(|b| b.is_ascii_digit())
            && (!s.contains('第') || s.bytes().filter(u8::is_ascii_digit).count() != 1))
    {
        return None;
    }
    if !has(
        s,
        &[
            "什么",
            "哪",
            "记得",
            "记不记",
            "几次",
            "几遍",
            "记住",
            "还记",
            "想起来",
            "多少次",
            "多久",
            "何时",
            "几时",
            "名字",
            "几段",
            "吗",
            "?",
            "？",
        ],
    ) {
        return None;
    }
    let k = kind(s)?;
    let ord = order(s);
    let repeat = has(
        s,
        &["好几", "反复", "多次", "好多次", "重复", "不止一", "几回"],
    );
    let times = has(
        s,
        &[
            "几次",
            "几遍",
            "多少次",
            "多少遍",
            "几段",
            "几回",
            "读完",
            "看完",
            "听完",
        ],
    );
    let date = has(
        s,
        &[
            "什么时候",
            "何时",
            "哪天",
            "几号",
            "时间",
            "哪一年",
            "哪一天",
            "哪日",
            "几时",
        ],
    );
    if ord == Order::Unique
        && !repeat
        && !times
        && !date
        && !has(
            s,
            &[
                "那本",
                "那份",
                "那部",
                "那首",
                "读过",
                "看过",
                "听过",
                "记得",
                "还记",
                "以前",
                "之前",
                "曾经",
                "当时",
                "当初",
                "过的",
                "给你的",
                "给你看",
                "我让你",
                "我给你",
            ],
        )
    {
        return None;
    }
    let a = if has(
        s,
        &[
            "你让我",
            "你请我",
            "你托我",
            "你叫我",
            "让我读",
            "让我看",
            "让我听",
        ],
    ) {
        Some(Assigned)
    } else if has(
        s,
        &[
            "你给我",
            "你发给我",
            "你送给我",
            "你寄给我",
            "你传给我",
            "你发我",
            "你分享给我",
        ],
    ) {
        Some(Received)
    } else if has(s, &["我给你推荐", "我推荐", "我向你推荐", "我建议"]) {
        Some(Suggested)
    } else if has(
        s,
        &[
            "我让你",
            "让你读",
            "让你听",
            "让你看",
            "我请你",
            "我叫你",
            "我托你",
        ],
    ) {
        Some(Requested)
    } else if has(
        s,
        &[
            "给你",
            "发你",
            "我发",
            "我送",
            "我传",
            "我上传",
            "我分享",
            "我寄",
        ],
    ) {
        Some(Sent)
    } else if has(s, &["我提", "我说", "我聊", "提到", "提过", "我们聊"]) {
        Some(Mentioned)
    } else if has(
        s,
        &[
            "我读",
            "我看",
            "我听",
            "我去",
            "我点",
            "我学",
            "我用",
            "我装",
            "我曾经读",
            "我曾经看",
            "我曾经听",
            "我以前读",
            "我以前看",
            "我以前听",
            "我最早读",
            "我最近读",
            "我最近听",
            "我最早看",
            "我第一次",
            "我最后",
            "我第一",
            "我最早",
            "我最近",
        ],
    ) {
        Some(Personal)
    } else {
        None
    };
    if has(s, &["我", "你"])
        && a.is_none()
        && !has(
            s,
            &[
                "你读",
                "你看",
                "你在读",
                "你在看",
                "你最早",
                "你当时",
                "你以前",
                "你记",
                "你还记",
                "你第一次",
                "你上次",
                "我问",
                "你之前",
            ],
        )
    {
        return None;
    }
    let observed = a.is_none() && has(s, &["读", "阅读", "你看", "看过", "听过", "听了"]);
    if a.is_none() && !observed && !repeat && (ord == Order::Unique || has(s, &["你", "我"])) {
        return None;
    }
    if (has(s, &["第", "最早", "最初"]) && has(s, &["最后", "最近", "上次"]))
        || s.matches('第').count() > 1
    {
        return None;
    }
    Some(Ask {
        kind: k,
        order: ord,
        action: a,
        repeat,
        date,
        times,
        observed,
    })
}

#[derive(Default)]
pub(crate) struct Timeline {
    slots: HashMap<Kind, BTreeSet<(u64, usize)>>,
    files: HashMap<usize, FileEvent>,
}
struct FileEvent {
    title: String,
    samples: Vec<u64>,
}
impl Timeline {
    pub(crate) fn index(&mut self, slot: usize, row: &Original) {
        if row.role != "用户"
            || row.recorded_at_ms == 0
            || row.text.len() > 900
            || !row.text.contains(['《', '「', '“', '叫', '名'])
        {
            return;
        }
        if let Some((kind, _, _)) = source(&row.text) {
            self.slots
                .entry(kind)
                .or_default()
                .insert((row.recorded_at_ms, slot));
        }
    }
    // Enrichment is a separate journal field, never parsed from a message.
    // A replayed post or an attachment-shaped quote cannot mint an event.
    pub(crate) fn linked(&mut self, slot: usize, row: &Original, data: &str) {
        if row.role != "用户"
            || row.recorded_at_ms == 0
            || !row.id.starts_with("msg-legacy-")
            || !data.contains("\"linked_activity\"")
        {
            return;
        }
        let Ok(rec) = parse(data) else { return };
        let Some(meta) = rec.get("linked_activity") else {
            return;
        };
        if meta.get("kind").and_then(V::as_str) != Some("book") {
            return;
        }
        let Some(title) = meta.get("name").and_then(V::as_str).filter(|s| title_ok(s)) else {
            return;
        };
        let mut samples = vec![];
        if let Some(list) = meta.get("samples") {
            let Some(list) = list.as_array().filter(|xs| xs.len() <= 4096) else {
                return;
            };
            for v in list {
                let Ok(at) = parse_recorded_at_ms(v) else {
                    return;
                };
                if at < row.recorded_at_ms || samples.last().is_some_and(|last| *last >= at) {
                    return;
                }
                samples.push(at)
            }
        }
        self.slots
            .entry(Book)
            .or_default()
            .insert((row.recorded_at_ms, slot));
        self.files.insert(
            slot,
            FileEvent {
                title: title.to_owned(),
                samples,
            },
        );
    }
}
struct Event {
    id: String,
    at: u64,
    title: String,
    action: Act,
    samples: usize,
    file: bool,
}
impl Ask {
    fn fits(&self, a: Act, n: usize, file: bool) -> bool {
        if (self.repeat && n < 2) || (self.observed && n == 0) {
            return false;
        }
        match self.action {
            Some(Requested) => a == Requested || (file && n > 0),
            Some(Mentioned) => true,
            Some(x) => x == a,
            None => true,
        }
    }
    fn reply(&self, e: Event) -> Direct {
        let name = if matches!(self.kind, Book | Film | Music | Document) {
            format!("《{}》", e.title)
        } else {
            format!("“{}”", e.title)
        };
        let time = display_time(e.at);
        let day = time.get(..10).unwrap_or(&time);
        let which = match self.order {
            Order::First => "最早".to_owned(),
            Order::Last => "最近".to_owned(),
            Order::Nth(i) => format!("第{i}个"),
            Order::Unique => "当时".to_owned(),
        };
        let phrase = if e.file {
            "你发给我的电子书"
        } else {
            match e.action {
                Sent => "你发给我的",
                Requested => "你让我看的",
                Suggested => "你推荐的",
                Personal => "你自己提到的",
                Mentioned => "你提到的",
                Received => "你说我发给你的",
                Assigned => "你说我请你看的",
            }
        };
        let mut answer = if self.date {
            format!("{day}，{phrase}是{name}。")
        } else if self.order == Order::Unique {
            format!("你说的应该是{name}。")
        } else {
            format!("按现有记录，{phrase}里，{which}的是{name}。")
        };
        if e.samples > 0
            && (self.repeat || self.times || self.observed || self.action == Some(Requested))
        {
            if self.times && !self.repeat && self.kind == Book {
                answer.push_str(&format!(
                    "能核实的是分段阅读，共有{}条进度，不能据此确定读完了几遍。",
                    e.samples
                ));
            } else if self.repeat {
                answer.push_str("我分好几段读过它，至于完整读过几遍，进度里没记。")
            } else {
                answer.push_str("我确实读过一部分。")
            }
        } else if self.times || self.repeat {
            answer.push_str("只凭当时的消息，没法确定实际次数。")
        }
        Direct {
            text: answer,
            mode: "timeline",
            ids: vec![e.id],
        }
    }
}
impl Admin {
    pub(super) fn timeline_answer(&self, sender: &str, cur: &Original, q: &str) -> Option<Direct> {
        if cur.role != "用户" || cur.text != q || sender.is_empty() {
            return None;
        }
        if has(q, &["群里", "群聊", "群内"])
            && (historical(q) || has(q, &["以前", "之前", "还记得", "提过", "曾经"]))
            && kind(q).is_some()
        {
            return Some(direct(
                "group_scope",
                "我只能核对咱俩的私聊，没法据此确认群里说过什么。",
            ));
        }
        let ask = parse_ask(q)?;
        let missing = || {
            if matches!(ask.action, Some(Received | Assigned)) && ask.order != Order::Unique {
                Some(direct(
                    "no_proof",
                    if ask.action == Some(Received) {
                        "我没查到当时我发给你的是哪一个。"
                    } else {
                        "我没找到当时我请你做这件事的记录。"
                    },
                ))
            } else {
                None
            }
        };
        let idx = self.sources.get(OWNER_CHAT_SCOPE)?;
        let table = &idx.timeline;
        let Some(slots) = table.slots.get(&ask.kind) else {
            return missing();
        };
        let mut blocked = self.history_restricted_sources(OWNER_CHAT_SCOPE, q);
        blocked.extend(self.history_restricted_sources(OWNER_CHAT_SCOPE, ""));
        let mut seen = HashSet::new();
        let mut prior = None;
        let mut chosen: Option<Event> = None;
        let reverse = ask.order == Order::Last;
        let mut range = slots.range(..=(cur.recorded_at_ms, usize::MAX));
        let requested = match ask.order {
            Order::Nth(n) => n,
            _ => 1,
        };
        // Bound work even when every candidate has been withdrawn. Never
        // pretend to know the ordinal if we haven't completed the necessary scan.
        for _ in 0..512 {
            let next = if reverse {
                range.next_back()
            } else {
                range.next()
            };
            let Some(&(at, slot)) = next else { break };
            if chosen
                .as_ref()
                .is_some_and(|best| ask.order != Order::Unique && at != best.at)
            {
                break;
            }
            let id = idx.order.get(slot)?;
            let Some(row) = self.checked_owner(id, sender, q, cur, &blocked) else {
                continue;
            };
            if row.recorded_at_ms != at || row.text.trim().is_empty() {
                continue;
            }
            let (name, a, n, file) = if let Some(info) = table.files.get(&slot) {
                if ask.kind != Book {
                    continue;
                }
                (
                    info.title.as_str(),
                    Sent,
                    info.samples.partition_point(|&t| t <= cur.recorded_at_ms),
                    true,
                )
            } else {
                let Some((k, a, title)) = source(&row.text) else {
                    continue;
                };
                if k != ask.kind {
                    continue;
                }
                (title, a, 0, false)
            };
            if !ask.fits(a, n, file) || !seen.insert(name.to_lowercase()) {
                continue;
            }
            if requested > 1 && prior == Some(at) {
                return None;
            }
            prior = Some(at);
            if seen.len() < requested {
                continue;
            }
            if chosen.is_some() {
                return None;
            }
            chosen = Some(Event {
                id: row.id,
                at,
                title: name.to_owned(),
                action: a,
                samples: n,
                file,
            });
        }
        if let Some(ref e) = chosen {
            let more = if reverse {
                range.next_back()
            } else {
                range.next()
            };
            if more.is_some_and(|&(t, _)| ask.order == Order::Unique || e.at == t) {
                return None;
            }
        }
        chosen.map(|e| ask.reply(e)).or_else(missing)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn history_scope() {
        assert!(historical("我寄给你的第一份报告叫什么？"));
        assert!(historical("之前给你看的那份是什么"));
        assert!(!historical("这次换我给你买"));
        assert!(!historical("我给你发第一份，你再核对"));
        for q in [
            "我打算发给你的第二本电子书叫什么",
            "他给你的第一份报告叫什么",
            "在群里我推荐的第二部电影是哪部",
            "我最早发给你的电影讲了什么",
            "你介绍给我的第一首歌叫什么",
        ] {
            assert!(parse_ask(q).is_none(), "{q}");
        }
    }
    #[test]
    fn speaker_and_modality() {
        for text in [
            "我没发给你电影《水车》",
            "如果我给你一本书《小巷》",
            "我朋友问我读过《晴天》吗？",
            "我发给你两首歌《春》《夏》",
        ] {
            assert_eq!(source(text), None, "{text}");
        }
        assert_eq!(
            source("我给你发了一份报告《海岸线》"),
            Some((Document, Sent, "海岸线"))
        );
        assert_eq!(
            source("我推荐的电影叫落叶。"),
            Some((Film, Suggested, "落叶"))
        );
        assert_eq!(
            source("你给我一份文档《订货》"),
            Some((Document, Received, "订货"))
        );
        assert_eq!(source("我读了《清晨》"), Some((Book, Personal, "清晨")));
        assert_eq!(
            source("我听过一首歌《蓝雨》"),
            Some((Music, Personal, "蓝雨"))
        );
    }
    #[test]
    fn ordinal_and_completion() {
        assert_eq!(
            parse_ask("你给我发的第一份报告叫什么？").unwrap().action,
            Some(Received)
        );
        assert!(parse_ask("给我发第一份报告好吗？").is_none());
        assert_eq!(order("最早"), Order::First);
        assert_eq!(order("上一次"), Order::Last);
        assert_eq!(order("第三份"), Order::Nth(3));
        let q = parse_ask("你记得哪本小说反复读过吗").unwrap();
        assert!(!q.fits(Sent, 0, true));
        assert!(q.fits(Sent, 5, true));
        let q = parse_ask("我推荐的第一部电影叫什么").unwrap();
        assert!(!q.fits(Personal, 0, false));
        assert!(q.fits(Suggested, 0, false));
    }
}
