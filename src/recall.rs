//! Read-only projections. Only unconditionally usable rows enter the loopback index.
//! Retain original handles until the final policy check. No second memory database.
use super::*;

use crate::evidence::{
    Query,
    context_rank::{Context, Crowd, Signal},
    lexical_rank::Match as WordMatch,
    normalize,
};
type Candidate<'a> = (WordMatch, Signal, &'a Original);
/// This function receives authorized originals only. It returns no text
/// outside its input set and never looks up neighbours in the raw journal.
fn admitted_order<'a>(
    context: &Context,
    query: &Query,
    mut pool: Vec<Candidate<'a>>,
    lexical: &[Original],
) -> Vec<&'a Original> {
    use crate::evidence::{Kind, kind, strength};
    let lexical_rank = lexical
        .iter()
        .rev()
        .enumerate()
        .map(|(n, r)| (r.id.as_str(), (n + 1) as u16))
        .collect::<std::collections::HashMap<_, _>>();
    let mut ranked = pool
        .iter()
        .filter(|(_, s, _)| matches!(s, Signal::Vector(_)))
        .peekable();
    let paired = ranked.peek().is_some();
    let crowd = Crowd::from(ranked.map(|(_, _, r)| &r.text));
    // Preserve all high-ranked matches, lexical and verified references.
    // Use a small second window to rescue diverse material from dense clusters.
    if pool.len() > 512 {
        let mut rest = pool.split_off(96);
        rest.sort_by_cached_key(|(m, s, r)| {
            let keep = !matches!(s, Signal::Vector(_)) || lexical_rank.contains_key(r.id.as_str());
            std::cmp::Reverse((keep, s.base(m.score, m.pairs, &r.text, &crowd), s.tie()))
        });
        pool.extend(rest.into_iter().take(288));
    }
    // Resolve the relevant event first. An unrelated update, quoted
    // hypothesis or speculative date cannot turn off semantic ranking.
    pool.sort_by_cached_key(|(m, signal, r)| {
        let key = if m.score > 0 {
            (
                3,
                query.ranked(r, *m, lexical_rank.get(r.id.as_str()).copied().unwrap_or(0)),
            )
        } else {
            (
                if matches!(signal, Signal::Word) { 1 } else { 2 },
                (0, strength(kind(r)), 0, 0, 0, 0, 0, 0),
            )
        };
        let hint = context.priority(query, r, *m, *signal, paired, &crowd);
        std::cmp::Reverse((hint, key, signal.tie()))
    });
    // Select among versions only if the leading passage has a credible
    // sibling about the same subject. An initial version or a confirmed
    // update may be more distant from the wording than the obsolete value.
    if let Some(&(lead, _, first)) = pool.first()
        && lead.score < 1000
        && (query.earliest
            || query.latest
            || query.previous
            || pool
                .iter()
                .any(|(m, _, r)| m.score >= 3 && kind(r) == Kind::Update))
    {
        let mut group = Vec::new();
        let source = first.derivation_group();
        for (i, (m, _, r)) in pool.iter().enumerate() {
            if m.pairs != lead.pairs
                || m.score == 0
                || (strength(kind(r)) < 2
                    && !(query.first_statement()
                        && r.role == "用户"
                        && kind(r) == Kind::Uncertain
                        && !r.text.trim_end().ends_with(['?', '？'])))
                || r.channel != first.channel
                || (i > 0 && !context.same_focus(query, &first.text, &r.text))
                || r.derivation_group() != source
            {
                continue;
            }
            if first.role != "用户"
                && context.for_timeline(&first.text, &first.role)
                    > context.for_timeline(&r.text, &r.role) + 20
            {
                continue;
            }
            group.push(i)
        }
        if let Some(j) = version(query, group, |i| pool[i].2) {
            pool[..=j].rotate_right(1)
        }
    }
    let mut seen = HashSet::new();
    pool.into_iter()
        .filter_map(|(_, _, r)| seen.insert((r.role.as_str(), r.text.trim())).then_some(r))
        .collect()
}

fn reply_participants<'a>(focus: &Context, mut rows: Vec<&'a Original>) -> Vec<&'a Original> {
    let Some(&lead) = rows.first() else {
        return rows;
    };
    rows.retain(|r| !focus.opposing_participants(&lead.text, &r.text));
    rows
}

/// Pick a version *within* a verified event. Original order is the
/// tie-breaker for records in the same millisecond. The last distinct
/// preceding value is useful even when the latest value was repeated.
fn version<'a>(
    query: &Query,
    mut group: Vec<usize>,
    at: impl Fn(usize) -> &'a Original,
) -> Option<usize> {
    use crate::evidence::{Kind, kind};
    if group.is_empty()
        || !(query.earliest
            || query.latest
            || query.previous
            || group.iter().any(|&j| kind(at(j)) == Kind::Update))
    {
        return None;
    }
    let best = group
        .iter()
        .map(|&j| query.fields_matched(&at(j).text))
        .max()
        .unwrap_or(0);
    if best > 0 && !query.earliest && !query.previous {
        group.retain(|&i| query.fields_matched(&at(i).text) == best);
    }
    group.sort_unstable_by_key(|&j| {
        let r = at(j);
        (r.recorded_at_ms, r.archive_order)
    });
    if query.earliest {
        return group.first().copied();
    }
    let current = group.pop()?;
    if query.previous {
        let text = at(current).text.trim();
        return group.into_iter().rev().find(|&j| at(j).text.trim() != text);
    }
    Some(current)
}

/// QQ obtains projected text from qq_one after checking owner, sender, time,
/// restricted sources and omitted turns. Never rehydrate the unprojected row.
pub(crate) fn selected_quotes(q: &str, lookup: &str, rows: &[(Original, f32)]) -> Vec<Original> {
    let query = Query::new(lookup);
    let need = crate::evidence::answer_field::Need::parse(q);
    let mut semantic_head = super::fusion::Fusion::default();
    let pool = rows
        .iter()
        .filter_map(|(r, value)| {
            let body = crate::evidence::normalize(&r.text);
            if query.echo(&body) || need.as_ref().is_some_and(|n| !n.permits(&r.text)) {
                return None;
            }
            let m = query.measure(&body)?;
            semantic_head.offer(r, *value, true, m.score > 0);
            Some((m, Signal::Vector(*value), r))
        })
        .collect();
    let context = Context::new(lookup);
    let reply = (lookup != q).then(|| Context::new(q));
    let intent = super::trust::Intent::new(q);
    let mut sorted = admitted_order(&context, &query, pool, &[]);
    if intent.constrained() {
        sorted.retain(|r| intent.permits(&r.text))
    }
    semantic_head.combine(q, &query, &mut sorted, false);
    intent.order(&mut sorted);
    crate::evidence::event_frame::Frame::new(q).prioritize(&mut sorted);
    reply_participants(reply.as_ref().unwrap_or(&context), sorted)
        .into_iter()
        .take(2)
        .cloned()
        .collect()
}

pub(crate) fn excerpt(s: &str, q: &str, n: usize) -> String {
    if s.len() <= n {
        return s.to_owned();
    }
    if n < 16 {
        return utf8_prefix(s, n).to_owned();
    }
    let terms = RecallLexemes::new(&normalize(q));
    let mut start = 0;
    let mut pos = 0;
    let mut score = 0;
    // Overlap windows so terms near a boundary are still visible.
    while pos < s.len() {
        let span = utf8_prefix(&s[pos..], n - 8);
        let v = terms.score(&span.to_lowercase());
        if v > score {
            score = v;
            start = pos
        }
        if pos + span.len() >= s.len() {
            break;
        }
        pos += utf8_prefix(span, n / 2).len().max(1);
    }
    let cut = utf8_prefix(&s[start..], n - 8);
    format!(
        "{}{}{}",
        if start > 0 { "…" } else { "" },
        cut,
        if start + cut.len() < s.len() {
            "…"
        } else {
            ""
        }
    )
}
pub(crate) fn group(channel: &str, sender: &str, conversation: &str) -> String {
    stringify(&V::Array(vec![
        text(channel),
        text(sender),
        text(conversation),
    ]))
}
pub(crate) fn belongs(row: &Original, group: Option<&str>, scope: &str) -> bool {
    // An original imported without a verified peer remains available to
    // the local archive audit, never to a conversation-bound query.
    if scope == OWNER_CHAT_SCOPE && row.external.is_none() && !row.id.starts_with("msg-legacy-") {
        return true;
    }
    group.is_none_or(|g| row.derivation_group().as_deref() == Some(g))
}
#[derive(Default)]
pub(crate) struct Layers {
    pub(crate) recent: Vec<Original>,
    pub(crate) stages: Vec<(Original, String)>,
}
impl Layers {
    pub(crate) fn current(&self, db: &Admin, scope: &str, q: &str) -> bool {
        let blocked = db.history_restricted_sources(scope, q);
        self.recent
            .iter()
            .chain(self.stages.iter().map(|(r, _)| r))
            .all(|r| !blocked.contains(&r.id) && db.source_usable(scope, &r.id, q))
    }
}
pub(crate) struct RecallCandidates<'a> {
    pub(crate) semantic: &'a [(u64, f32)],
    pub(crate) lexical: Vec<Original>,
    pub(crate) facts: &'a [KnowledgeRecord],
}

impl Admin {
    pub(crate) fn inventory(
        &self,
        scope: &str,
        raw: bool,
        owner: Option<&str>,
    ) -> crate::embeddings::Revision {
        use std::hash::{Hash, Hasher};
        let (facts, count) = self.knowledge.revision();
        let audience = owner
            .map(|s| {
                let mut h = std::collections::hash_map::DefaultHasher::new();
                s.hash(&mut h);
                h.finish()
            })
            .unwrap_or(0);
        crate::embeddings::Revision {
            serial: self.raw.serial(),
            facts,
            rows: if raw {
                self.sources.get(scope).map_or(0, |s| s.order.len())
            } else {
                count
            },
            audience,
        }
    }
    pub(crate) fn raw_slice(&self, scope: &str, start: usize) -> Vec<(u64, String)> {
        let Some(idx) = self.sources.get(scope) else {
            return vec![];
        };
        let exclude = self.history_restricted_sources(scope, "");
        idx.order[start..]
            .iter()
            .rev()
            .filter_map(|id| idx.get(id))
            .filter(|r| {
                !r.text.trim().is_empty()
                    && !exclude.contains(&r.id)
                    && self.source_usable(scope, &r.id, "")
            })
            .map(|r| (r.archive_order, utf8_prefix(r.text.trim(), 2048).to_owned()))
            .collect()
    }
    // Scope, disclosure and identity are checked BEFORE the candidate budget.
    // The literal archive search is separate and remains available for audit.
    pub(crate) fn ranked_sources(
        &self,
        scope: &str,
        q: &str,
        thread: Option<&str>,
        reply: bool,
        eligible: impl Fn(&Original) -> bool,
    ) -> Result<Vec<Original>, String> {
        let index = self.sources.get(scope).ok_or("未知身份范围")?;
        let blocked = self.history_restricted_sources(scope, q);
        let query = Query::new(q);
        let requested = crate::evidence::answer_field::Need::parse(q);
        let mut best = Vec::with_capacity(33);
        let mut freq = crate::evidence::lexical_rank::Frequencies::new();
        let mut matches = Vec::new();
        let mut recent: Vec<&Original> = Vec::with_capacity(5);
        for id in index.candidates(&query, reply) {
            let Some(row) = index.get(id) else { continue };
            if blocked.contains(id)
                || index
                    .source_disclosure
                    .get(id)
                    .is_some_and(|p| !p.allows(q))
            {
                continue;
            }
            let body = normalize(&row.text);
            if body.is_empty() || reply && query.echo(&body) {
                continue;
            }
            let Some(m) = query.measure(&body) else {
                continue;
            };
            if requested.as_ref().is_some_and(|f| !f.permits(&row.text)) {
                continue;
            }
            let continuity = reply && query.continuity && recent.len() < 5;
            if m.score == 0 && !continuity {
                continue;
            }
            if !belongs(row, thread, scope) || !eligible(row) {
                continue;
            }
            if m.score == 0 {
                recent.push(row);
                continue;
            }
            // Document counts are query-local, after all scope, policy and
            // caller filters, before truncating to the output candidate set.
            freq.add(m);
            matches.push((m, row));
        }
        let weights = freq.weights();
        for (m, row) in matches {
            let key = query.ranked(row, m, weights.rarity(m));
            let at = best.partition_point(|(weight, _)| *weight >= key);
            if at >= 32 {
                continue;
            }
            // Choose the correct occurrence of repeated content, including A -> B -> A.
            if let Some(j) = best.iter().position(|(_, x): &(_, &Original)| {
                x.role == row.role && x.text.trim() == row.text.trim()
            }) {
                if j < at {
                    continue;
                }
                best.remove(j);
            }
            best.insert(at, (key, row));
            best.truncate(32);
        }
        let mut out: Vec<_> = best.into_iter().map(|(_, r)| r.clone()).collect();
        if out.len() < 5 {
            out.extend(recent.into_iter().take(5 - out.len()).cloned())
        }
        Ok(out)
    }
    pub(crate) fn raw_hits(
        &self,
        scope: &str,
        q: &str,
        thread: Option<&str>,
        candidates: RecallCandidates<'_>,
        reply: bool,
    ) -> Vec<Original> {
        let RecallCandidates {
            semantic,
            lexical,
            facts,
        } = candidates;
        let Some(idx) = self.sources.get(scope) else {
            return vec![];
        };
        let excluded = self.history_restricted_sources(scope, q);
        let query = Query::new(q);
        let mut ids = HashSet::new();
        let mut pool = Vec::new();
        // Resolve references under the current lock again. Vector results contain
        // no authority to disclose an old text after a withdrawal or policy edit.
        let requested = crate::evidence::answer_field::Need::parse(q);
        let mut semantic_head = super::fusion::Fusion::default();
        let mut add = |id: &str, boost: Signal| {
            let Some(r) = idx.get(id) else { return };
            if !ids.insert(r.id.as_str())
                || excluded.contains(&r.id)
                || !self.source_usable(scope, &r.id, q)
                || !belongs(r, thread, scope)
                || r.text.trim().is_empty()
            {
                return;
            }
            let body = normalize(&r.text);
            if reply && query.echo(&body) {
                return;
            }
            let Some(m) = query.measure(&body) else {
                return;
            };
            let compatible = requested.as_ref().is_none_or(|f| f.permits(&r.text));
            if let Signal::Vector(score) = boost {
                // In the low-confidence tail require independent lexical support.
                // Keep the tail out of the direct answer path and out of score
                // calibration when a stronger candidate has already filled it.
                if score < 0.56 && (reply || m.score == 0 || !compatible) {
                    ids.remove(r.id.as_str());
                    return;
                }
                semantic_head.offer(r, score, compatible, m.score > 0);
            }
            if !compatible {
                return;
            }
            pool.push((m, boost, r))
        };
        for f in facts.iter().take(3) {
            add(&f.entry.evidence.reference, Signal::Verified);
        }
        // Limit text work for oversized passages, even if every score ties.
        let mut remaining = 512usize * 1024;
        for (i, (key, cosine)) in semantic
            .iter()
            .take(crate::embeddings::RAW_BUDGET)
            .enumerate()
        {
            if let Some(r) = idx.order.get(*key as usize).and_then(|id| idx.get(id)) {
                if i >= 96 && r.text.len() > remaining {
                    continue;
                }
                remaining = remaining.saturating_sub(r.text.len());
                add(&r.id, Signal::Vector(*cosine))
            }
        }
        for r in &lexical {
            add(&r.id, Signal::Word);
        }
        let context = Context::new(q);
        let intent = super::trust::Intent::new(q);
        let mut ordered = admitted_order(&context, &query, pool, &lexical);
        if intent.constrained() {
            ordered.retain(|r| intent.permits(&r.text));
        }
        semantic_head.combine(q, &query, &mut ordered, !reply);
        intent.order(&mut ordered);
        crate::evidence::event_frame::Frame::new(q).prioritize(&mut ordered);
        // A graph match is a path of citations. Require every intermediate
        // source, including those without any literal query terms.
        let path = self.relation_path(scope, q, thread);
        if path.len() >= 2
            || (path.len() == 1
                && ordered.iter().any(|r| r.id == path[0].row.id)
                && path[0].window != (None, None))
        {
            for step in &path {
                ordered.retain(|row| row.id != step.row.id);
                ordered.insert(0, step.row);
            }
        }
        if self.votes.active() {
            let n = ordered.len().min(32);
            ordered[..n].sort_by_cached_key(|r| std::cmp::Reverse(self.votes.get(scope, q, &r.id)));
        }
        let candidates = if reply {
            reply_participants(&context, ordered)
        } else {
            ordered
        };
        candidates.into_iter().take(8).cloned().collect()
    }

    // Order only records already admitted by the verification and policy gates.
    pub(crate) fn rank_facts(&self, scope: &str, q: &str, hits: &mut Vec<KnowledgeRecord>) {
        let Some(idx) = self.sources.get(scope) else {
            return;
        };
        if hits.is_empty() {
            return;
        }
        let query = Query::new(q);
        let mut freq = crate::evidence::lexical_rank::Frequencies::new();
        let mut scores = std::collections::HashMap::new();
        let intent = super::trust::Intent::new(q);
        hits.retain(|f| {
            if !intent.permits(&f.entry.detail) {
                return false;
            }
            let body = format!("{} {}", f.entry.subject, f.entry.detail).to_lowercase();
            let Some(m) = query.measure(&body) else {
                return false;
            };
            freq.add(m);
            scores.insert(f.id, m);
            true
        });
        let weights = freq.weights();
        let context = crate::evidence::context_rank::Context::new(q);
        hits.sort_by_cached_key(|f| {
            let m = scores[&f.id];
            std::cmp::Reverse((
                m.score >= 1000,
                m.pairs,
                context.fit(
                    &query,
                    &format!("{} {}", f.entry.subject, f.entry.detail),
                    "",
                ),
                m.score > 0,
                f.control.pinned,
                idx.get(&f.entry.evidence.reference)
                    .filter(|_| m.score > 0)
                    .map(|r| query.ranked(r, m, weights.rarity(m))),
                f.control.importance,
            ))
        });
        // Never let an unrelated update switch off normal ranking for all facts.
        if let Some(first) = hits.first()
            && !first.control.pinned
            && scores[&first.id].score < 1000
            && let Some(anchor) = idx.get(&first.entry.evidence.reference)
        {
            let scope = anchor.derivation_group();
            let lead = scores[&first.id];
            let group = hits
                .iter()
                .enumerate()
                .filter_map(|(i, f)| {
                    let m = scores[&f.id];
                    if m.pairs != lead.pairs
                        || m.score == 0
                        || f.entry.subject != first.entry.subject
                    {
                        return None;
                    }
                    let r = idx.get(&f.entry.evidence.reference)?;
                    if r.channel != anchor.channel
                        || r.derivation_group() != scope
                        || crate::evidence::strength(crate::evidence::kind(r)) < 2
                    {
                        return None;
                    }
                    (i == 0 || context.same_focus(&query, &first.entry.detail, &f.entry.detail))
                        .then_some(i)
                })
                .collect();
            if let Some(j) = version(&query, group, |i| {
                idx.get(&hits[i].entry.evidence.reference)
                    .expect("admitted reference")
            }) {
                hits[..=j].rotate_right(1)
            }
        }
        if hits.len() > 1
            && !hits[0].control.pinned
            && scores[&hits[0].id].score < 1000
            && let Some(row) = crate::evidence::event_frame::Frame::new(q).pin(
                hits.iter()
                    .filter_map(|f| idx.get(&f.entry.evidence.reference)),
            )
            && let Some(i) = hits
                .iter()
                .position(|f| f.entry.evidence.reference == row.id)
            && hits[..i].iter().all(|f| !f.control.pinned)
        {
            hits[..=i].rotate_right(1);
        }
    }
    pub(crate) fn admissible(
        &self,
        scope: &str,
        q: &str,
        f: &KnowledgeRecord,
        thread: Option<&str>,
    ) -> bool {
        self.knowledge_usable(scope, f, q)
            && self.sources.get(scope).is_some_and(|idx| {
                let same = |id: &String| idx.get(id).is_some_and(|r| belongs(r, thread, scope));
                same(&f.entry.evidence.reference)
                    && idx
                        .imported_provenance
                        .get(&f.id)
                        .is_none_or(|v| v.iter().all(same))
            })
    }
    pub(crate) fn one_hop(
        &self,
        scope: &str,
        q: &str,
        hits: &mut Vec<KnowledgeRecord>,
        thread: Option<&str>,
    ) {
        let Some(idx) = self.sources.get(scope) else {
            return;
        };
        let query = normalize(q);
        let fields = crate::evidence::lexical_rank::Fields::new(&query);
        let meaningful = |x: &str| {
            x.chars().count() >= 2
                && !matches!(
                    x,
                    "用户"
                        | "本人"
                        | "助手"
                        | "对方"
                        | "偏好"
                        | "记忆"
                        | "计划"
                        | "项目"
                        | "喜欢"
                        | "user"
                        | "assistant"
                )
        };
        let mut seen = HashSet::new();
        hits.retain(|r| seen.insert((r.entry.subject.clone(), r.entry.detail.clone())));
        let mut links = Vec::new();
        for seed in hits
            .iter()
            .filter(|s| {
                meaningful(&s.entry.subject) && query.contains(&normalize(&s.entry.subject))
            })
            .take(3)
        {
            let Some(parent) = idx.get(&seed.entry.evidence.reference) else {
                continue;
            };
            let binding = parent.derivation_group();
            let mut found = self
                .knowledge
                .linked_rows(scope, seed)
                .filter(|f| {
                    f.id != seed.id
                        && f.entry.subject != seed.entry.subject
                        && meaningful(&f.entry.subject)
                        && (seed.entry.detail.contains(&f.entry.subject)
                            || seed.entry.evidence.reference == f.entry.evidence.reference)
                        && self.admissible(scope, q, f, thread)
                        && (fields.is_empty()
                            || fields
                                .check(
                                    &format!("{} {}", f.entry.subject, f.entry.detail)
                                        .to_lowercase(),
                                )
                                .is_some())
                        && idx.get(&f.entry.evidence.reference).is_some_and(|r| {
                            r.channel == parent.channel
                                && r.derivation_group() == binding
                                && r.role == parent.role
                        })
                })
                .collect::<Vec<_>>();
            found.sort_unstable_by_key(|f| {
                std::cmp::Reverse((f.control.pinned, f.control.importance, f.id))
            });
            for f in found.into_iter().take(2) {
                if !links.iter().any(|x: &KnowledgeRecord| {
                    x.entry.subject == f.entry.subject && x.entry.detail == f.entry.detail
                }) {
                    links.push(f.clone());
                }
            }
        }
        for f in links.into_iter().take(2).rev() {
            hits.retain(|r| r.entry.subject != f.entry.subject || r.entry.detail != f.entry.detail);
            hits.insert(1.min(hits.len()), f);
        }
        hits.truncate(12);
    }
    // Recompute from eligible journal entries on every read. An old stage cannot
    // outlive its sources or be reintroduced by an independent summary cache.
    pub(crate) fn layers(
        &self,
        scope: &str,
        q: &str,
        anchor: &str,
        omit: &HashSet<&str>,
    ) -> Layers {
        let mut result = Layers::default();
        let Some(idx) = self.sources.get(scope) else {
            return result;
        };
        let Some(now) = idx.get(anchor).filter(|r| r.role == "用户" && r.text == q) else {
            return result;
        };
        let Some(binding) = now.derivation_group() else {
            return result;
        };
        let blocked = self.history_restricted_sources(scope, q);
        let query = normalize(q);
        let terms = crate::evidence::Query::new(&query);
        let mut stages = Vec::new();
        let mut turn = 0;
        let mut pair = None;
        let mut best = None;
        let mut unknown = false;
        let mut seen = HashSet::new();
        for r in idx.order[..now.archive_order as usize]
            .iter()
            .rev()
            .filter_map(|id| idx.get(id))
        {
            if r.channel != now.channel
                || r.recorded_at_ms > now.recorded_at_ms
                || !r
                    .derivation_group()
                    .as_deref()
                    .is_some_and(|g| g == binding)
            {
                continue;
            }
            let allowed = !blocked.contains(&r.id) && self.source_usable(scope, &r.id, q);
            if r.role == "助手" {
                pair = if allowed { Some(r) } else { None };
                continue;
            }
            if r.role != "用户" {
                pair = None;
                continue;
            }
            let reply = pair.take();
            if !allowed {
                continue;
            }
            turn += 1;
            if turn <= 4 {
                if normalize(&r.text) != query
                    && let Some(answer) = reply
                    && !omit.contains(r.id.as_str())
                    && !omit.contains(answer.id.as_str())
                {
                    result.recent.push(answer.clone());
                    result.recent.push(r.clone())
                }
                continue;
            }
            if (turn - 5) % 12 == 0
                && let Some(item) = best.take()
            {
                stages.push(item)
            }
            if omit.contains(r.id.as_str()) || normalize(&r.text) == query {
                continue;
            }
            let score = terms.score(&r.text.to_lowercase());
            let value = (score > 0, terms.order(r, score));
            if best.as_ref().is_none_or(|(weight, _)| *weight < value) {
                best = Some((value, r))
            }
        }
        result.recent.reverse();
        if let Some(item) = best {
            stages.push(item)
        }
        if turn < 12 {
            return result;
        }
        stages.sort_unstable_by_key(|(weight, _)| std::cmp::Reverse(*weight));
        for ((relevant, _), r) in stages {
            if !relevant
                && (unknown
                    || !["接着", "刚刚", "之前", "前面", "继续", "上次", "回顾"]
                        .iter()
                        .any(|w| q.contains(w)))
            {
                continue;
            }
            if !seen.insert(r.text.trim()) {
                continue;
            }
            let note = crate::reply_view::older(r, q);
            result.stages.push((r.clone(), note));
            unknown |= !relevant;
            if result.stages.len() >= 3 {
                break;
            }
        }
        result
    }
}

#[cfg(test)]
mod checks {
    use super::*;
    fn temp(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "layered-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }
    #[test]
    fn stages_are_reversible_isolated_and_keep_complete_turns() {
        let root = temp("stages");
        let s = OWNER_CHAT_SCOPE;
        let mut db = Admin::open(&root).unwrap();
        let mut saved = String::new();
        for n in 1..=31 {
            let turn = format!("{n:064x}");
            let q = if n == 2 {
                "纠正一下，银杏例会改在海棠厅".to_string()
            } else {
                format!("午餐水果{n}")
            };
            let id = db.owner_chat_archive(&turn, "用户", &q).unwrap();
            if n == 2 {
                saved = id
            }
            db.owner_chat_archive(&turn, "助手", &format!("好的第{n}回"))
                .unwrap();
        }
        let q = "银杏例会在哪个厅";
        db.ingest_external(
            s,
            crate::admin::ExternalEvent {
                channel: "QQ",
                sender: "A",
                conversation: "other",
                external_id: "a",
            },
            "用户",
            "银杏例会在木棉厅",
        )
        .unwrap();
        let id = db
            .owner_chat_archive(&format!("{:064x}", 32), "用户", q)
            .unwrap();
        let projection = db.layers(s, q, &id, &HashSet::new());
        assert_eq!(projection.recent.len(), 8);
        assert!(
            projection
                .recent
                .as_chunks::<2>()
                .0
                .iter()
                .all(|t| t[0].role == "用户" && t[1].role == "助手")
        );
        assert_eq!(projection.stages.len(), 1);
        assert!(projection.stages[0].1.contains("海棠厅"));
        assert!(projection.current(&db, s, q));
        drop(db);
        let mut db = Admin::open(&root).unwrap();
        assert_eq!(db.layers(s, q, &id, &HashSet::new()).stages[0].0.id, saved);
        db.remove_from_recall(s, &saved).unwrap();
        assert!(!projection.current(&db, s, q));
        assert!(db.layers(s, q, &id, &HashSet::new()).stages.is_empty());
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn one_verified_edge_only_and_withdrawal() {
        let root = temp("edge");
        let mut db = Admin::open(&root).unwrap();
        let s = OWNER_CHAT_SCOPE;
        let mut ids = Vec::new();
        for (name, body) in [
            ("北岸年会", "北岸年会地点是蓝松馆"),
            ("蓝松馆", "蓝松馆入口在白鹤门"),
            ("白鹤门", "白鹤门往左转"),
        ] {
            let id = db.ingest(s, "手动", "用户", body).unwrap();
            db.derived_manual(
                s,
                &Fields::from([
                    ("source".into(), id.clone()),
                    ("kind".into(), "event".into()),
                    ("subject".into(), name.into()),
                    ("detail".into(), body.into()),
                ]),
            )
            .unwrap();
            ids.push(id);
        }
        let q = "北岸年会在哪";
        let mut hits = db.recall(s, q, 12).unwrap();
        db.one_hop(s, q, &mut hits, None);
        assert_eq!(
            hits.iter()
                .map(|f| f.entry.subject.as_str())
                .collect::<Vec<_>>(),
            ["北岸年会", "蓝松馆"]
        );
        let raw = db.raw_hits(
            s,
            q,
            None,
            RecallCandidates {
                semantic: &[],
                lexical: vec![],
                facts: &hits,
            },
            true,
        );
        assert_eq!(raw[1].id, ids[1]);
        db.remove_from_recall(s, &ids[1]).unwrap();
        let mut hits = db.recall(s, q, 12).unwrap();
        db.one_hop(s, q, &mut hits, None);
        assert_eq!(hits.len(), 1);
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn semantic_candidate_must_belong_to_same_sender_and_thread() {
        let root = temp("fence");
        let mut db = Admin::open(&root).unwrap();
        let scope = SCOPES[2].0;
        for (i, (p, t)) in [("A", "room"), ("B", "room"), ("A", "elsewhere")]
            .iter()
            .enumerate()
        {
            db.ingest_external(
                scope,
                crate::admin::ExternalEvent {
                    channel: "QQ",
                    sender: p,
                    conversation: t,
                    external_id: &format!("m{i}"),
                },
                "用户",
                &format!("蓝松馆暗号{i}"),
            )
            .unwrap();
        }
        let g = group("QQ", "A", "room");
        for i in 0..15 {
            db.ingest_external(
                scope,
                crate::admin::ExternalEvent {
                    channel: "QQ",
                    sender: "B",
                    conversation: "room",
                    external_id: &format!("many{i}"),
                },
                "用户",
                &format!("蓝松馆暗号外部{i}"),
            )
            .unwrap();
        }
        let lexical = db.scoped_reply(scope, "蓝松馆暗号", Some(&g)).unwrap();
        assert_eq!(lexical.len(), 1);
        let rows = db.raw_hits(
            scope,
            "约在哪里",
            Some(&g),
            RecallCandidates {
                semantic: &[(2, 0.95), (1, 0.85), (0, 0.81)],
                lexical: vec![],
                facts: &[],
            },
            true,
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].text, "蓝松馆暗号0");
        assert!(
            excerpt(
                &format!("{}银杏例会在哪里", "哈哈".repeat(1500)),
                "银杏例会",
                200
            )
            .contains("银杏例会")
        );
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod evidence_tests {
    use super::*;
    use crate::evidence::{Kind, kind, revisions};
    fn with_db(run: impl FnOnce(&mut Admin)) {
        let root = std::env::temp_dir().join(format!(
            "revisions-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut db = Admin::open(&root).unwrap();
        run(&mut db);
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }
    fn rank(db: &Admin, q: &str) -> Vec<Original> {
        let scope = OWNER_CHAT_SCOPE;
        let hits = db.ranked_sources(scope, q, None, false, |_| true).unwrap();
        db.raw_hits(
            scope,
            q,
            None,
            RecallCandidates {
                semantic: &[],
                lexical: hits,
                facts: &[],
            },
            false,
        )
    }
    #[test]
    fn event_resolution_splits_fields_and_respects_dates() {
        with_db(|db| {
            use crate::evidence::event_frame::{Frame, verify};
            let s = OWNER_CHAT_SCOPE;
            let newer = db
                .ingest(
                    s,
                    "手动",
                    "用户",
                    "霁光组件的直径是16毫米，2025年7月15日起生效。",
                )
                .unwrap();
            let older = db
                .ingest(
                    s,
                    "手动",
                    "用户",
                    "霁光组件的直径是13毫米，2025年3月7日起生效，2025年7月15日失效。",
                )
                .unwrap();
            let index = db.sources.get(s).unwrap();
            let rows = vec![
                index.get(&newer).unwrap().clone(),
                index.get(&older).unwrap().clone(),
            ];
            let pick = |q: &str| Frame::new(q).pin(rows.iter()).map(|r| r.id);
            assert_eq!(pick("霁光组件的直径现在是多少？"), Some(newer));
            assert_eq!(pick("在2025年6月9日，霁光组件的直径是多少？"), Some(older));
            assert_eq!(pick("在2025年2月9日，霁光组件的直径是多少？"), None);
            assert_eq!(pick("霁光组件的直径和高度分别是多少？"), None);
            let mut a = "直径16毫米，高度78米。".to_string();
            verify("霁光组件的直径和高度分别是多少？", &rows, &mut a);
            assert!(a.contains("16毫米") && !a.contains("78米"), "{a}");
            let mut a = "16公里。".to_string();
            verify("霁光组件的直径是多少？", &rows[..1], &mut a);
            assert!(!a.contains("公里"));
        });
    }
    #[test]
    fn scoped_events_distinguish_unknown_results_and_conflicting_statements() {
        with_db(|db| {
            use crate::evidence::event_frame::{Frame, verify};
            let s = OWNER_CHAT_SCOPE;
            let ids = [
                "我打算明早把表格寄走。",
                "航线副本的容量是18升。",
                "航线副本的容量是26升。",
                "关原向明仪介绍了版画。",
                "明仪向关原介绍了油画。",
            ]
            .map(|text| db.ingest(s, "手动", "用户", text).unwrap());
            let rows = ids
                .iter()
                .map(|id| db.sources.get(s).unwrap().get(id).unwrap().clone())
                .collect::<Vec<_>>();
            let mut a = "昨天已经寄了。".to_string();
            verify("表格寄了吗？", &rows[..1], &mut a);
            assert!(!a.contains("昨天"));
            let mut a = "容量26升。".to_string();
            verify("航线副本的容量是多少？", &rows[1..3], &mut a);
            assert!(a.contains("不一致"));
            let mut a = "容量是18升，因为你很喜欢这批材料。".to_string();
            verify("航线副本的容量是多少？", &rows[1..2], &mut a);
            assert_eq!(a, "容量是18升。");
            let mut a = "容量是18升，因为你很喜欢这批材料。".to_string();
            verify("航线副本的容量为什么定成这样？", &rows[1..2], &mut a);
            assert!(a.contains("因为"));
            for (i, (x, y)) in [("关原", "明仪"), ("明仪", "关原")].iter().enumerate() {
                let q = format!("{x}给{y}介绍了什么？");
                assert_eq!(Frame::new(&q).pin(rows.iter()).unwrap().id, ids[3 + i]);
            }
        });
    }

    #[test]
    fn lexical_evidence_is_ranked_before_both_caps_and_rechecked_after_withdrawal() {
        with_db(|db| {
            let s = OWNER_CHAT_SCOPE;
            let mut ids = Vec::new();
            for n in 0..74 {
                let body = format!("检修清单：单元{}的机柜{}今天已检查。", n % 7, n);
                let id = db.ingest(s, "手动", "用户", &body).unwrap();
                db.derived_manual(
                    s,
                    &Fields::from([
                        ("source".into(), id.clone()),
                        ("kind".into(), "event".into()),
                        ("subject".into(), format!("机柜{n}")),
                        ("detail".into(), body),
                    ]),
                )
                .unwrap();
                ids.push(id);
            }
            let q = "请问机柜 6 所在单元6，检修时怎么说的？";
            assert_eq!(rank(db, q)[0].id, ids[6]);
            let mut facts = db.recall(s, q, 12).unwrap();
            db.rank_facts(s, q, &mut facts);
            assert_eq!(facts[0].entry.evidence.reference, ids[6]);
            let all = db.raw_hits(
                s,
                q,
                None,
                RecallCandidates {
                    semantic: &[(69, 0.96), (13, 0.85), (6, 0.81)],
                    lexical: vec![],
                    facts: &facts,
                },
                false,
            );
            assert_eq!(all.len(), 1);
            assert_eq!(all[0].id, ids[6]);
            assert!(rank(db, "单元4的机柜6怎么检修").is_empty());
            db.remove_from_recall(s, &ids[6]).unwrap();
            assert!(
                db.raw_hits(
                    s,
                    q,
                    None,
                    RecallCandidates {
                        semantic: &[(69, 0.98), (6, 0.81)],
                        lexical: all,
                        facts: &facts
                    },
                    false
                )
                .is_empty()
            );
            assert!(rank(db, q).is_empty());
        });
    }
    #[test]
    fn rare_words_count_before_recency_but_corrections_remain_retrievable() {
        with_db(|db| {
            let s = OWNER_CHAT_SCOPE;
            let good = db
                .ingest(s, "手动", "用户", "我们昨天说过白桦小组的远航计划已经通过")
                .unwrap();
            for _ in 0..22 {
                for v in ["白桦小组的白桦计划", "远航小组的远航计划"] {
                    db.ingest(s, "手动", "用户", &format!("我们昨天说过{v}已经通过"))
                        .unwrap();
                }
            }
            assert_eq!(rank(db, "白桦小组跟远航计划，是怎么讨论的？")[0].id, good);
            db.ingest(s, "手动", "用户", "露营团队的预算300元").unwrap();
            let changed = db
                .ingest(s, "手动", "用户", "露营团队的预算450元，刚刚改过")
                .unwrap();
            assert!(
                rank(db, "露营团队的预算300元现在是多少")
                    .iter()
                    .any(|r| r.id == changed)
            );
        });
    }
    #[test]
    fn earlier_values_remain_visible_but_guesses_other_people_and_retracted_sources_cannot_update()
    {
        with_db(|db| {
            let s = OWNER_CHAT_SCOPE;
            let old = db
                .ingest(s, "手动", "用户", "春江班车的发车时间是十点")
                .unwrap();
            let fix = db
                .ingest(s, "手动", "用户", "春江班车的发车时间改为下午四点")
                .unwrap();
            let guess = db
                .ingest(s, "手动", "用户", "春江班车的发车时间可能改为五点")
                .unwrap();
            db.ingest(s, "手动", "助手", "春江班车的发车时间改成两点")
                .unwrap();
            db.ingest(s, "手动", "用户", "秋江班车的发车时间改成三点")
                .unwrap();
            let q = "春江班车的发车时间是几点？";
            let hits = rank(db, q);
            assert_eq!(hits[0].id, fix);
            assert_eq!(revisions(&hits).get(&old), Some(&fix));
            assert_eq!(
                kind(hits.iter().find(|r| r.id == guess).unwrap()),
                Kind::Uncertain
            );
            assert_eq!(rank(db, "春江班车最初的发车时间是几点？")[0].id, old);
            db.remove_from_recall(s, &fix).unwrap();
            let hits = rank(db, q);
            assert_eq!(hits[0].id, old);
            assert!(revisions(&hits).is_empty());
            assert!(!hits.iter().any(|r| r.id == fix));
        });
    }
    #[test]
    fn stable_order_restores_a_repeated_value_across_corrections_and_survives_timestamp_ties() {
        with_db(|db| {
            let s = OWNER_CHAT_SCOPE;
            let a = "山岚画展的地点是中厅";
            let old = db.ingest(s, "手动", "用户", a).unwrap();
            db.ingest(s, "手动", "用户", "山岚画展的地点改成侧厅")
                .unwrap();
            let last = db.ingest(s, "手动", "用户", a).unwrap();
            for r in db.sources.get_mut(s).unwrap().by_id.values_mut() {
                r.recorded_at_ms = 98765;
            }
            assert_eq!(rank(db, "山岚画展的地点在哪？")[0].id, last);
            assert_eq!(rank(db, "最初山岚画展的地点在哪？")[0].id, old);
        });
    }
    #[test]
    fn external_senders_and_rooms_are_checked_before_limit_and_never_linked() {
        with_db(|db| {
            let s = SCOPES[2].0;
            let q = "翠山例会的地点在哪里？";
            let key = group("QQ", "A", "aa");
            let a = db
                .ingest_external(
                    s,
                    crate::admin::ExternalEvent {
                        channel: "QQ",
                        sender: "A",
                        conversation: "aa",
                        external_id: "1",
                    },
                    "用户",
                    "翠山例会的地点是大厅",
                )
                .unwrap();
            for j in 0..48 {
                db.ingest_external(
                    s,
                    crate::admin::ExternalEvent {
                        channel: "QQ",
                        sender: "B",
                        conversation: "aa",
                        external_id: &format!("b{j}"),
                    },
                    "用户",
                    &format!("翠山例会的地点改在茶室{j}"),
                )
                .unwrap();
            }
            let b = db
                .ingest_external(
                    s,
                    crate::admin::ExternalEvent {
                        channel: "QQ",
                        sender: "A",
                        conversation: "bb",
                        external_id: "3",
                    },
                    "用户",
                    "翠山例会的地点改为广场",
                )
                .unwrap();
            let hits = db
                .ranked_sources(s, q, Some(&key), false, |_| true)
                .unwrap();
            assert_eq!(hits.len(), 1);
            assert_eq!(hits[0].id, a);
            let other = db.source(s, &b).unwrap().unwrap();
            assert!(revisions(&[hits[0].clone(), other]).is_empty());
            let late: Vec<_> = (1..40).map(|i| (i, 0.99)).collect();
            let final_hits = db.raw_hits(
                s,
                q,
                Some(&key),
                RecallCandidates {
                    semantic: &late,
                    lexical: hits,
                    facts: &[],
                },
                false,
            );
            assert_eq!(final_hits.len(), 1);
            assert_eq!(final_hits[0].id, a);
        });
    }
    #[test]
    fn offline_two_concept_matches_do_not_promote_a_single_shared_word_or_a_different_code() {
        with_db(|db| {
            let s = OWNER_CHAT_SCOPE;
            db.ingest(s, "手动", "用户", "每月把备份存入脱机硬盘。")
                .unwrap();
            db.ingest(s, "手动", "用户", "办公室门禁编号是XL8282。")
                .unwrap();
            let win = rank(db, "断网时有留副本吗？");
            assert!(win[0].text.contains("备份"));
            assert!(rank(db, "离线时可以吃冰淇淋吗？").is_empty());
            assert!(rank(db, "门禁编号XL8283").is_empty());
        });
    }
    #[test]
    fn prior_value_ignores_future_possibilities_and_other_properties() {
        with_db(|db| {
            let scope = OWNER_CHAT_SCOPE;
            let mut record = |t: &str| db.ingest(scope, "手动", "用户", t).unwrap();
            let first = record("清荷训练班的负责人是小罗");
            let mid = record("清荷训练班负责人改为林颖");
            let now = record("清荷训练班负责人换成曾远");
            record("清荷训练班的负责人可能是小胡");
            record("清荷训练班的地点改成新馆");
            assert_eq!(rank(db, "清荷训练班原来的负责人是谁？")[0].id, first);
            assert_eq!(rank(db, "清荷训练班上一任负责人是谁？")[0].id, mid);
            assert_eq!(rank(db, "清荷训练班现在的负责人是谁？")[0].id, now);
        });
    }
    #[test]
    fn relative_is_not_a_generic_word_match() {
        with_db(|db| {
            let scope = OWNER_CHAT_SCOPE;
            let good = db.ingest(scope, "手动", "用户", "外公教我篆刻").unwrap();
            db.ingest(scope, "手动", "用户", "爷爷教我唱戏").unwrap();
            db.ingest(scope, "手动", "用户", "我教外公用电脑").unwrap();
            assert_eq!(rank(db, "我妈妈的爸爸教我什么？")[0].id, good);
        });
    }
    #[test]
    fn a_newer_note_about_an_unrelated_attribute_is_not_a_change_of_location() {
        with_db(|db| {
            let s = OWNER_CHAT_SCOPE;
            db.ingest(s, "手动", "用户", "深绿色背包放在卧室").unwrap();
            let fix = db.ingest(s, "手动", "用户", "深绿色背包挪到玄关").unwrap();
            db.ingest(s, "手动", "用户", "深绿色背包的颜色改成黑色")
                .unwrap();
            assert_eq!(rank(db, "深绿色背包现在放哪里？")[0].id, fix);
        });
    }
}
