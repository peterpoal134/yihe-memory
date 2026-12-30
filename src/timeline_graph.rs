//! Source-bound temporal relations. Derived only in memory on journal replay
//! and insertion. No facts inferred from a question or from the assistant.
use super::{Admin, OWNER_CHAT_SCOPE, Original, SourceIndex, continuity, parse, recall};
use crate::evidence::{self, Query, event_frame};
use std::collections::{BTreeMap, HashMap, HashSet};
type Interval = (Option<u32>, Option<u32>);
#[derive(Debug)]
struct Assertion {
    source: usize,
    value: String,
    window: Interval,
    replace: bool,
}
#[derive(Default)]
pub(super) struct Graph {
    nodes: HashMap<String, BTreeMap<String, Vec<Assertion>>>,
    joined: HashMap<String, Vec<Assertion>>,
    starts: HashSet<(char, char)>,
}
#[derive(Clone, Debug)]
pub(crate) struct Link<'a> {
    pub row: &'a Original,
    pub subject: &'a str,
    pub relation: &'a str,
    pub value: &'a str,
    pub window: Interval,
}
impl Link<'_> {
    pub fn description(&self) -> String {
        let (start, end) = self.window;
        let mut label = format!("{} → {} → {}", self.subject, self.relation, self.value);
        if let Some(d) = start {
            label.push_str(&format!(" · 自 {d}"))
        }
        if let Some(d) = end {
            label.push_str(&format!(" · 止于 {d}（不含）"))
        }
        label
    }
}
fn atom(text: &str, max: usize) -> Option<&str> {
    let text = text
        .trim()
        .trim_matches(['《', '》', '“', '”', '「', '」', '"']);
    let len = text.chars().count();
    (len >= 2
        && len <= max
        && text
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '·' | ' ' | '/' | '.'))
        && !text.chars().all(char::is_numeric))
    .then_some(text)
}
// Parse an assertion by its structure, independent of the vocabulary of the
// entity, property, channel or query. Omit compound and negated assertions.
fn assertion(s: &str) -> Option<(&str, &str, &str, bool)> {
    let s = s.trim();
    if s.contains(['?', '？', '!', '！', '\n', '\r'])
        || s.contains("不是")
        || s.contains("并非")
        || s.contains("不再")
    {
        return None;
    }
    for sep in ["->", "→", "|"] {
        if s.contains(sep) {
            let mut it = s.split(sep);
            let t = (
                atom(it.next()?, 32)?,
                atom(it.next()?, 20)?,
                atom(it.next()?, 48)?,
                false,
            );
            return it.next().is_none().then_some(t);
        }
    }
    let (owner, rest) = s
        .split_once('的')
        .or_else(|| s.split_once('.'))
        .unwrap_or(("", s));
    let owner = if owner.is_empty() {
        ""
    } else {
        atom(owner, 32)?
    };
    let mut split = None;
    for (delimiter, update) in [
        ("更正为", true),
        ("更新为", true),
        ("改成了", true),
        ("改成", true),
        ("改为了", true),
        ("改为", true),
        ("换成了", true),
        ("换成", true),
        ("调整为", true),
        ("是", false),
        ("为", false),
        ("=", false),
        ("：", false),
        (":", false),
    ] {
        if let Some((k, v)) = rest.split_once(delimiter)
            && split.is_none_or(|(prev, _, _): (&str, &str, bool)| k.len() < prev.len())
        {
            split = Some((k, v, update));
        }
    }
    let (relation, value, changed) = split?;
    if relation.contains('的')
        || value.contains("的是")
        || value.contains("或者")
        || value.contains("还是")
    {
        return None;
    }
    if owner.is_empty() && !changed {
        return None;
    }
    Some((
        owner,
        atom(relation, if owner.is_empty() { 52 } else { 20 })?,
        atom(value, 48)?,
        changed,
    ))
}
fn key(s: &str) -> String {
    s.to_ascii_lowercase()
}
fn pair(s: &str) -> Option<(char, char)> {
    let mut i = s.chars();
    Some((i.next()?, i.next()?))
}
fn peer(r: &Original) -> Option<(String, String)> {
    if let Some(raw) = r.external.as_deref() {
        let v = parse(raw).ok()?;
        let a = v.as_array()?;
        if !matches!(a.len(), 4 | 5)
            || a[0].as_str()? != r.channel
            || a[1].as_str()?.is_empty()
            || a[2].as_str()?.is_empty()
        {
            return None;
        }
        if a.len() == 5 && a[4].as_str()? != r.role {
            return None;
        }
        Some((r.channel.clone(), a[1].as_str()?.to_owned()))
    } else if !r.id.starts_with("msg-legacy-")
        && matches!(
            r.channel.as_str(),
            "手动" | "本机" | "手动录入" | super::OWNER_CHAT_CHANNEL
        )
    {
        Some((r.channel.clone(), String::new()))
    } else {
        None
    }
}
impl Graph {
    pub(super) fn index(&mut self, source: usize, r: &Original) {
        if r.role != "用户"
            || r.text.len() > 1024
            || peer(r).is_none()
            || evidence::strength(evidence::kind(r)) != 2
            || continuity::human(&r.text) != Some(r.text.trim())
        {
            return;
        }
        let text = r.text.trim().trim_end_matches(['。', '；', ';']);
        if text.contains(['。', '；', ';', '\r', '\n']) {
            return;
        }
        let Some(window) = event_frame::relation_window(text) else {
            return;
        };
        if window == (None, None) && text.contains([',', '，']) {
            return;
        }
        let mut statement = None;
        for part in text.split(['，', ',']) {
            if let Some(edge) = assertion(part) {
                if statement.replace(edge).is_some() {
                    return;
                }
            } else if !part.trim().is_empty() && !part.chars().any(|c| c.is_ascii_digit()) {
                return;
            }
        }
        let Some((subject, predicate, value, replace)) = statement else {
            return;
        };
        if subject.is_empty() {
            // Keep unsegmented replacements separate. Their boundary comes
            // only from an independently authorized, fully stated predicate.
            self.joined
                .entry(key(predicate))
                .or_default()
                .push(Assertion {
                    source,
                    value: value.to_owned(),
                    window,
                    replace,
                });
            return;
        }
        let subject = key(subject);
        let Some(prefix) = pair(&subject) else { return };
        self.starts.insert(prefix);
        self.nodes
            .entry(subject)
            .or_default()
            .entry(key(predicate))
            .or_default()
            .push(Assertion {
                source,
                value: value.to_owned(),
                window,
                replace,
            });
    }
    fn roots<'a>(&'a self, q: &str) -> Option<Vec<&'a str>> {
        let mut roots = Vec::new();
        let mut chars = q.char_indices().map(|(i, _)| i).collect::<Vec<_>>();
        chars.push(q.len());
        for (i, &lo) in chars.iter().enumerate() {
            if !pair(&q[lo..]).is_some_and(|p| self.starts.contains(&p)) {
                continue;
            }
            let max = (i + 32).min(chars.len() - 1);
            for &hi in chars[i + 2..=max].iter().rev() {
                if let Some((s, _)) = self.nodes.get_key_value(&q[lo..hi]) {
                    if (lo > 0
                        && q.as_bytes()[lo - 1].is_ascii_alphanumeric()
                        && q.as_bytes()[lo].is_ascii_alphanumeric())
                        || (hi < q.len()
                            && q.as_bytes()[hi].is_ascii_alphanumeric()
                            && q.as_bytes()[hi - 1].is_ascii_alphanumeric())
                    {
                        continue;
                    }
                    if !roots.contains(&s.as_str()) {
                        roots.push(s.as_str())
                    }
                    if roots.len() > 10 {
                        return None;
                    }
                }
            }
        }
        Some(roots)
    }
}
struct Search<'a, 'b> {
    index: &'a SourceIndex,
    db: &'a Admin,
    scope: &'b str,
    thread: Option<&'b str>,
    raw: &'b str,
    question: String,
    blocked: HashSet<String>,
    day: (u32, u32),
    budget: usize,
}
impl<'a> Search<'a, '_> {
    // Competing values without an explicit transition stay unresolved. At a
    // boundary where local dates can disagree, prefer no path to a wrong one.
    fn select(
        &mut self,
        joined: Option<&'a Vec<Assertion>>,
        rows: &'a [Assertion],
        owner: Option<&(String, String)>,
    ) -> Result<Option<(&'a Original, &'a Assertion)>, ()> {
        let mut choices = Vec::new();
        let mut has_schema = false;
        for (explicit, edge) in rows
            .iter()
            .map(|e| (true, e))
            .chain(joined.into_iter().flatten().map(|e| (false, e)))
        {
            self.budget = self.budget.checked_sub(1).ok_or(())?;
            let Some(row) = self
                .index
                .order
                .get(edge.source)
                .and_then(|id| self.index.get(id))
            else {
                continue;
            };
            if self.thread.is_some() && row.derivation_group().as_deref() != self.thread {
                continue;
            }
            if self.blocked.contains(&row.id)
                || !self.db.source_usable(self.scope, &row.id, self.raw)
                || !self.db.source_usable(self.scope, &row.id, "")
                || !recall::belongs(row, self.thread, self.scope)
                || self.db.votes.get(self.scope, self.raw, &row.id) < 0
                || owner.is_some_and(|o| peer(row).as_ref() != Some(o))
            {
                continue;
            }
            has_schema |= explicit;
            let covers = |day| {
                edge.window.0.is_none_or(|a| a <= day) && edge.window.1.is_none_or(|b| day < b)
            };
            if covers(self.day.0) != covers(self.day.1) {
                return Err(());
            }
            if covers(self.day.0) {
                choices.push((row, edge))
            }
        }
        if !has_schema {
            return Ok(None);
        }
        choices.sort_unstable_by_key(|(r, e)| (e.window.0, r.recorded_at_ms, r.archive_order));
        let Some((last, win)) = choices.pop() else {
            return Ok(None);
        };
        // A later archive entry proves a revision but cannot date it in the
        // world. Never date an undated change by the message's timestamp.
        if self.day.0 == self.day.1
            && win.window == (None, None)
            && choices.iter().any(|(_, e)| e.value != win.value)
        {
            return Err(());
        }
        let Some(person) = peer(last) else {
            return Ok(None);
        };
        let mut superseded = win.replace;
        for (row, edge) in choices.into_iter().rev() {
            if peer(row).as_ref() != Some(&person) {
                return Err(());
            }
            if self.thread.is_some() && row.derivation_group() != last.derivation_group() {
                return Err(());
            }
            let newer_start = win.window.0.is_some() && win.window.0 > edge.window.0;
            if !superseded && !newer_start && key(&win.value) != key(&edge.value) {
                return Err(());
            }
            superseded |= edge.replace;
        }
        Ok(Some((last, win)))
    }
    fn walk(
        &mut self,
        subject: &'a str,
        after: usize,
        owner: Option<&(String, String)>,
        path: &mut Vec<Link<'a>>,
        best: &mut Vec<Link<'a>>,
        tie: &mut bool,
    ) -> Result<(), ()> {
        if path.len() >= 3 || path.iter().any(|h| h.subject == subject) {
            return Ok(());
        }
        let Some(props) = self.index.graph.nodes.get(subject) else {
            return Ok(());
        };
        for (property, claims) in props {
            self.budget = self.budget.checked_sub(1).ok_or(())?;
            let Some(start) = self.question[after..].find(property.as_str()) else {
                continue;
            };
            let end = after + start + property.len();
            let Some((row, active)) = self.select(
                self.index.graph.joined.get(&format!("{subject}{property}")),
                claims,
                owner,
            )?
            else {
                continue;
            };
            if path.iter().any(|e| e.row.id == row.id) {
                continue;
            }
            if let Some(prev) = path.last()
                && (self.thread.is_some() || self.scope != OWNER_CHAT_SCOPE)
                && row.derivation_group() != prev.row.derivation_group()
            {
                continue;
            }
            let who = peer(row).ok_or(())?;
            path.push(Link {
                row,
                subject,
                relation: property,
                value: &active.value,
                window: active.window,
            });
            if path.len() > best.len() {
                best.clone_from(path);
                *tie = false
            } else if path.len() == best.len()
                && !path
                    .iter()
                    .zip(best.iter())
                    .all(|(a, b)| a.row.id == b.row.id)
            {
                *tie = true
            }
            if let Some((next, _)) = self.index.graph.nodes.get_key_value(&key(&active.value)) {
                self.walk(next, end, Some(&who), path, best, tie)?;
            }
            path.pop();
        }
        Ok(())
    }
}
impl Admin {
    pub(crate) fn relation_path<'a>(
        &'a self,
        scope: &str,
        q: &str,
        thread: Option<&str>,
    ) -> Vec<Link<'a>> {
        if q.len() > 768 || q.chars().count() < 4 {
            return vec![];
        }
        let Some(index) = self.sources.get(scope) else {
            return vec![];
        };
        if index.graph.nodes.is_empty() {
            return vec![];
        }
        let question = key(q);
        let Some(roots) = index.graph.roots(&question) else {
            return vec![];
        };
        if roots.is_empty() {
            return vec![];
        }
        let query = Query::new(q);
        if query.previous || query.earliest {
            return vec![];
        }
        let Some(day) = event_frame::query_days(q) else {
            return vec![];
        };
        let mut blocked = self.history_restricted_sources(scope, q);
        blocked.extend(self.history_restricted_sources(scope, ""));
        let mut search = Search {
            index,
            db: self,
            scope,
            thread,
            raw: q,
            question,
            blocked,
            day,
            budget: 384,
        };
        let mut best = Vec::new();
        let mut tie = false;
        for subject in roots {
            let after = search.question.find(subject).unwrap() + subject.len();
            if search
                .walk(subject, after, None, &mut vec![], &mut best, &mut tie)
                .is_err()
            {
                return vec![];
            }
        }
        if tie {
            return vec![];
        }
        best
    }
}

#[cfg(test)]
mod projection_tests {
    use super::*;
    const S: &str = OWNER_CHAT_SCOPE;
    fn store(f: impl FnOnce(&mut Admin, &std::path::Path)) {
        let path = std::env::temp_dir().join(format!(
            "relation-check-{}-{}",
            std::process::id(),
            super::super::nanos()
        ));
        let mut a = Admin::open(&path).unwrap();
        f(&mut a, &path);
        drop(a);
        std::fs::remove_dir_all(&path).unwrap();
    }
    fn add(a: &mut Admin, t: &str) -> String {
        a.ingest(S, "手动", "用户", t).unwrap()
    }
    #[test]
    fn relationships_follow_edges_not_position_or_query_template() {
        store(|a, _| {
            for i in 0..18 {
                let (x, y, z) = (format!("P{i}X"), format!("T{i}X"), format!("N{i}X"));
                add(a, &format!("{y}.section = {z}"));
                add(a, &format!("{x} -> editor -> {y}"));
                add(a, &format!("{z} | office | Lathe{i}"));
                for q in [
                    format!("route {x} editor section office"),
                    format!("{x} 的 editor / section / office 如何关联"),
                ] {
                    let path = a.relation_path(S, &q, None);
                    assert_eq!(path.len(), 3, "{q}");
                    assert_eq!(path[2].value, format!("Lathe{i}"));
                    let rows = a.raw_hits(
                        S,
                        &q,
                        None,
                        crate::admin::recall::RecallCandidates {
                            semantic: &[],
                            lexical: vec![],
                            facts: &[],
                        },
                        true,
                    );
                    assert_eq!(rows.len(), 3);
                    assert_eq!(rows[0].id, path[2].row.id);
                }
            }
        })
    }
    #[test]
    fn active_edge_replaces_only_a_comparable_version_and_rebuilds() {
        store(|a, path| {
            let q = "晚棠站的负责人对应的办公楼";
            let a1 = add(a, "晚棠站的负责人是立冬。");
            add(a, "立冬的办公楼是琥珀楼。");
            assert_eq!(a.relation_path(S, q, None).last().unwrap().value, "琥珀楼");
            let bridge = add(a, "晚棠站的负责人改为仲夏。");
            let dest = add(a, "仲夏的办公楼是薄荷楼。");
            let p = a.relation_path(S, q, None);
            assert_eq!(p.len(), 2);
            assert_eq!(p[0].row.id, bridge);
            assert_eq!(p[1].row.id, dest);
            assert_ne!(p[0].row.id, a1);
            let root = path.with_extension("copy");
            let other = Admin::open(&root).unwrap();
            drop(std::mem::replace(a, other));
            *a = Admin::open(path).unwrap();
            std::fs::remove_dir_all(&root).unwrap();
            assert_eq!(a.relation_path(S, q, None).len(), 2);
            a.remove_from_recall(S, &dest).unwrap();
            assert!(a.relation_path(S, q, None).len() < 2);
            a.remove_from_recall(S, &bridge).unwrap();
            assert!(
                a.relation_path(S, q, None)
                    .iter()
                    .all(|x| x.row.id != bridge && x.row.id != dest)
            );
        })
    }
    #[test]
    fn explicit_calendar_and_unmarked_conflicts_are_not_archive_recency() {
        store(|a, _| {
            add(a, "2026年1月1日起，灯塔的保管人是北辰。");
            add(a, "2026年7月1日起，灯塔的保管人是南舟。");
            add(a, "北辰的班组是甲组。");
            add(a, "南舟的班组是乙组。");
            let q = "灯塔的保管人的班组";
            let on = |day: &str| {
                a.relation_path(S, &format!("{day} {q}"), None)
                    .last()
                    .map(|x| x.value.to_owned())
            };
            assert_eq!(on("2026-06-30").as_deref(), Some("甲组"));
            assert_eq!(on("2026-07-01").as_deref(), Some("乙组"));
            assert!(on("2025-07-01").is_none());
            assert!(on("2026-02-30").is_none());
            add(a, "南舟的班组是丙组。");
            assert!(
                a.relation_path(S, &format!("2026-07-04 {q}"), None)
                    .is_empty()
            );
        })
    }
    #[test]
    fn every_link_requires_same_actor_and_full_disclosure() {
        store(|a, _| {
            let first = a
                .ingest_external(
                    S,
                    crate::admin::ExternalEvent {
                        channel: "QQ",
                        sender: "A",
                        conversation: "room1",
                        external_id: "e1",
                    },
                    "用户",
                    "纸鹤的编辑是景明。",
                )
                .unwrap();
            let q = "纸鹤的编辑的单位";
            let thread = recall::group("QQ", "A", "room1");
            for (i, (who, role)) in [("B", "用户"), ("A", "助手")].into_iter().enumerate() {
                a.ingest_external(
                    S,
                    crate::admin::ExternalEvent {
                        channel: "QQ",
                        sender: who,
                        conversation: "room2",
                        external_id: &format!("e{i}"),
                    },
                    role,
                    "景明的单位是水杉社。",
                )
                .unwrap();
                assert!(a.relation_path(S, q, None).len() < 2)
            }
            let second = a
                .ingest_external(
                    S,
                    crate::admin::ExternalEvent {
                        channel: "QQ",
                        sender: "A",
                        conversation: "room2",
                        external_id: "e9",
                    },
                    "用户",
                    "景明的单位是春叶社。",
                )
                .unwrap();
            assert_eq!(a.relation_path(S, q, None).len(), 2);
            assert!(a.relation_path(S, q, Some(&thread)).len() < 2);
            assert!(
                a.relation_path(super::super::SCOPES[1].0, q, None)
                    .is_empty()
            );
            let path = a.relation_path(S, q, None);
            assert_eq!(path[0].row.id, first);
            assert_eq!(path[1].row.id, second);
            super::super::mutate(
                a,
                "/source-control",
                &super::super::Fields::from([
                    ("scope".into(), S.into()),
                    ("id".into(), second.clone()),
                    ("disclosure".into(), "never".into()),
                    ("topic".into(), "".into()),
                ]),
                None,
            )
            .unwrap();
            assert!(a.relation_path(S, q, None).len() < 2);
            let hits = a.raw_hits(
                S,
                q,
                None,
                crate::admin::recall::RecallCandidates {
                    semantic: &[(3, 0.91)],
                    lexical: vec![],
                    facts: &[],
                },
                false,
            );
            assert!(!hits.iter().any(|r| r.id == second));
        })
    }
    #[test]
    fn no_inferred_edges_from_question_assistant_or_cycle() {
        store(|a, _| {
            a.ingest(S, "手动", "助手", "松影的桥接是银江。").unwrap();
            add(a, "松影的桥接是银江吗？");
            add(a, "松影的桥接可能是银江。");
            add(a, "银江的桥接是松影。");
            assert!(a.relation_path(S, "松影的桥接的桥接", None).is_empty());
            add(a, "松影的桥接是银江。");
            assert!(a.relation_path(S, "松影的桥接的桥接的桥接", None).len() <= 2);
        })
    }

    #[test]
    fn closed_range_and_compact_replacements_stay_auditable() {
        store(|a, _| {
            add(a, "2028年2月1日至2028年2月29日，集散点的存放处是西仓。");
            let p = a.relation_path(S, "2028-02-29 集散点的存放处", None);
            assert_eq!(p.len(), 1);
            assert_eq!(p[0].window, (Some(20280201), Some(20280301)));
            assert!(
                a.relation_path(S, "2028-03-01 集散点的存放处", None)
                    .is_empty()
            );
            let original = add(a, "方舟组的代表是周宁。");
            add(a, "方舟组代表更正为蒋玉。");
            add(a, "蒋玉的组别是二组。");
            assert_eq!(a.relation_path(S, "方舟组的代表所在组别", None).len(), 2);
            a.remove_from_recall(S, &original).unwrap();
            assert!(a.relation_path(S, "方舟组的代表所在组别", None).is_empty());
        })
    }
    #[test]
    fn qq_chain_requires_both_projected_sources_before_question() {
        store(|a, _| {
            let room = "yihe-qq-owner-private-v1";
            let mut put = |id: &str, s: &str| {
                a.ingest_external(
                    S,
                    crate::admin::ExternalEvent {
                        channel: "QQ",
                        sender: "A",
                        conversation: room,
                        external_id: id,
                    },
                    "用户",
                    s,
                )
                .unwrap()
            };
            let parent = put("first", "海风的策划人是黎奇。");
            let q = "海风的策划人常用的设备";
            let early = put("early", q);
            put("next", "黎奇的设备是手写板。");
            let now = put("now", q);
            assert!(a.qq_link_quotes("A", room, &early, q).is_none());
            assert!(a.qq_link_quotes("B", room, &now, q).is_none());
            let item = a.qq_link_quotes("A", room, &now, q).unwrap();
            assert_eq!(item.count(), 2);
            assert!(item.text.contains("手写板"));
            a.remove_from_recall(S, &parent).unwrap();
            assert!(a.qq_link_quotes("A", room, &now, q).is_none());
        })
    }
    #[test]
    fn retrieval_cannot_promote_field_mismatch_to_answer() {
        store(|a, _| {
            let id = add(a, "一只蓝色的罐子放在靠窗的矮柜。");
            let q = "那个容器的售价是多少？";
            let rows = a.raw_hits(
                S,
                q,
                None,
                crate::admin::recall::RecallCandidates {
                    semantic: &[(0, 0.98)],
                    lexical: vec![],
                    facts: &[],
                },
                true,
            );
            assert!(!rows.iter().any(|r| r.id == id));
            assert!(
                a.raw_hits(
                    S,
                    q,
                    None,
                    crate::admin::recall::RecallCandidates {
                        semantic: &[(0, 0.98)],
                        lexical: vec![],
                        facts: &[]
                    },
                    false
                )
                .is_empty()
            );
        })
    }
}
