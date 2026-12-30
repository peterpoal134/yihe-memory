//! Per-query evidence for the existing lexical gate. No durable index, query
//! expansion, or privileged text. Only eligible matches may contribute counts.
use crate::knowledge::RecallLexemes;

pub(crate) const MAX_FEATURES: usize = 96;
#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct Match {
    pub score: u16,
    pub pairs: u8,
    bits: u128,
}
impl Match {
    pub fn words(bits: u128, score: u16, pairs: u8) -> Self {
        Self { bits, score, pairs }
    }
}

// Document frequency is measured over allowed candidates, not all identities.
// Use query term presence once per row, so repeated boilerplate cannot win by
// repetition. Integer IDF only breaks close ties; evidence class stays intact.
pub(crate) struct Frequencies {
    documents: usize,
    counts: [usize; MAX_FEATURES],
}
impl Frequencies {
    pub fn new() -> Self {
        Self {
            documents: 0,
            counts: [0; MAX_FEATURES],
        }
    }
    pub fn add(&mut self, m: Match) {
        if m.score == 0 {
            return;
        }
        self.documents += 1;
        let mut bits = m.bits;
        while bits != 0 {
            self.counts[bits.trailing_zeros() as usize] += 1;
            bits &= bits - 1;
        }
    }
    pub fn weights(&self) -> Weights {
        let mut w = Weights([0; MAX_FEATURES]);
        for (v, &n) in w.0.iter_mut().zip(self.counts.iter()) {
            if n > 0 {
                // Smooth low counts toward ubiquitous, so a couple of edits
                // are not mistaken for a collection of independent topics.
                const SMOOTH: f64 = 8.0;
                let ratio = (self.documents as f64 + SMOOTH) / (n as f64 + SMOOTH);
                // Half-bit steps retain evidence when two overlapping sets of
                // roughly equal size differ by one shared document.
                *v = (2.0 * ratio.log2()).min(24.0) as u16;
            }
        }
        w
    }
}
pub(crate) struct Weights([u16; MAX_FEATURES]);
impl Weights {
    pub fn rarity(&self, m: Match) -> u16 {
        let mut bits = m.bits;
        let mut total = 0;
        while bits != 0 {
            total += self.0[bits.trailing_zeros() as usize];
            bits &= bits - 1;
        }
        total
    }
}

pub(crate) fn features(terms: &RecallLexemes, body: &str, bound: bool) -> (u128, u16) {
    let mut bits = 0u128;
    let mut total = 0;
    for (i, (key, weight)) in terms.0.iter().take(MAX_FEATURES).enumerate() {
        // A numeral attached to a query field is not a stand-alone keyword.
        // Other kinds of identifiers keep the ordinary token boundary rules.
        if bound && key.chars().all(digits) {
            continue;
        }
        if contains(body, key) {
            // N-grams across possessives, aspect particles and copulas can
            // appear rare solely because a sentence was reordered.
            if !key.contains(['的', '了', '是', '过']) {
                bits |= 1u128 << i;
            }
            total += weight;
        }
    }
    (bits, if total >= 2 { total } else { 0 })
}

// Do not allow a substring at the edge of a number or mixed identifier to
// masquerade as a literal hit. Chinese next to ASCII is a word boundary.
pub(crate) fn contains(hay: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let left = needle.as_bytes()[0].is_ascii_alphanumeric();
    let right = needle.as_bytes()[needle.len() - 1].is_ascii_alphanumeric();
    let left = left || needle.chars().next().is_some_and(digits);
    let right = right || needle.chars().next_back().is_some_and(digits);
    if !(left || right) {
        return hay.contains(needle);
    }
    hay.match_indices(needle).any(|(start, _)| {
        let end = start + needle.len();
        (!left
            || start == 0
            || !hay[..start]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || digits(c)))
            && (!right
                || end == hay.len()
                || !hay[end..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphanumeric() || digits(c)))
            && !(needle.as_bytes()[0].is_ascii_digit()
                && start >= 2
                && hay.as_bytes()[start - 1] == b'.'
                && hay.as_bytes()[start - 2].is_ascii_digit())
            && !(needle.as_bytes()[needle.len() - 1].is_ascii_digit()
                && hay.as_bytes().get(end) == Some(&b'.')
                && hay.as_bytes().get(end + 1).is_some_and(u8::is_ascii_digit))
    })
}
fn han(c: char) -> bool {
    matches!(c as u32,0x3400..=0x9fff|0xf900..=0xfaff|0x20000..=0x323af)
}
fn sep(c: char) -> bool {
    c.is_whitespace() || matches!(c, '#' | '＃' | '：' | ':' | '=' | '－' | '-' | '_' | '第')
}
fn left_label(prefix: &str) -> &str {
    let part = prefix.trim_end_matches(sep);
    let mut rev = part.char_indices().rev();
    match rev.next() {
        Some((_, c)) if han(c) => {
            if let Some((i, d)) = rev.next()
                && han(d)
            {
                &part[i..]
            } else {
                ""
            }
        }
        Some((_, c)) if c.is_ascii_alphabetic() => part
            .rsplit(|c: char| !c.is_ascii_alphabetic())
            .next()
            .unwrap_or(""),
        _ => "",
    }
}
// Prices, durations and dates often change. A number with a measure
// word is not a stable identity, so don't veto newer evidence on it.
fn measured(suffix: &str) -> bool {
    suffix.trim_start().starts_with([
        '元', '块', '角', '万', '亿', '岁', '人', '名', '年', '月', '日', '天', '周', '点', '时',
        '分', '秒', '次', '个', '件', '只', '台', '本', '米', '斤', '克', '倍', '%', '％',
    ]) || suffix.trim_start().starts_with("小时")
}
fn right_label(suffix: &str) -> &str {
    let part = suffix.trim_start_matches(char::is_whitespace);
    let mut chars = part.chars();
    let Some(c) = chars.next() else { return "" };
    if han(c)
        && let Some(d) = chars.next()
        && han(d)
    {
        return &part[..c.len_utf8() + d.len_utf8()];
    }
    ""
}
fn digits(c: char) -> bool {
    c.is_ascii_digit() || ('０'..='９').contains(&c)
}
fn values(s: &str, mut f: impl FnMut(&str, &str, &str)) {
    let mut it = s.char_indices().peekable();
    while let Some((start, c)) = it.next() {
        if !digits(c) {
            continue;
        }
        while it.peek().is_some_and(|(_, ch)| digits(*ch)) {
            it.next();
        }
        if let Some(&(_, '.' | '．')) = it.peek()
            && it.clone().nth(1).is_some_and(|(_, ch)| digits(ch))
        {
            it.next();
            while it.peek().is_some_and(|(_, ch)| digits(*ch)) {
                it.next();
            }
        }
        let end = it.peek().map_or(s.len(), |(pos, _)| *pos);
        let after = &s[end..];
        if measured(after) {
            continue;
        }
        let left = left_label(&s[..start]);
        let right = right_label(&s[end..]);
        if !left.is_empty() || !right.is_empty() {
            f(left, &s[start..end], right)
        }
    }
}
fn digit_key(c: char) -> char {
    match c {
        '０'..='９' => char::from(b'0' + (c as u32 - '０' as u32) as u8),
        '．' => '.',
        _ => c,
    }
}
fn same_value(a: &str, b: &str) -> bool {
    a == b
        || (!(a.is_ascii() && b.is_ascii())
            && a.chars().map(digit_key).eq(b.chars().map(digit_key)))
}

// Capture both sides of a number without assuming a product vocabulary.
// A value for a different field (including the row's own ID) does not count.
// The right-hand label is a weaker hint for prefix ordinals and is not a veto.
struct Field {
    left: String,
    value: String,
    right: String,
}

// An optional negative filter. A mismatch is conclusive only for the same
// exact left label and one value on BOTH sides. Never accept from this key.
#[derive(Default, Copy, Clone)]
pub(crate) struct SingleField(u64, u32);
impl SingleField {
    fn new(label: &str, number: &str) -> Self {
        let mut s = label.chars();
        let Some(a) = s.next() else {
            return Self::default();
        };
        let b = s.next().map_or(0, |c| 1 + c as u64);
        if s.next().is_some() {
            return Self::default();
        }
        let v = number
            .chars()
            .map(digit_key)
            .fold(0u32, |acc, c| acc.wrapping_mul(31).wrapping_add(c as u32));
        Self(((1 + a as u64) << 32) | b, v)
    }
    pub fn from_text(body: &str) -> Self {
        let mut key = Self::default();
        let mut seen = false;
        values(body, |a, n, _| {
            key = if seen {
                Self::default()
            } else {
                Self::new(a, n)
            };
            seen = true;
        });
        key
    }
    pub fn permits(self, other: Self) -> bool {
        self.0 == 0 || self.0 != other.0 || self.1 == other.1
    }
}
pub(crate) struct Fields(Vec<Field>);
impl Fields {
    pub(super) fn numbers(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(|f| f.value.as_str())
    }
    pub fn new(q: &str) -> Self {
        let mut fields = vec![];
        values(q, |a, n, b| {
            if fields.len() < 16 {
                fields.push(Field {
                    left: a.into(),
                    value: n.into(),
                    right: b.into(),
                })
            }
        });
        Self(fields)
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn single_key(&self) -> SingleField {
        match self.0.as_slice() {
            [f] => SingleField::new(&f.left, &f.value),
            _ => SingleField::default(),
        }
    }
    pub fn check(&self, body: &str) -> Option<u8> {
        if self.0.is_empty() {
            return Some(0);
        }
        let (mut seen, mut yes, mut alternatives, mut suffix) = (0u16, 0u16, 0u16, 0u16);
        values(body, |a, n, b| {
            for (i, k) in self.0.iter().enumerate() {
                let flag = 1u16 << i;
                if !a.is_empty() && a == k.left {
                    seen |= flag;
                    if same_value(&k.value, n) {
                        yes |= flag;
                        for (j, other) in self.0.iter().enumerate() {
                            if k.left == other.left {
                                alternatives |= 1u16 << j;
                            }
                        }
                    }
                }
                if !b.is_empty() && b == k.right && same_value(&k.value, n) {
                    suffix |= flag;
                }
            }
        });
        if seen & !alternatives != 0 {
            return None;
        }
        Some((yes | suffix).count_ones() as u8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_shared_terms_beat_a_newer_single_term_in_a_dense_tie() {
        let left = Match::words(1, 6, 0);
        let right = Match::words(2, 6, 0);
        let both = Match::words(3, 11, 0);
        let mut f = Frequencies::new();
        for _ in 0..24 {
            f.add(left);
            f.add(right);
        }
        f.add(both);
        let w = f.weights();
        assert!(w.rarity(both) > w.rarity(left).max(w.rarity(right)));
    }

    #[test]
    fn compact_numeric_veto_never_drops_an_eligible_alternative() {
        for q in [
            "单号02",
            "单号２",
            "单号1.2",
            "单号2 单号3",
            "借书证",
            "A1",
            "组3",
            "编号7",
        ] {
            let f = Fields::new(q);
            for x in [
                "单号2",
                "单号０２",
                "单号１．２",
                "单号10，单号2",
                "单号3，编号8",
                "编号7",
                "A3",
                "今天3天",
                "组4",
                "",
            ] {
                assert!(
                    f.single_key().permits(SingleField::from_text(x)) || f.check(x).is_none(),
                    "{q} vs {x}"
                );
            }
        }
        assert!(
            !Fields::new("单号2")
                .single_key()
                .permits(SingleField::from_text("单号12"))
        );
    }
    #[test]
    fn identifier_edges_and_fractions() {
        for (s, q) in [
            ("k772", "77"),
            ("４２７", "４２"),
            ("代号117", "代号11"),
            ("甲12.5", "12"),
            ("1.25", "25"),
            ("x9a", "x9"),
        ] {
            assert!(!contains(s, q), "{s} / {q}");
        }
        assert!(contains("前一项x9已经完成", "x9"));
        assert!(contains("速率12.50元", "12.50"));
    }
    #[test]
    fn pairings_are_local_to_the_field_not_the_record_id() {
        let q = Fields::new("组别７，编号:008 或编号:017");
        assert_eq!(q.check("第008行，编号 080，组别7"), None);
        assert_eq!(q.check("编号017，消息序号80，组别 7"), Some(2));
        assert_eq!(q.check("编号8，组别7"), None);
        assert_eq!(q.check("编号008，组别70"), None);
        assert!(Fields::new("名额3人，预算700元，2025年").is_empty());
    }
}
