//! The caller supplies authenticated metadata. Never infer scope or dates from message text.
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy)]
pub struct SourceRow<'a> {
    pub id: &'a str,
    pub scope: &'a str,
    pub at: i64,
    pub trusted: bool,
}

#[derive(Clone, Copy, Default)]
pub struct TimeBounds {
    pub from: Option<i64>,
    pub to: Option<i64>,
}

fn valid_atom(s: &str) -> bool {
    !s.is_empty() && s.len() <= 256 && s.trim() == s && !s.chars().any(char::is_control)
}

pub fn eligible_ids<'a>(
    scope: &str,
    rows: impl IntoIterator<Item = SourceRow<'a>>,
    bounds: TimeBounds,
) -> HashSet<String> {
    if !valid_atom(scope) || bounds.from.zip(bounds.to).is_some_and(|(a, b)| a > b) {
        return HashSet::new();
    }
    // Check conflicts before filtering by date. A conflicting duplicate
    // outside the requested window must still disqualify the id.
    let mut times = HashMap::new();
    for row in rows {
        if row.trusted
            && row.scope == scope
            && (1..=253_402_300_799).contains(&row.at)
            && valid_atom(row.id)
        {
            times
                .entry(row.id)
                .and_modify(|t| {
                    if *t != Some(row.at) {
                        *t = None;
                    }
                })
                .or_insert(Some(row.at));
        }
    }
    times
        .into_iter()
        .filter_map(|(id, at)| {
            let at = at?;
            (bounds.from.is_none_or(|v| at >= v) && bounds.to.is_none_or(|v| at <= v))
                .then(|| id.to_owned())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, at: i64) -> SourceRow<'_> {
        SourceRow {
            id,
            scope: "owner",
            at,
            trusted: true,
        }
    }

    #[test]
    fn checks_scope_and_trust_before_looking_for_duplicate_ids() {
        let foreign = SourceRow {
            scope: "elsewhere",
            ..row("x", 1)
        };
        let untrusted = SourceRow {
            trusted: false,
            ..row("y", 2)
        };
        assert!(eligible_ids("owner", [foreign, untrusted], TimeBounds::default()).is_empty());
        let ids = eligible_ids(
            "owner",
            [foreign, untrusted, row("x", 3)],
            TimeBounds::default(),
        );
        assert_eq!(ids, HashSet::from(["x".to_owned()]));
    }

    #[test]
    fn validates_ids_and_times_and_includes_both_boundaries() {
        let rows = [
            row("a", 2),
            row("b", 3),
            row("a", 2),
            row("z", 1),
            row("zero", 0),
            row("end", 253_402_300_800),
            row("x\n", 2),
            row("", 2),
        ];
        let range = TimeBounds {
            from: Some(2),
            to: Some(3),
        };
        assert_eq!(
            eligible_ids("owner", rows, range),
            HashSet::from(["a".into(), "b".into()])
        );
        assert_eq!(eligible_ids("owner", rows, TimeBounds::default()).len(), 3);
        assert!(
            eligible_ids(
                "owner",
                rows,
                TimeBounds {
                    from: range.to,
                    to: range.from
                }
            )
            .is_empty()
        );
        assert!(eligible_ids("", rows, TimeBounds::default()).is_empty());
    }

    #[test]
    fn conflicting_timestamps_stay_excluded_in_either_order() {
        let rows = [row("x", 5), row("x", 2), row("x", 2), row("y", 2)];
        let range = TimeBounds {
            from: None,
            to: Some(2),
        };
        let expected = HashSet::from(["y".into()]);
        assert_eq!(eligible_ids("owner", rows, range), expected);
        assert_eq!(
            eligible_ids("owner", rows.into_iter().rev(), range),
            expected
        );
    }
}
