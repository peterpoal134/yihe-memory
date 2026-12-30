//! Parallel ranking of already-authorized originals. The result is a list of
//! sources to inspect, never an entitlement to use a passage to answer.
use super::{Original, trust::Intent};
use crate::evidence::{self, Query, answer_field::Need};

pub(crate) fn evidence_use(q: &str, r: &Original) -> &'static str {
    if r.role != "用户"
        || evidence::strength(evidence::kind(r)) < 2
        || Need::parse(q).is_some_and(|n| !n.permits(&r.text))
        || !Intent::new(q).permits(&r.text)
    {
        "related"
    } else {
        "source"
    }
}
struct Nomination<'a> {
    row: &'a Original,
    cosine: f32,
    compatible: bool,
    lexical: bool,
}
#[derive(Default)]
pub(super) struct Fusion<'a> {
    head: Vec<Nomination<'a>>,
}
impl<'a> Fusion<'a> {
    // Called in descending vector order, after identity, disclosure, thread,
    // echo and explicit identifier/field checks. Scores must be comparable.
    pub(super) fn offer(
        &mut self,
        row: &'a Original,
        cosine: f32,
        compatible: bool,
        lexical: bool,
    ) {
        if self.head.len() >= 12
            || !cosine.is_finite()
            || cosine < 0.0
            || self
                .head
                .iter()
                .any(|n| n.row.text.trim() == row.text.trim())
        {
            return;
        }
        self.head.push(Nomination {
            row,
            cosine,
            compatible,
            lexical,
        });
    }
    pub(super) fn combine(
        self,
        q: &str,
        query: &Query,
        strict: &mut Vec<&'a Original>,
        discovery: bool,
    ) {
        let intent = Intent::new(q);
        let need = Need::parse(q);
        let version = query.latest || query.previous || query.earliest || intent.version_query();
        let choices = self.head;
        let Some(winner) = choices.first() else {
            return;
        };
        let ceiling = winner.cosine;
        let tail = choices.last().unwrap().cosine;
        let separation = ceiling - choices.get(1).map_or(0.0, |x| x.cosine);
        // Confidence depends on separation from the local neighbourhood, not
        // the presence of a particular word. For small sets retain a noise floor.
        let distinct = separation >= 0.025_f32.max((ceiling - tail) * 0.18);
        let exact = strict
            .first()
            .is_some_and(|r| query.score(&evidence::normalize(&r.text)) >= 1000);
        let mut expanded = 0;
        for (rank, n) in choices.iter().enumerate().take(5) {
            if !intent.permits(&n.row.text) {
                continue;
            }
            let supported = strict.iter().any(|v| v.id == n.row.id);
            if !n.compatible {
                // Field mismatch cannot become direct evidence. A weak lead
                // needs either independent text overlap or an isolated maximum.
                if !discovery
                    || rank != 0
                    || (!distinct && !n.lexical)
                    || ceiling < 0.56
                    || !strict.is_empty()
                    || !query.dialogue_eligible()
                    || need
                        .as_ref()
                        .is_none_or(|test| !test.lead_permitted(&n.row.text))
                    || evidence::strength(evidence::kind(n.row)) < 2
                    || (!n.lexical && ceiling < 0.60)
                {
                    continue;
                }
                strict.push(n.row);
                continue;
            }
            if !supported {
                continue;
            }
            let promote = rank == 0
                && !version
                && !exact
                && distinct
                && ceiling >= 0.56
                && evidence::strength(evidence::kind(n.row)) == 2
                && strict
                    .first()
                    .is_none_or(|r| evidence::kind(r) != evidence::Kind::Update);
            if promote {
                if let Some(pos) = strict.iter().position(|r| r.id == n.row.id) {
                    strict[..=pos].rotate_right(1)
                }
            } else if expanded < 2
                && !version
                && n.cosine >= ceiling - 0.10
                && let Some(pos) = strict.iter().position(|r| r.id == n.row.id)
                && pos >= 5
            {
                strict[3 + expanded..=pos].rotate_right(1);
                expanded += 1;
            }
        }
        // Caller applies the same role, version and feedback constraints last.
    }
}
