//! A bounded, read-only projection for an authenticated owner's search.
//! Only the caller's existing, visible hits are anchors. Never follow a link
//! from a selected-only grant. No ids, external keys or times leave this module.
use super::*;
use crate::evidence::{Query, normalize};
const GAP: u64 = 12 * 60 * 1000;
const RADIUS: usize = 4;
const MAX_SEEDS: usize = 8;
const MAX_ITEMS: usize = 6;
type Priority = (bool, u8, i32, u16);
struct Candidate {
    priority: Priority,
    label: String,
    body: String,
    // Used for grouping original turns only. No generated or shared notes.
    point: Option<(String, u64, usize)>,
}
fn part(r: &Original) -> Option<(String, u64, usize)> {
    if r.recorded_at_ms == 0 {
        return None;
    }
    Some((
        r.derivation_group()?,
        r.recorded_at_ms,
        r.archive_order as usize,
    ))
}
fn grams(s: &str) -> HashSet<String> {
    let mut set = HashSet::new();
    for word in s.split(|c: char| !c.is_alphanumeric()) {
        let cs: Vec<_> = word.chars().take(128).collect();
        for g in cs.windows(2) {
            let w = String::from_iter(g);
            if !matches!(
                w.as_str(),
                "以前"
                    | "之前"
                    | "当时"
                    | "私聊"
                    | "还是"
                    | "时候"
                    | "后来"
                    | "什么"
                    | "那个"
                    | "这个"
                    | "一下"
                    | "怎么"
                    | "你说"
                    | "我说"
                    | "我们"
                    | "记得"
                    | "现在"
                    | "刚才"
                    | "知道"
                    | "可以"
                    | "已经"
                    | "没有"
                    | "真的"
                    | "不是"
                    | "然后"
                    | "到底"
                    | "就是"
                    | "自己"
                    | "的话"
                    | "那次"
                    | "今天"
                    | "说过"
                    | "哪个"
                    | "觉得"
                    | "你们"
                    | "或者"
                    | "还有"
                    | "因为"
                    | "所以"
                    | "只是"
                    | "但是"
                    | "一个"
                    | "这次"
                    | "这样"
                    | "不能"
                    | "不用"
                    | "你的"
                    | "我的"
                    | "让我"
                    | "你要"
                    | "说的"
                    | "应该"
            ) {
                set.insert(w);
            }
            if set.len() == 96 {
                return set;
            }
        }
    }
    set
}
fn revision(s: &str) -> bool {
    [
        "更正",
        "改口",
        "说错",
        "纠正",
        "准确说",
        "打错",
        "弄错",
        "搞错",
        "记错",
        "口误",
        "误会",
        "误解",
        "跑偏",
        "其实",
        "不对",
        "并非",
        "原来是",
        "改为",
        "改成",
        "抱歉",
        "确实",
        "反而",
        "只能",
        "没法",
        "做不到",
        "不能确定",
        "没证据",
        "尚未",
        "还没",
        "没有完成",
        "说反",
        "露馅",
        "刚才是",
        "说的是",
        "不是说",
        "不是让",
    ]
    .iter()
    .any(|t| s.contains(t))
}
fn requested_change(q: &str, body: &str) -> bool {
    // A modal between the negation and the verb changes certainty.
    // Keep the literal text, reward alignment only on a shared continuation.
    if q.contains("不再")
        && ["不会再", "不能再", "不想再", "不要再", "不用再", "不再"]
            .iter()
            .any(|w| {
                body.split_once(w).is_some_and(|(_, tail)| {
                    tail.chars().next().is_some_and(|c| {
                        q.split_once("不再")
                            .is_some_and(|(_, end)| end.starts_with(c))
                    })
                })
            })
    {
        return true;
    }
    revision(body)
        && [
            "更正", "恢复", "撤回", "改为", "改成", "取消", "变更", "修正", "重设", "不再",
        ]
        .iter()
        .any(|s| q.contains(s) && body.contains(s))
}
fn same_event(a: &Original, b: &Original) -> bool {
    let event = |r: &Original| -> Option<String> {
        let ext = parse(r.external.as_deref()?).ok()?;
        Some(ext.as_array()?.get(3)?.as_str()?.to_owned()).filter(|s| !s.is_empty())
    };
    event(a).is_some_and(|x| Some(x) == event(b))
}
// The incoming QQ clock may be rounded to whole seconds while a local
// reply is stamped in milliseconds. Use archive order only for that pair.
// The underlying recorded time and every archived byte stay untouched.
fn rounded_pair(first: &Original, reply: &Original) -> bool {
    first.channel == "QQ"
        && reply.channel == "QQ"
        && first.role == "用户"
        && reply.role == "助手"
        && first.recorded_at_ms > 0
        && first.recorded_at_ms.is_multiple_of(1000)
        && first.archive_order.checked_add(1) == Some(reply.archive_order)
        && first
            .recorded_at_ms
            .checked_sub(reply.recorded_at_ms)
            .is_some_and(|d| d < 1000)
        && first
            .derivation_group()
            .is_some_and(|g| reply.derivation_group().as_ref() == Some(&g))
}
fn corrected_point(idx: Option<&SourceIndex>, r: &Original) -> Option<(String, u64, usize)> {
    let mut key = part(r)?;
    if r.channel == "QQ"
        && r.role == "助手"
        && let Some(idx) = idx
        && let Some(prev) = key
            .2
            .checked_sub(1)
            .and_then(|i| idx.order.get(i))
            .and_then(|id| idx.get(id))
        && rounded_pair(prev, r)
    {
        key.1 = prev.recorded_at_ms;
    }
    Some(key)
}
fn adjacent(a: &Original, b: &Original) -> bool {
    if a.channel != b.channel
        || a.role == b.role
        || a.recorded_at_ms == 0
        || b.recorded_at_ms == 0
        || a.recorded_at_ms.abs_diff(b.recorded_at_ms) > GAP
        || a.archive_order.abs_diff(b.archive_order) != 1
        || ((a.archive_order < b.archive_order)
            != ((a.recorded_at_ms, a.archive_order) < (b.recorded_at_ms, b.archive_order))
            && !rounded_pair(a, b)
            && !rounded_pair(b, a))
    {
        return false;
    }
    a.derivation_group()
        .is_some_and(|g| b.derivation_group().as_ref() == Some(&g))
}
fn pair(a: &Original, b: &Original) -> bool {
    let (first, last) = if a.archive_order < b.archive_order {
        (a, b)
    } else {
        (b, a)
    };
    first.role == "用户"
        && last.role == "助手"
        && (same_event(a, b)
            || a.channel == "QQ" && a.recorded_at_ms.abs_diff(b.recorded_at_ms) <= 120000)
}
fn collect_neighbors(
    a: &Admin,
    block: &HashSet<String>,
    q: &str,
    anchors: &[Candidate],
    out: &mut Vec<Candidate>,
) {
    let Some(idx) = a.sources.get(S) else { return };
    let question = grams(&normalize(q));
    let get = |i: usize| idx.get(idx.order.get(i)?);
    for (rank, anchor) in anchors.iter().enumerate().take(4) {
        let Some((_, _, slot)) = anchor.point.as_ref() else {
            continue;
        };
        let Some(origin) = get(*slot) else { continue };
        if anchor.body.len() > 4096 {
            continue;
        }
        let subject = grams(&normalize(&anchor.body));
        if question.is_disjoint(&subject) && anchor.priority.3 < 2 {
            continue;
        }
        for direction in [-1isize, 1] {
            let ask_pair = [
                "答",
                "回复",
                "问",
                "回应",
                "接着",
                "说",
                "那句",
                "顺序",
                "先后",
                "哪句",
                "谁",
                "认了",
                "怎么回",
            ]
            .iter()
            .any(|w| q.contains(w));
            let mut last = origin;
            let mut bridge = false;
            let mut challenge = false;
            for step in 1..=RADIUS {
                let Some(r) = slot
                    .checked_add_signed(direction * step as isize)
                    .and_then(get)
                else {
                    break;
                };
                if r.text.len() > 8192
                    || !adjacent(last, r)
                    || origin.recorded_at_ms.abs_diff(r.recorded_at_ms) > GAP
                {
                    break;
                }
                // A denied, unrelated or missing row is a hard boundary in this walk.
                let Some((label, body)) = visible_raw(a, block, &r.id, q) else {
                    break;
                };
                let words = grams(&normalize(&body));
                let aligned = !words.is_disjoint(&question);
                let shared = words.intersection(&subject).take(2).count();
                let linked = pair(last, r);
                let direct = step == 1 && linked;
                // Retain terse confirmations and the question between two dated
                // utterances. A paired answer cannot open a second search.
                let terse = ask_pair
                    && direct
                    && body.chars().count() <= 15
                    && (anchor.body.chars().count() >= 3 || aligned);
                let revise = revision(&body);
                let explains = step <= 2 && aligned && shared > 0 && ask_pair;
                let clue = body.chars().count() <= 18
                    && step <= 4
                    && origin.recorded_at_ms.abs_diff(r.recorded_at_ms) <= 90_000
                    && [
                        "原因", "动机", "理由", "解释", "问好", "问候", "中间", "先后", "顺序",
                    ]
                    .iter()
                    .any(|w| q.contains(w))
                    && crate::evidence::Query::dialogue_link(q, &body);
                // A short replacement of a noun can correct a previous interpretation
                // without saying "correction". Require a shared non-functional character.
                let restated = step == 1
                    && direction < 0
                    && origin.role == "用户"
                    && body.contains("不是")
                    && question.iter().any(|term| {
                        term.chars().any(|c| {
                            c >= '一' && !"的是我你他有了在吗不".contains(c) && body.contains(c)
                        })
                    });
                let reply_to_challenge = challenge && linked && revise;
                let contextual = clue
                    || aligned
                    || shared > 0
                    || restated
                    || reply_to_challenge
                    || (bridge && linked && revise);
                // A brief acknowledgement can link the answer and its correction.
                // Stop at a fresh question without any common subject.
                let compact = body.trim().chars().count() <= 22;
                let follow = compact
                    && ([
                        "那", "后来", "接着", "改", "所以", "结果", "最后", "然后", "原来", "其实",
                    ]
                    .iter()
                    .any(|x| body.trim().starts_with(x))
                        || [
                            "不对",
                            "说错",
                            "不是",
                            "没做",
                            "还没",
                            "已经",
                            "改了",
                            "刚才",
                            "是的",
                            "是这样",
                            "对了",
                        ]
                        .iter()
                        .any(|x| body.contains(x)));
                if !direct
                    && !contextual
                    && !revise
                    && !follow
                    && (body.ends_with(['?', '？']) || !compact)
                {
                    break;
                }
                let transition = follow && (direct || bridge || (step == 1 && aligned));
                let relevant =
                    direct || contextual || transition || (revise && (step == 1 || bridge));
                if relevant {
                    let strength = if clue && r.role == "用户" {
                        92
                    } else if clue || explains {
                        43
                    } else if terse {
                        39
                    } else if restated
                        || reply_to_challenge
                        || aligned && revise
                        || transition && revise
                    {
                        24
                    } else if linked && revise && bridge {
                        21
                    } else if direct && origin.role == "用户" {
                        18
                    } else if aligned {
                        14
                    } else if revise {
                        11
                    } else if direct {
                        6
                    } else {
                        2
                    };
                    let bonus = if step <= 2 { 4 } else { 0 };
                    let points = anchor.priority.2.min(64) + strength + bonus
                        - 15
                        - rank as i32 * 5
                        - step as i32 * 2;
                    out.push(Candidate {
                        // Mark strong related evidence until the quota is applied.
                        priority: (
                            clue || explains
                                || restated
                                || reply_to_challenge
                                || (strength >= 18 && (bridge || direct || aligned)),
                            0,
                            points,
                            0,
                        ),
                        label,
                        body: body.clone(),
                        point: corrected_point(Some(idx), r),
                    });
                }
                challenge = direction > 0
                    && r.role == "用户"
                    && body.chars().count() <= 32
                    && (aligned
                        || shared > 0
                        || revise
                        || body.contains("不是")
                        || body.contains("还是")
                        || body.contains("怎么")
                        || body.contains("没")
                        || body.contains("都"));
                bridge = challenge
                    || transition
                    || aligned
                    || shared > 0
                    || revise
                    || direct
                    || (bridge && body.chars().count() <= 20);
                if !bridge && (step > 1 || body.chars().count() > 26) {
                    break;
                }
                last = r;
            }
        }
    }
}
fn emit(mut hits: Vec<Candidate>, q: &str) -> Vec<V> {
    hits.sort_by_key(|h| std::cmp::Reverse(h.priority));
    let mut selected: Vec<Candidate> = Vec::new();
    for h in hits {
        if selected
            .iter()
            .any(|x| exchange::equal(&x.label, &x.body, &h.label, &h.body))
        {
            continue;
        }
        selected.push(h);
        if selected.len() == MAX_ITEMS {
            break;
        }
    }
    // Build stable chronological runs BEFORE putting independent groups
    // back into relevance order. Otherwise a highly ranked third utterance
    // can split a question from its reply before the bridge line arrives.
    let timeline = [
        "先后",
        "顺序",
        "排序",
        "先出现",
        "先说",
        "先问",
        "哪个先",
        "谁先",
        "哪次先",
        "中间",
        "先发",
        "时间线",
        "先做",
        "次序",
        "怎么排",
    ]
    .iter()
    .any(|w| q.contains(w));
    let one_thread = selected
        .first()
        .and_then(|h| h.point.as_ref())
        .is_some_and(|p| {
            selected
                .iter()
                .all(|h| h.point.as_ref().is_some_and(|k| k.0 == p.0))
        });
    let mut ranked: Vec<_> = selected.into_iter().enumerate().collect();
    ranked.sort_by(|a, b| a.1.point.cmp(&b.1.point));
    let mut blocks: Vec<(usize, Vec<Candidate>)> = Vec::new();
    for (rank, row) in ranked {
        let mut append = false;
        if let (Some((_, run)), Some((g, t, s))) = (blocks.last(), row.point.as_ref())
            && let (Some((start, ts, ss)), Some(last)) = (run[0].point.as_ref(), run.last())
            && let Some((_, tl, sl)) = last.point.as_ref()
            && start == g
            && t.abs_diff(*ts) <= GAP
            && s.abs_diff(*ss) <= 8
        {
            let near = s.abs_diff(*sl);
            append = near <= 1
                || (near <= 2 && t.abs_diff(*tl) <= 60_000)
                || !grams(&normalize(&row.body)).is_disjoint(&grams(&normalize(&last.body)));
        }
        if append && let Some((best, run)) = blocks.last_mut() {
            *best = (*best).min(rank);
            run.push(row);
        } else {
            blocks.push((rank, vec![row]));
        }
    }
    let ordered = timeline && one_thread && blocks.len() > 1;
    if !ordered {
        blocks.sort_by_key(|b| b.0);
    }
    let mut items = Vec::new();
    for (i, (_, run)) in blocks.into_iter().enumerate() {
        let together = run.len() > 1;
        for h in run {
            let snippet = recall::excerpt(&h.body, q, 1200);
            let mut v = obj([
                ("source", text(&h.label)),
                ("text", text(&snippet)),
                ("excerpt", V::Bool(snippet != h.body)),
            ]);
            if ordered && let V::Object(ref mut map) = v {
                map.insert("chronological".into(), V::Bool(true));
            }
            if (together || ordered)
                && let V::Object(ref mut map) = v
            {
                map.insert("part".into(), text(&char::from(b'A' + i as u8).to_string()));
            }
            items.push(v);
        }
    }
    items
}
pub(super) fn search(
    state: &State,
    a: &Admin,
    q: &str,
    extra: Option<&(Vec<KnowledgeRecord>, Vec<Original>, &'static str)>,
    qq_ids: Option<&[String]>,
) -> Vec<V> {
    let mut block = a.history_restricted_sources(S, "");
    block.extend(a.history_restricted_sources(S, q));
    let words = Query::new(q);
    let intent = super::super::trust::Intent::new(q);
    let field = crate::evidence::answer_field::Need::parse(q);
    let context = crate::evidence::context_rank::Context::new(q);
    let terms = grams(&normalize(q));
    let mut probes = terms.clone();
    if words.dialogue_eligible() && terms.len() >= 2 {
        // Index probes stay capped in dialogue_slots. Synonyms nominate only,
        // the authorized source body still needs independent matching clues.
        for term in words.dialogue_probes().take(32) {
            if term.chars().count() >= 2 {
                probes.insert(term.to_owned());
            }
        }
    }
    let score = |(label, body): (String, String),
                 semantic: bool,
                 prior: i32,
                 r: Option<&Original>|
     -> Option<Candidate> {
        if !intent.permits(&body) {
            return None;
        }
        let s = normalize(&body);
        let m = words.measure(&s)?;
        if m.score == 0 && !semantic || field.as_ref().is_some_and(|f| !f.permits(&body)) {
            return None;
        }
        let role = label.strip_prefix("本人私聊 · ").unwrap_or("");
        let overlap = if r.is_some() {
            terms.iter().filter(|k| s.contains(*k)).take(6).count() as i32
        } else {
            0
        };
        let support = if r.is_some() && words.dialogue_eligible() && terms.len() >= 2 {
            let concepts = words.dialogue_support(&s);
            // Preserve multi-cue paraphrases and a literal, explicitly
            // requested revision without boosting every generic common word.
            let change = requested_change(q, &body);
            if change {
                72
            } else if concepts >= 2 && overlap < 2 {
                56
            } else {
                0
            }
        } else {
            0
        };
        let priority = (
            m.score >= 1000,
            m.pairs,
            context.affinity(&body, role) + prior + overlap * 11 + support,
            m.score,
        );
        Some(Candidate {
            priority,
            label,
            body,
            point: r.and_then(|v| corrected_point(a.sources.get(S), v)),
        })
    };
    let mut hits = Vec::new();
    let focus = exchange::Focus::new(q);
    let mut choices = exchange::Choices::default();
    for (i, row) in state.rows.iter().enumerate().rev() {
        let Some((label, body)) = resolve(a, &block, row, q).and_then(|x| exchange::project(q, x))
        else {
            continue;
        };
        if let Some(f) = &focus
            && intent.permits(&body)
            && field.as_ref().is_none_or(|v| v.permits(&body))
        {
            let time = get(row, "source")
                .ok()
                .and_then(|id| a.sources.get(S)?.get(id))
                .map_or_else(|| exchange::shared_at(row, i), |r| r.recorded_at_ms);
            choices.push(f, time, &label, &body);
        }
        if let Some(h) = score((label, body), false, 0, None) {
            // Bound space even for a large list of selected notes.
            if hits
                .iter()
                .any(|x: &Candidate| x.label == h.label && x.body == h.body)
            {
                continue;
            }
            hits.push(h);
            if hits.len() > MAX_ITEMS {
                hits.sort_by_key(|h| std::cmp::Reverse(h.priority));
                hits.truncate(MAX_ITEMS)
            }
        }
    }
    if let Some(f) = &focus {
        if (extra.is_some() || qq_ids.is_some())
            && let Some(idx) = a.sources.get(S)
        {
            let mut ids = HashSet::new();
            let query = grams(&f.probes());
            for slot in idx.postings.dialogue_slots(&query) {
                if let Some(k) = idx.order.get(slot) {
                    ids.insert(k.as_str());
                }
            }
            if let Some((_, raw, _)) = extra {
                ids.extend(raw.iter().map(|r| r.id.as_str()));
            }
            if let Some(known) = qq_ids {
                ids.extend(known.iter().map(String::as_str));
            }
            let mut ids = ids.into_iter().collect::<Vec<_>>();
            ids.sort_unstable();
            for id in ids {
                if let Some(r) = idx.get(id)
                    && r.role == "用户"
                    && r.text.len() <= 1024
                    && a.votes.get(S, q, id) >= 0
                    && let Some((label, body)) = visible_raw(a, &block, id, q)
                    && intent.permits(&body)
                    && field.as_ref().is_none_or(|v| v.permits(&body))
                {
                    choices.push(f, r.recorded_at_ms, &label, &body);
                }
            }
        }
        let focused = choices.finish(f);
        if !focused.is_empty() || f.strict() {
            return emit(
                focused
                    .into_iter()
                    .map(|(label, body)| Candidate {
                        priority: (true, 255, 0, 0),
                        label,
                        body,
                        point: None,
                    })
                    .collect(),
                q,
            );
        }
    }
    if let Some((facts, raw, mode)) = extra {
        // A chain is all or nothing, including the separate agent disclosure
        // rules and the human-only projection. Never emit hidden intermediates.
        let path = a.relation_path(S, q, None);
        if path.len() >= 2 && path.iter().all(|p| raw.iter().any(|r| r.id == p.row.id)) {
            let packet = path
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let (label, body) = visible_raw(a, &block, &p.row.id, q)?;
                    if body != p.row.text.trim() || body.len() > 1000 {
                        return None;
                    }
                    Some(obj([
                        ("source", text(&label)),
                        ("text", text(&body)),
                        ("excerpt", V::Bool(false)),
                        ("link_step", V::Number((i + 1).to_string())),
                        ("evidence_use", text("linked_source")),
                    ]))
                })
                .collect::<Option<Vec<_>>>();
            if let Some(packet) = packet {
                return packet;
            }
        }
        let semantic = mode.starts_with("semantic");
        for f in facts {
            if let Some(h) = visible_fact(a, &block, &f.id.to_string(), q)
                .and_then(|x| score(x, semantic, 0, None))
            {
                hits.push(h)
            }
        }
        let mut anchors = Vec::new();
        // Only a verified raw source already in the packet may anchor its
        // chosen historical version. Do not re-rank purely by word overlap.
        let temporal = intent.version_query();
        for (i, r) in raw.iter().take(MAX_SEEDS).enumerate() {
            if let Some(h) = visible_raw(a, &block, &r.id, q)
                .and_then(|x| score(x, semantic, 24 / (i as i32 + 1), Some(r)))
            {
                let mut h = h;
                if i == 0 && temporal {
                    h.priority.2 += 180;
                    h.priority.1 = h.priority.1.saturating_add(1)
                }
                anchors.push(h)
            }
        }
        if field.is_none() && !intent.constrained() && words.dialogue_eligible() {
            if let Some(idx) = a.sources.get(S) {
                let mut budget = 64 * 1024;
                for slot in idx.postings.dialogue_slots(&probes) {
                    let Some(r) = idx.order.get(slot).and_then(|k| idx.get(k)) else {
                        continue;
                    };
                    if r.text.len() > 4096
                        || r.text.len() > budget
                        || raw.iter().any(|v| v.id == r.id)
                    {
                        continue;
                    }
                    budget -= r.text.len();
                    let Some(x) = visible_raw(a, &block, &r.id, q) else {
                        continue;
                    };
                    let body = normalize(&x.1);
                    let count = terms.iter().filter(|t| body.contains(*t)).take(4).count();
                    let changes = requested_change(q, &body);
                    if count < 2 && words.dialogue_support(&body) < 2 && !changes {
                        continue;
                    }
                    if let Some(h) = score(x, false, 6 + 3 * count as i32, Some(r)) {
                        anchors.push(h)
                    }
                }
            }
            anchors.sort_by_key(|h| std::cmp::Reverse(h.priority));
            if terms.len() >= 4 && anchors.len() >= 4 && !temporal {
                let mut covered = HashSet::new();
                for i in 0..3 {
                    if i > 0 {
                        let weight = |h: &Candidate| {
                            let n = terms
                                .iter()
                                .filter(|t| !covered.contains(*t) && h.body.contains(*t))
                                .take(3)
                                .count() as i32;
                            (
                                h.priority.0,
                                h.priority.1,
                                h.priority.2.saturating_add(14 * n),
                                h.priority.3,
                            )
                        };
                        if let Some(k) = (i..anchors.len())
                            .min_by_key(|k| std::cmp::Reverse(weight(&anchors[*k])))
                        {
                            anchors[i..=k].rotate_right(1);
                        }
                    }
                    covered.extend(
                        terms
                            .iter()
                            .filter(|t| anchors[i].body.contains(*t))
                            .cloned(),
                    );
                }
            }
            anchors.truncate(MAX_SEEDS);
            let mut related = Vec::new();
            collect_neighbors(a, &block, q, &anchors, &mut related);
            // Reserve three independent evidence slots before filling in a
            // conversation. A cluster of weak echoes cannot crowd them out.
            let limit = anchors
                .get(2)
                .map_or(i32::MAX, |x| x.priority.2.saturating_sub(1));
            let mut reserved = 0;
            // Keep one copy of a neighbouring line so the same acknowledgement
            // cannot consume both reserved response positions.
            let mut touched = HashSet::new();
            related.sort_by_key(|h| std::cmp::Reverse(h.priority));
            for h in &mut related {
                let keep = h.priority.0
                    && reserved < 2
                    && !anchors.iter().take(3).any(|a| a.point == h.point)
                    && touched.insert(h.point.clone());
                if keep {
                    reserved += 1;
                }
                h.priority.0 = false;
                h.priority.2 = h.priority.2.min(limit);
                if keep {
                    h.priority.1 = 1;
                }
            }
            // Open dialogue has no constrained field matches. Its first
            // independent matches precede reserved replies, then normal rank.
            for (rank, h) in anchors.iter_mut().enumerate() {
                if rank < 3 {
                    h.priority.1 = 2;
                    continue;
                } else if h.priority.0 {
                    h.priority.2 = h.priority.2.saturating_add(12);
                }
                h.priority.0 = false;
            }
            hits.extend(related);
        }
        hits.extend(anchors);
    }
    // Only candidates admitted above qualify. Preserve conversation order
    // inside a run and carry the role, not the id, into the prompt.
    if let Some(idx) = a.sources.get(S) {
        let vote = |c: &Candidate| {
            c.point
                .as_ref()
                .and_then(|(_, _, slot)| idx.order.get(*slot))
                .map_or(0, |id| a.votes.get(S, q, id))
        };
        for item in &mut hits {
            let v = vote(item);
            let score = intent.direction(&item.body);
            if v != 0 || score != 0 {
                let up = if v != 0 { v > 0 } else { score > 0 };
                item.priority.0 = up;
                item.priority.1 = if up { if v > 0 { 255 } else { 254 } } else { 0 };
                item.priority.2 = if up { item.priority.2 } else { i32::MIN / 2 };
            }
        }
    }
    if hits.is_empty()
        && let Some((_, raw, mode)) = extra
        && mode.starts_with("semantic")
        && raw.len() == 1
        && let Some(r) = raw.first()
        && r.role == "用户"
        && a.votes.get(S, q, &r.id) >= 0
        && let Some((_, body)) = visible_raw(a, &block, &r.id, q)
        && body == r.text.trim()
        && intent.permits(&body)
        && field
            .as_ref()
            .is_some_and(|f| !f.permits(&body) && f.lead_permitted(&body))
    {
        let snippet = recall::excerpt(&body, q, 900);
        return vec![obj([
            ("source", text("本人私聊 · 相关线索，所问细节未核实")),
            ("text", text(&snippet)),
            ("excerpt", V::Bool(snippet != body)),
            ("evidence_use", text("related")),
        ])];
    }
    emit(hits, q)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn openapi_describes_optional_search_metadata() {
        let spec = crate::json::parse(include_str!("../agents/openapi.json")).unwrap();
        let mut items = &spec;
        for key in [
            "paths",
            "/search",
            "post",
            "responses",
            "200",
            "content",
            "application/json",
            "schema",
            "properties",
            "memories",
            "items",
        ] {
            items = items
                .get(key)
                .unwrap_or_else(|| panic!("missing schema path {key}"));
        }
        let fields = items.get("properties").unwrap();
        let required = items.get("required").and_then(V::as_array).unwrap();
        for (key, kind) in [
            ("part", "string"),
            ("chronological", "boolean"),
            ("link_step", "integer"),
            ("evidence_use", "string"),
        ] {
            assert_eq!(
                fields
                    .get(key)
                    .and_then(|v| v.get("type"))
                    .and_then(V::as_str),
                Some(kind),
                "{key}"
            );
            assert!(!required.iter().any(|v| v.as_str() == Some(key)));
        }
        let uses = fields
            .get("evidence_use")
            .unwrap()
            .get("enum")
            .unwrap()
            .as_array()
            .unwrap();
        for label in ["linked_source", "related"] {
            assert!(uses.iter().any(|v| v.as_str() == Some(label)));
        }
    }

    fn row(slot: u64, who: &str, room: &str, role: &str) -> Original {
        Original {
            id: format!("private-ref-{slot}"),
            when: 0,
            recorded_at_ms: 10000 + slot,
            archive_order: slot,
            channel: "QQ".into(),
            role: role.into(),
            text: "测试内容".into(),
            external: Some(stringify(&V::Array(vec![
                text("QQ"),
                text(who),
                text(room),
                text("pair"),
                text(role),
            ]))),
        }
    }
    #[test]
    fn bounded_identity_and_time() {
        let old = row(1, "a", "one", "用户");
        let mut next = row(2, "a", "one", "助手");
        assert!(adjacent(&old, &next) && pair(&old, &next));
        assert!(!adjacent(&old, &row(2, "b", "one", "助手")));
        assert!(!adjacent(&old, &row(2, "a", "two", "助手")));
        assert!(!adjacent(&old, &row(2, "a", "one", "用户")));
        assert!(!adjacent(&old, &row(3, "a", "one", "助手")));
        next.recorded_at_ms = old.recorded_at_ms;
        assert!(adjacent(&old, &next));
        next.recorded_at_ms -= 1;
        assert!(!adjacent(&old, &next));
        next.recorded_at_ms += GAP + 5;
        assert!(!adjacent(&old, &next));
        next.external = None;
        assert!(!adjacent(&old, &next));
    }
    #[test]
    fn seconds_vs_milliseconds() {
        let mut first = row(0, "owner", "primary", "用户");
        let mut next = row(1, "owner", "primary", "助手");
        next.recorded_at_ms = first.recorded_at_ms - 85;
        assert!(adjacent(&first, &next) && adjacent(&next, &first));
        let mut idx = SourceIndex::default();
        idx.insert(first.clone());
        idx.insert(next.clone());
        assert!(corrected_point(Some(&idx), &first) < corrected_point(Some(&idx), &next));
        assert_eq!(next.recorded_at_ms, 9915);
        first.recorded_at_ms += 1;
        assert!(!adjacent(&first, &next));
        first.recorded_at_ms = 10000;
        next.recorded_at_ms = 9000;
        assert!(!adjacent(&first, &next));
    }
    #[test]
    fn same_quote_both_roles_and_later_correction() {
        let hit = |i: u64, s: &str, r: &str| Candidate {
            priority: (false, 0, i as i32, 1),
            point: part(&row(i, "opaque", "same", r)),
            label: r.into(),
            body: s.into(),
        };
        let items = emit(
            vec![
                hit(3, "更正到周四", "用户"),
                hit(2, "周三", "助手"),
                hit(1, "周三", "用户"),
            ],
            "周三",
        );
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].get("source").and_then(V::as_str), Some("用户"));
        assert_eq!(items[1].get("source").and_then(V::as_str), Some("助手"));
        assert_eq!(items[2].get("text").and_then(V::as_str), Some("更正到周四"));
        for i in items {
            assert!(!stringify(&i).contains("opaque"));
            assert_eq!(i.get("part").and_then(V::as_str), Some("A"));
        }
    }
    #[test]
    fn modal_does_not_turn_a_plan_into_an_observation() {
        assert!(requested_change("不再出门", "明天不会再出门了"));
        assert!(!requested_change("不再出门", "不会再添设备"));
        assert!(!requested_change("恢复", "旁边的复印店"));
    }

    #[test]
    fn chronology_not_score_and_unrelated_undated_do_not_mix() {
        let row = |n, score, s: &str| Candidate {
            priority: (false, 0, score, 1),
            label: "助手".into(),
            body: s.into(),
            point: Some(("thread".into(), n, score as usize)),
        };
        let question = "到工作室、签字、交接的先后顺序";
        let seq = emit(
            vec![
                row(101, 2, "去了工作室"),
                row(301, 4, "签了名"),
                row(GAP + 1000, 6, "交接完毕"),
            ],
            question,
        );
        assert_eq!(seq[0].get("text").and_then(V::as_str), Some("去了工作室"));
        assert_eq!(seq[1].get("part").and_then(V::as_str), Some("A"));
        assert_eq!(seq[2].get("part").and_then(V::as_str), Some("B"));
        assert!(seq.iter().all(|r| r.get("chronological").is_some()));
        let mut foreign = row(900, 1, "另一段");
        foreign.point.as_mut().unwrap().0 = "other".into();
        let seq = emit(vec![foreign, row(1200, 4, "本段")], question);
        assert!(seq.iter().all(|r| r.get("chronological").is_none()));
        assert_eq!(seq[0].get("text").and_then(V::as_str), Some("本段"));
    }

    #[test]
    fn independent_undated_rows_and_bounded_packets() {
        let items = emit(
            (1..100)
                .map(|i| Candidate {
                    priority: (false, 0, i, 1),
                    label: "用户".into(),
                    body: format!("材料第{i}份"),
                    point: None,
                })
                .collect(),
            "材料",
        );
        assert_eq!(items.len(), 6);
        assert!(items.iter().all(|v| v.get("part").is_none()));
    }
}
