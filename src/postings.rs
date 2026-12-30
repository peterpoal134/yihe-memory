//! Query-independent local candidate index. Collisions only add candidates.
//! An unindexable body is always included. None requests a complete scan.
use super::{Aliases, Query, lexical_rank::Fields};
use crate::knowledge::RecallLexemes;
const TINY: usize = 4096;
const BUCKETS: usize = 65536;
fn fold(c: char) -> u32 {
    match c {
        '０'..='９' => c as u32 - '０' as u32 + 48,
        '．' => 46,
        _ => c as u32,
    }
}
fn key(a: u32, b: u32) -> usize {
    let u = (a.wrapping_mul(0x7f4a7c15) ^ b).wrapping_mul(0x9e3779b1);
    (u >> 16) as usize
}
#[derive(Default)]
pub(crate) struct Postings {
    buckets: Vec<Vec<u32>>,
    slow: Vec<u32>,
    count: usize,
    disabled: bool,
}
impl Postings {
    pub fn push(&mut self, i: usize, body: &str) {
        if self.disabled {
            return;
        }
        if i != self.count || i >= u32::MAX as usize {
            self.disabled = true;
            self.buckets.clear();
            self.slow.clear();
            return;
        }
        self.count += 1;
        if body.len() > 4096 {
            self.slow.push(i as u32);
            return;
        }
        if self.buckets.is_empty() {
            self.buckets.resize_with(BUCKETS, Vec::new)
        }
        let mut prior = None;
        let mut insert = |k: usize| {
            let list = &mut self.buckets[k];
            if list.last() != Some(&(i as u32)) {
                list.push(i as u32)
            }
        };
        // Same case folding as the final scorer, including contextual Unicode.
        let lower = body.to_lowercase();
        for ch in lower.chars().map(fold) {
            if (48..=57).contains(&ch) {
                insert(key(0, ch))
            }
            if let Some(prev) = prior {
                insert(key(prev, ch))
            }
            prior = Some(ch);
        }
    }
    fn rarest(&self, s: &str) -> Option<usize> {
        let mut chars = s.chars().map(fold);
        let mut last = chars.next()?;
        let mut best = None;
        for c in chars {
            let k = key(last, c);
            if best.is_none_or(|b: usize| self.buckets[k].len() < self.buckets[b].len()) {
                best = Some(k)
            }
            last = c;
        }
        let selected = best.or_else(|| (48..=57).contains(&last).then_some(key(0, last)))?;
        Some(selected)
    }
    fn probe(
        &self,
        terms: &RecallLexemes,
        aliases: &Aliases,
        fields: &Fields,
        extra: impl Iterator<Item = impl AsRef<str>>,
    ) -> Option<Vec<usize>> {
        if self.disabled || self.count < TINY || self.buckets.is_empty() {
            return None;
        }
        let mut choose = Vec::new();
        let mut word = |s: &str| -> Option<()> {
            let selected = self.rarest(s)?;
            choose.push(selected);
            Some(())
        };
        for (s, _) in &terms.0 {
            word(s)?
        }
        if aliases.0.len() >= 2 {
            for s in aliases.0.iter().flat_map(|g| g.iter()) {
                word(s)?
            }
        }
        for s in fields.numbers() {
            word(s)?
        }
        for s in extra {
            word(s.as_ref())?
        }
        choose.sort_unstable();
        choose.dedup();
        let estimate =
            choose.iter().map(|i| self.buckets[*i].len()).sum::<usize>() + self.slow.len();
        if estimate > self.count / 2 {
            return None;
        }
        let mut indices = Vec::with_capacity(estimate);
        indices.extend_from_slice(&self.slow);
        for ix in choose {
            indices.extend_from_slice(&self.buckets[ix])
        }
        indices.sort_unstable();
        indices.dedup();
        Some(indices.into_iter().map(|n| n as usize).collect())
    }
    // One bounded supplement for noisy, multi-clause owner queries. A hash
    // collision can only nominate a slot. The visible body must match again.
    pub(crate) fn dialogue_slots(&self, terms: &std::collections::HashSet<String>) -> Vec<usize> {
        if self.disabled || self.buckets.is_empty() || terms.len() < 2 {
            return Vec::new();
        }
        let mut probes: Vec<_> = terms
            .iter()
            .filter_map(|w| self.rarest(w))
            .map(|k| (self.buckets[k].len(), k))
            .filter(|(n, _)| *n > 0 && *n <= 96)
            .collect();
        probes.sort_unstable();
        probes.dedup();
        let mut slots = Vec::new();
        for (len, k) in probes.into_iter().take(12) {
            if slots.len() + len > 160 {
                break;
            }
            slots.extend(self.buckets[k].iter().map(|i| *i as usize));
        }
        slots.sort_unstable();
        slots.dedup();
        slots
    }
    pub fn originals(&self, q: &Query) -> Option<Vec<usize>> {
        let rows = self.probe(
            &q.terms,
            &q.aliases,
            &q.fields,
            std::iter::once(&q.q).chain(q.anchors.iter()),
        )?;
        if !q.identifiers.is_empty() {
            return Some(rows);
        }
        Some(self.extend_with(rows, &q.cues))
    }
    fn extend_with(&self, mut rows: Vec<usize>, cues: &super::clues::Cues) -> Vec<usize> {
        // Optional alternatives can only add candidates. Never trade the
        // original probes for a full-table scan or widen policy scope.
        let mut budget = 16384usize;
        let mut visited = std::collections::HashSet::new();
        let original = rows.len();
        for word in cues.probes() {
            let Some(k) = self.rarest(word) else { continue };
            let ids = &self.buckets[k];
            if ids.len() <= budget.min(4096) && visited.insert(k) {
                rows.extend(ids.iter().map(|&n| n as usize));
                budget -= ids.len();
            }
        }
        if rows.len() != original {
            rows.sort_unstable();
            rows.dedup();
        }
        rows
    }
    pub fn facts(
        &self,
        q: &str,
        words: &[&str],
        terms: &RecallLexemes,
        aliases: &Aliases,
        fields: &Fields,
        cues: Option<&super::clues::Cues>,
    ) -> Option<Vec<usize>> {
        let rows = self.probe(
            terms,
            aliases,
            fields,
            std::iter::once(q).chain(words.iter().copied()),
        )?;
        Some(if let Some(c) = cues {
            self.extend_with(rows, c)
        } else {
            rows
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn index_is_a_superset_including_numbers_and_long_bodies() {
        let mut data = (0..8192)
            .map(|n| format!("第{n}份无关材料"))
            .collect::<Vec<_>>();
        for (k, v) in [
            "地点３看到物品４２",
            "piano tuning",
            "归还借阅证",
            "先打包再搬运",
            "周末停车在车库地下二层",
            "请将文档收回",
        ]
        .iter()
        .enumerate()
        {
            data[50 + k * 30] = v.to_string()
        }
        data[1000] = "内容".repeat(1000) + "紫色自行车";
        let mut post = Postings::default();
        for (i, s) in data.iter().enumerate() {
            post.push(i, s)
        }
        for q in [
            "地点3的物品42",
            "PIANO tuning",
            "借阅证",
            "打包",
            "周末在哪里停车",
            "文档",
            "紫色自行车",
            "地址",
        ] {
            let query = Query::new(q);
            if let Some(ids) = post.originals(&query) {
                for (i, s) in data.iter().enumerate() {
                    if query.score(s) > 0 {
                        assert!(ids.binary_search(&i).is_ok(), "{q} {s} missing")
                    }
                }
            }
        }
    }
}
