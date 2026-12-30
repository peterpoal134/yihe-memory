//! Exact read-only archive confirmation and literal current-session history.
//! Host integration must derive Session from verified adapter bindings, not a submitted owner.
//! Hold one authoritative archive snapshot across either public operation, with no model calls.
//! UTC bounds here are trusted, normalized milliseconds; host parsing/auto-time and compaction
//! remain adapter responsibilities.
#![cfg(windows)]
use crate::json::{Value, stringify};
use std::{
    collections::HashSet,
    ffi::c_void,
    ops::Range,
    ptr::{null, null_mut},
};

pub const MAX_CONFIRMATIONS: usize = 256;
pub const MAX_SOURCES: usize = 48;
pub const MAX_GROUPS: usize = 4;
pub const MAX_QUOTE_CHARS: usize = 400;
pub const MAX_OUTPUT_BYTES: usize = 12_000;
const MAX_ORIGINAL_UTF16: usize = 65_536;
const MAX_POLICY_RANGES: usize = 128;

#[link(name = "bcrypt")]
unsafe extern "system" {
    fn BCryptOpenAlgorithmProvider(
        handle: *mut *mut c_void,
        alg: *const u16,
        implementation: *const u16,
        flags: u32,
    ) -> i32;
    fn BCryptHash(
        handle: *mut c_void,
        secret: *const u8,
        secret_len: u32,
        input: *const u8,
        input_len: u32,
        output: *mut u8,
        output_len: u32,
    ) -> i32;
    fn BCryptCloseAlgorithmProvider(handle: *mut c_void, flags: u32) -> i32;
}

pub struct BodyHash([u8; 32]);

impl BodyHash {
    pub fn from_hex(hex: &str) -> Result<Self, &'static str> {
        if hex.len() != 64
            || !hex
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
        {
            return Err("invalid_body_sha256");
        }
        let digit = |b| if b <= b'9' { b - b'0' } else { b - b'a' + 10 };
        let mut out = [0; 32];
        for (i, pair) in hex.as_bytes().as_chunks::<2>().0.iter().enumerate() {
            out[i] = digit(pair[0]) * 16 + digit(pair[1]);
        }
        Ok(Self(out))
    }
    pub fn sha256(body: &str) -> Result<Self, &'static str> {
        // Algorithm provider is opened and closed within the operation; no shared
        // opaque handle across request threads. Bounded originals are checked by callers.
        let input_len = u32::try_from(body.len()).map_err(|_| "original_too_large")?;
        let algorithm = [83u16, 72, 65, 50, 53, 54, 0]; // SHA256
        let mut handle = null_mut();
        let status =
            unsafe { BCryptOpenAlgorithmProvider(&mut handle, algorithm.as_ptr(), null(), 0) };
        if status < 0 || handle.is_null() {
            return Err("sha256_unavailable");
        }
        let mut out = [0; 32];
        let status = unsafe {
            let status = BCryptHash(
                handle,
                null(),
                0,
                body.as_ptr(),
                input_len,
                out.as_mut_ptr(),
                out.len() as u32,
            );
            BCryptCloseAlgorithmProvider(handle, 0);
            status
        };
        if status < 0 {
            return Err("sha256_unavailable");
        }
        Ok(Self(out))
    }
    pub(crate) fn hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }
    #[cfg(test)]
    pub(crate) fn test_hex(&self) -> String {
        self.hex()
    }
    fn matches(&self, body: &str) -> Result<bool, &'static str> {
        let actual = Self::sha256(body)?;
        Ok(self.0 == actual.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    User,
    Assistant,
}
impl Role {
    fn tag(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
        }
    }
}

#[derive(Clone, Copy)]
pub struct Session<'a> {
    pub owner: &'a str,
    pub conversation: &'a str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MessageKey<'a> {
    pub message_id: &'a str,
    pub role: Role,
}

pub struct Expected<'a> {
    pub key: MessageKey<'a>,
    pub body_sha256: BodyHash,
}

pub struct Stored {
    pub owner: String,
    pub conversation: String,
    pub external_message_id: String,
    pub source_message_id: String,
    pub role: Role,
    pub recorded_at_ms: u64,
    /// Monotonic authoritative ingest position in this archive. Not host seq.
    pub order: u64,
    pub body: String,
}

pub enum Original {
    Stored(Stored),
    Deleted,
    Missing,
}

impl Stored {
    // Only the store supplies this id. A migrated record may acknowledge
    // an exact archive receipt, but cannot be a live question or a quote.
    fn valid_for_history(&self, session: Session<'_>, key: MessageKey<'_>) -> bool {
        !self.source_message_id.starts_with("msg-legacy-") && self.valid(session, key)
    }
    fn valid(&self, session: Session<'_>, key: MessageKey<'_>) -> bool {
        self.owner == session.owner
            && self.conversation == session.conversation
            && self.external_message_id == key.message_id
            && self.role == key.role
            && valid_id(&self.source_message_id)
            && !self.body.trim().is_empty()
            && self.body.len() <= MAX_ORIGINAL_UTF16 * 4
            && self.body.encode_utf16().count() <= MAX_ORIGINAL_UTF16
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confirmation {
    Stored,
    Missing,
    Deleted,
    Mismatch,
}
impl Confirmation {
    fn tag(self) -> &'static str {
        match self {
            Self::Stored => "stored",
            Self::Missing => "missing",
            Self::Deleted => "deleted",
            Self::Mismatch => "mismatch",
        }
    }
}
pub struct ConfirmationItem {
    pub message_id: String,
    pub role: Role,
    pub state: Confirmation,
}
pub struct ConfirmationReceipt {
    pub confirmed: bool,
    pub items: Vec<ConfirmationItem>,
}
impl ConfirmationReceipt {
    pub fn to_wire(&self) -> Value {
        object([
            ("confirmed", Value::Bool(self.confirmed)),
            (
                "items",
                Value::Array(
                    self.items
                        .iter()
                        .map(|i| {
                            object([
                                ("message_id", text(&i.message_id)),
                                ("role", text(i.role.tag())),
                                ("state", text(i.state.tag())),
                            ])
                        })
                        .collect(),
                ),
            ),
        ])
    }
}

fn valid_id(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 512 && !s.chars().any(char::is_control)
}

pub fn confirm_archive(
    session: Session<'_>,
    requested: &[Expected<'_>],
    lookup: impl Fn(Session<'_>, MessageKey<'_>) -> Result<Original, &'static str>,
) -> Result<ConfirmationReceipt, &'static str> {
    if !valid_id(session.owner) || !valid_id(session.conversation) {
        return Err("invalid_session");
    }
    if requested.is_empty() || requested.len() > MAX_CONFIRMATIONS {
        return Err("archive_confirmation_limit");
    }
    let mut seen = HashSet::new();
    for row in requested {
        if !valid_id(row.key.message_id) || !seen.insert(row.key) {
            return Err("invalid_or_duplicate_archive_key");
        }
    }
    let mut out = Vec::with_capacity(requested.len());
    for row in requested {
        let state = match lookup(session, row.key)? {
            Original::Stored(s)
                if s.valid(session, row.key) && row.body_sha256.matches(&s.body)? =>
            {
                Confirmation::Stored
            }
            Original::Stored(s) if s.valid(session, row.key) => Confirmation::Mismatch,
            Original::Stored(_) | Original::Missing => Confirmation::Missing,
            Original::Deleted => Confirmation::Deleted,
        };
        out.push(ConfirmationItem {
            message_id: row.key.message_id.to_owned(),
            role: row.key.role,
            state,
        });
    }
    Ok(ConfirmationReceipt {
        confirmed: out.iter().all(|i| i.state == Confirmation::Stored),
        items: out,
    })
}

pub struct Candidate<'a> {
    pub seq: u64,
    pub expected: Expected<'a>,
    pub event_time_ms: u64,
    pub neighbor_of: Option<u64>,
}

#[derive(Default, Clone, Copy)]
pub struct Window {
    /// Validated UTC bounds, inclusive.
    pub from_ms: Option<u64>,
    pub to_ms: Option<u64>,
    /// Authoritative capture start applied to host event timestamp, exclusive.
    pub capture_after_ms: Option<u64>,
    pub after_seq: Option<u64>,
    pub before_seq: Option<u64>,
}

pub struct Request<'a> {
    pub current: Expected<'a>,
    pub keyword: &'a str,
    pub candidates: &'a [Candidate<'a>],
    pub ascending: bool,
    pub window: Window,
    pub enabled: bool, // Both capture and history allowed by authenticated policy.
}

/// Exact code-point ranges returned by trusted original+raw+derived disclosure checks.
/// A denied intersecting derived projection must add its protected ranges here.
/// Missing active raw evidence should return no allowed spans (fail closed).
#[derive(Default)]
pub struct PolicySpans {
    pub allowed: Vec<Range<usize>>,
    pub protected: Vec<Range<usize>>,
}
impl PolicySpans {
    pub fn whole_body(body: &str) -> Self {
        Self {
            allowed: std::iter::once(0..body.chars().count()).collect(),
            protected: vec![],
        }
    }
}

pub struct Quote {
    pub seq: u64,
    pub message_id: String,
    pub source_message_id: String,
    pub role: Role,
    pub recorded_at_ms: u64,
    pub start: usize,
    pub end: usize,
    pub text: String,
    pub truncated: bool,
}
pub struct Group {
    pub matched: Quote,
    pub previous: Option<Quote>,
    pub next: Option<Quote>,
}
pub struct HistoryReceipt {
    pub state: &'static str,
    pub keyword: String,
    pub groups: Vec<Group>,
    pub next_before_seq: Option<u64>,
    pub next_after_seq: Option<u64>,
    pub output_truncated: bool,
}
impl HistoryReceipt {
    pub fn to_wire(&self) -> Value {
        let row = |q: &Quote| {
            object([
                ("seq", num(q.seq)),
                ("message_id", text(&q.message_id)),
                ("source_message_id", text(&q.source_message_id)),
                ("role", text(q.role.tag())),
                ("recorded_at_ms", num(q.recorded_at_ms)),
                ("start", num(q.start)),
                ("end", num(q.end)),
                ("text", text(&q.text)),
                ("truncated", Value::Bool(q.truncated)),
            ])
        };
        let optional_number = |value: Option<u64>| value.map_or(Value::Null, num);
        object([
            ("scope", text("current_conversation")),
            ("coverage", text("bounded_host_candidates")),
            (
                "note",
                text("仅返回当前会话经许可的历史原话；结果有范围，未找到不代表从未说过。"),
            ),
            ("state", text(self.state)),
            ("keyword", text(&self.keyword)),
            ("next_before_seq", optional_number(self.next_before_seq)),
            ("next_after_seq", optional_number(self.next_after_seq)),
            ("output_truncated", Value::Bool(self.output_truncated)),
            (
                "results",
                Value::Array(
                    self.groups
                        .iter()
                        .map(|g| {
                            object([
                                ("match", row(&g.matched)),
                                ("previous", g.previous.as_ref().map_or(Value::Null, row)),
                                ("next", g.next.as_ref().map_or(Value::Null, row)),
                            ])
                        })
                        .collect(),
                ),
            ),
        ])
    }
}

fn object(rows: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Value::Object(rows.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}
fn text(s: &str) -> Value {
    Value::String(s.to_owned())
}
fn num(n: impl ToString) -> Value {
    Value::Number(n.to_string())
}

fn approved_ranges(spans: PolicySpans, size: usize) -> Result<Vec<Range<usize>>, &'static str> {
    let valid = |r: &Range<usize>| r.start < r.end && r.end <= size;
    if spans.allowed.len() + spans.protected.len() > MAX_POLICY_RANGES
        || spans
            .allowed
            .iter()
            .chain(&spans.protected)
            .any(|r| !valid(r))
    {
        return Err("invalid_disclosure_ranges");
    }
    let merge = |mut ranges: Vec<Range<usize>>| {
        ranges.sort_by_key(|r| r.start);
        let mut out: Vec<Range<usize>> = Vec::new();
        for row in ranges {
            if let Some(prev) = out.last_mut().filter(|prev| row.start <= prev.end) {
                prev.end = prev.end.max(row.end);
            } else {
                out.push(row);
            }
        }
        out
    };
    let mut allowed = merge(spans.allowed);
    let protected = merge(spans.protected);
    for block in protected {
        allowed = allowed
            .into_iter()
            .flat_map(|a| {
                if a.start >= block.end || a.end <= block.start {
                    [Some(a), None]
                } else {
                    [
                        (a.start < block.start).then_some(a.start..block.start),
                        (a.end > block.end).then_some(block.end..a.end),
                    ]
                }
            })
            .flatten()
            .collect();
    }
    Ok(allowed)
}

fn unicode_literal(whole: &str, keyword: &str) -> Option<Range<usize>> {
    let mut folded = String::with_capacity(whole.len());
    let mut offsets = Vec::new();
    for ch in whole.chars() {
        offsets.push(folded.len());
        folded.extend(ch.to_lowercase());
    }
    offsets.push(folded.len());
    // Require original code-point boundaries after folding expansions (e.g. İ).
    // Advancing by one UTF-8 char keeps valid overlapping literal occurrences eligible.
    let mut start = 0;
    while let Some(first) = folded[start..].find(keyword).map(|n| n + start) {
        if let (Ok(a), Ok(b)) = (
            offsets.binary_search(&first),
            offsets.binary_search(&(first + keyword.len())),
        ) {
            return Some(a..b);
        }
        start = first + folded[first..].chars().next()?.len_utf8();
    }
    None
}

fn quote(
    source: &Stored,
    seq: u64,
    keyword: &str,
    is_match: bool,
    spans: PolicySpans,
) -> Result<Option<Quote>, &'static str> {
    let offsets: Vec<_> = source
        .body
        .char_indices()
        .map(|(i, _)| i)
        .chain(std::iter::once(source.body.len()))
        .collect();
    let size = offsets.len() - 1;
    for range in approved_ranges(spans, size)? {
        let s = &source.body[offsets[range.start]..offsets[range.end]];
        let hit = if is_match && !keyword.is_empty() {
            let Some(hit) = unicode_literal(s, keyword) else {
                continue;
            };
            Some((range.start + hit.start, range.start + hit.end))
        } else {
            None
        };
        let mut start = hit.map_or(range.start, |(left, _)| {
            left.saturating_sub(MAX_QUOTE_CHARS / 3).max(range.start)
        });
        let mut end = (start + MAX_QUOTE_CHARS).min(range.end);
        if let Some((_, right)) = hit
            && end < right
        {
            end = right;
            start = end.saturating_sub(MAX_QUOTE_CHARS).max(range.start);
        }
        let text = &source.body[offsets[start]..offsets[end]];
        if !text.trim().is_empty() {
            return Ok(Some(Quote {
                seq,
                message_id: source.external_message_id.clone(),
                source_message_id: source.source_message_id.clone(),
                role: source.role,
                recorded_at_ms: source.recorded_at_ms,
                start,
                end,
                text: text.to_owned(),
                truncated: start > 0 || end < size,
            }));
        }
    }
    Ok(None)
}

pub(crate) struct WireHistory<'a> {
    pub current: Expected<'a>,
    pub keyword: &'a str,
    pub candidates: Vec<Candidate<'a>>,
    pub ascending: bool,
    pub window: Window,
}

pub(crate) fn parse_wire(value: &Value) -> Result<WireHistory<'_>, &'static str> {
    const BODY_FIELDS: &[&str] = &[
        "sender",
        "conversation",
        "request_message_id",
        "request_body_sha256",
        "keyword",
        "sources",
        "ascending",
        "from_time_ms",
        "to_time_ms",
        "capture_after_ms",
        "after_seq",
        "before_seq",
    ];
    const SOURCE_FIELDS: &[&str] = &[
        "seq",
        "message_id",
        "role",
        "body_sha256",
        "event_time_ms",
        "neighbor_of",
    ];
    let valid_fields = |v: &Value, allowed: &[&str]| match v {
        Value::Object(entries) => entries.keys().all(|k| allowed.contains(&k.as_str())),
        _ => false,
    };
    fn string<'a>(v: &'a Value, key: &str) -> Result<&'a str, &'static str> {
        v.get(key)
            .and_then(Value::as_str)
            .ok_or("invalid_history_text")
    }
    let number = |v: &Value, key| match v.get(key) {
        None => Ok(None),
        Some(Value::Number(s)) if s.len() <= 20 && s.bytes().all(|b| b.is_ascii_digit()) => s
            .parse::<u64>()
            .map(Some)
            .map_err(|_| "invalid_history_numeric_field"),
        Some(_) => Err("invalid_history_numeric_field"),
    };
    let timestamp = |v: &Value, key| {
        number(v, key)?
            .filter(|n| *n <= crate::admin::MAX_RECORDED_AT_MS)
            .map(Some)
            .or_else(|| v.get(key).is_none().then_some(None))
            .ok_or("invalid_history_timestamp")
    };
    if !valid_fields(value, BODY_FIELDS) {
        return Err("invalid_history_fields");
    }
    let keyword = value
        .get("keyword")
        .map_or(Ok(""), |v| v.as_str().ok_or("invalid_history_keyword"))?;
    let current = Expected {
        key: MessageKey {
            message_id: string(value, "request_message_id")?,
            role: Role::User,
        },
        body_sha256: BodyHash::from_hex(string(value, "request_body_sha256")?)?,
    };
    let ascending = match value.get("ascending") {
        None | Some(Value::Bool(false)) => false,
        Some(Value::Bool(true)) => true,
        _ => return Err("invalid_history_sort"),
    };
    let window = Window {
        from_ms: timestamp(value, "from_time_ms")?,
        to_ms: timestamp(value, "to_time_ms")?,
        capture_after_ms: timestamp(value, "capture_after_ms")?,
        after_seq: number(value, "after_seq")?,
        before_seq: number(value, "before_seq")?,
    };
    let raw = value
        .get("sources")
        .and_then(Value::as_array)
        .filter(|items| items.len() <= MAX_SOURCES)
        .ok_or("invalid_history_source_limit")?;
    let candidates = raw
        .iter()
        .map(|source| {
            if !valid_fields(source, SOURCE_FIELDS) {
                return Err("invalid_history_source_fields");
            }
            let role = match string(source, "role")? {
                "user" => Role::User,
                "assistant" => Role::Assistant,
                _ => return Err("invalid_history_source_role"),
            };
            Ok(Candidate {
                seq: number(source, "seq")?.ok_or("invalid_history_source_seq")?,
                expected: Expected {
                    key: MessageKey {
                        message_id: string(source, "message_id")?,
                        role,
                    },
                    body_sha256: BodyHash::from_hex(string(source, "body_sha256")?)?,
                },
                event_time_ms: timestamp(source, "event_time_ms")?
                    .ok_or("invalid_history_source_time")?,
                neighbor_of: number(source, "neighbor_of")?,
            })
        })
        .collect::<Result<Vec<_>, &'static str>>()?;
    Ok(WireHistory {
        current,
        keyword,
        candidates,
        ascending,
        window,
    })
}

pub fn literal_history(
    session: Session<'_>,
    req: Request<'_>,
    lookup: impl Fn(Session<'_>, MessageKey<'_>) -> Result<Original, &'static str>,
    policy: impl Fn(&Stored, &str) -> Result<PolicySpans, &'static str>,
) -> Result<HistoryReceipt, &'static str> {
    if !valid_id(session.owner)
        || !valid_id(session.conversation)
        || !valid_id(req.current.key.message_id)
        || req.current.key.role != Role::User
    {
        return Err("invalid_current_request");
    }
    let keyword = req.keyword.trim();
    let win = req.window;
    if keyword.chars().count() > 80
        || keyword.chars().any(char::is_control)
        || (keyword.is_empty() && win.from_ms.is_none() && win.to_ms.is_none())
        || win.from_ms.zip(win.to_ms).is_some_and(|(a, b)| a > b)
        || win
            .after_seq
            .zip(win.before_seq)
            .is_some_and(|(a, b)| a >= b)
    {
        return Err("invalid_history_keyword_or_window");
    }
    if req.candidates.len() > MAX_SOURCES {
        return Err("history_source_limit");
    }
    let mut keys = HashSet::new();
    let mut seqs = HashSet::new();
    for c in req.candidates {
        if !valid_id(c.expected.key.message_id)
            || !keys.insert(c.expected.key)
            || !seqs.insert(c.seq)
            || c.neighbor_of == Some(c.seq)
        {
            return Err("invalid_or_duplicate_history_source");
        }
    }
    let primaries = req
        .candidates
        .iter()
        .filter(|c| c.neighbor_of.is_none())
        .map(|c| c.seq)
        .collect::<HashSet<_>>();
    if req
        .candidates
        .iter()
        .any(|c| c.neighbor_of.is_some_and(|seq| !primaries.contains(&seq)))
    {
        return Err("history_neighbor_without_anchor");
    }
    let mut out = HistoryReceipt {
        state: "disabled",
        keyword: keyword.to_owned(),
        groups: vec![],
        next_before_seq: None,
        next_after_seq: None,
        output_truncated: false,
    };
    if !req.enabled {
        return Ok(out);
    }
    out.state = "current_request_not_confirmed";
    let Original::Stored(question) = lookup(session, req.current.key)? else {
        return Ok(out);
    };
    if !question.valid_for_history(session, req.current.key)
        || !req.current.body_sha256.matches(&question.body)?
    {
        return Ok(out);
    }
    out.state = "no_authorized_match";
    let keyword = keyword.to_lowercase();
    let mut matches = Vec::new();
    let mut neighbors = Vec::new();
    for c in req.candidates {
        if win.capture_after_ms.is_some_and(|n| c.event_time_ms <= n)
            || win.after_seq.is_some_and(|n| c.seq <= n)
            || win.before_seq.is_some_and(|n| c.seq >= n)
        {
            continue;
        }
        let Original::Stored(source) = lookup(session, c.expected.key)? else {
            continue;
        };
        if !source.valid_for_history(session, c.expected.key)
            || source.order >= question.order
            || source.recorded_at_ms != c.event_time_ms
            || source.recorded_at_ms > question.recorded_at_ms
            || win.from_ms.is_some_and(|t| source.recorded_at_ms < t)
            || win.to_ms.is_some_and(|t| source.recorded_at_ms > t)
            || !c.expected.body_sha256.matches(&source.body)?
        {
            continue;
        }
        let spans = policy(&source, &question.body)?;
        if let Some(q) = quote(&source, c.seq, &keyword, c.neighbor_of.is_none(), spans)? {
            if let Some(anchor) = c.neighbor_of {
                neighbors.push((anchor, source.order, q));
            } else {
                matches.push((source.order, q));
            }
        }
    }
    matches.sort_by_key(|(_, q)| q.seq);
    if !req.ascending {
        matches.reverse();
    }
    let total = matches.len();
    for (order, matched) in matches.into_iter().take(MAX_GROUPS) {
        let seq = matched.seq;
        let pos = |previous| {
            neighbors
                .iter()
                .enumerate()
                .filter(|(_, (anchor, n, x))| {
                    *anchor == seq
                        && if previous {
                            x.seq < seq && *n < order
                        } else {
                            x.seq > seq && *n > order
                        }
                })
                .min_by_key(|(_, (_, _, x))| x.seq.abs_diff(seq))
                .map(|(i, _)| i)
        };
        let prev = pos(true);
        let following = pos(false);
        let mut previous = None;
        let mut next = None;
        for (i, r) in std::mem::take(&mut neighbors).into_iter().enumerate() {
            if Some(i) == prev {
                previous = Some(r.2);
            } else if Some(i) == following {
                next = Some(r.2);
            } else {
                neighbors.push(r);
            }
        }
        out.groups.push(Group {
            matched,
            previous,
            next,
        });
        // Reserve room for final state and sequence cursor numbers.
        if stringify(&out.to_wire()).len() > MAX_OUTPUT_BYTES.saturating_sub(128) {
            out.groups.pop();
            break;
        }
    }
    if let Some(last) = out.groups.last() {
        out.state = "matched";
        if req.ascending {
            out.next_after_seq = Some(last.matched.seq);
        } else {
            out.next_before_seq = Some(last.matched.seq);
        }
    }
    out.output_truncated = total > out.groups.len();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn whole_body_has_one_code_point_range_even_for_empty_input() {
        for (body, len) in [("", 0), ("a中🌿", 3), ("e\u{301}", 2)] {
            let spans = PolicySpans::whole_body(body);
            assert_eq!(spans.allowed.len(), 1);
            assert_eq!(spans.allowed[0], 0..len);
            assert!(spans.protected.is_empty());
        }
    }

    const SESSION: Session<'static> = Session {
        owner: "owner-win",
        conversation: "host-session",
    };
    fn expect<'a>(id: &'a str, role: Role, body: &str) -> Expected<'a> {
        Expected {
            key: MessageKey {
                message_id: id,
                role,
            },
            body_sha256: BodyHash::sha256(body).unwrap(),
        }
    }
    fn fixture(id: &str, body: &str, role: Role, order: u64, conv: &str) -> Original {
        Original::Stored(Stored {
            owner: SESSION.owner.to_owned(),
            conversation: conv.to_owned(),
            external_message_id: id.to_owned(),
            source_message_id: format!("db-{id}"),
            role,
            recorded_at_ms: 1000 + order,
            order,
            body: body.to_owned(),
        })
    }
    fn candidate<'a>(
        id: &'a str,
        body: &str,
        role: Role,
        seq: u64,
        anchor: Option<u64>,
    ) -> Candidate<'a> {
        Candidate {
            seq,
            expected: expect(id, role, body),
            event_time_ms: 1000 + seq,
            neighbor_of: anchor,
        }
    }

    #[test]
    fn confirms_exact_source_role_and_sha_without_disclosing_body() {
        let known =
            BodyHash::from_hex("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
                .unwrap();
        assert!(known.matches("abc").unwrap());
        assert!(!known.matches("abc ").unwrap());
        let expected = [
            expect("matching", Role::User, " 是原话 🐟 "),
            expect("wrong-body", Role::Assistant, "expected"),
            expect("deleted", Role::User, "deleted secret"),
            expect("missing", Role::User, "missing secret"),
            expect("not-mine", Role::User, "another session"),
        ];
        let out = confirm_archive(SESSION, &expected, |session, key| {
            assert_eq!(session.owner, SESSION.owner);
            Ok(match key.message_id {
                "matching" => fixture(
                    key.message_id,
                    " 是原话 🐟 ",
                    Role::User,
                    1,
                    SESSION.conversation,
                ),
                "wrong-body" => fixture(
                    key.message_id,
                    "surprise",
                    Role::Assistant,
                    2,
                    SESSION.conversation,
                ),
                "deleted" => Original::Deleted,
                "not-mine" => fixture(
                    key.message_id,
                    "another session",
                    Role::User,
                    4,
                    "not-my-session",
                ),
                _ => Original::Missing,
            })
        })
        .unwrap();
        assert!(!out.confirmed);
        assert_eq!(
            out.items.iter().map(|i| i.state).collect::<Vec<_>>(),
            [
                Confirmation::Stored,
                Confirmation::Mismatch,
                Confirmation::Deleted,
                Confirmation::Missing,
                Confirmation::Missing,
            ]
        );
        let json = stringify(&out.to_wire());
        assert!(!json.contains("原话") && !json.contains("deleted secret"));
    }

    #[test]
    fn archived_copy_can_confirm_a_receipt_but_cannot_authorize_history() {
        let key = expect("same-key", Role::User, "原话").key;
        let Original::Stored(mut row) =
            fixture(key.message_id, "原话", key.role, 3, SESSION.conversation)
        else {
            unreachable!()
        };
        assert!(row.valid_for_history(SESSION, key));
        row.source_message_id = "msg-legacy-set-3".into();
        assert!(row.valid(SESSION, key));
        assert!(!row.valid_for_history(SESSION, key));
    }

    #[test]
    fn actual_current_question_controls_disclosure_and_neighbor_quotes() {
        let body = "🐟邻居：NOTE-81; 保密区abc";
        let rows = [
            candidate("prev", "上一句", Role::Assistant, 10, Some(11)),
            candidate("target", body, Role::User, 11, None),
            candidate("next", "下一句", Role::User, 12, Some(11)),
            candidate("private", "NOTE-81", Role::User, 9, None),
            candidate("other", "NOTE-81", Role::User, 8, None),
            candidate("future", "NOTE-81", Role::Assistant, 13, None),
            candidate("imported", "NOTE-81", Role::Assistant, 7, None),
        ];
        let lookup = |_: Session<'_>, key: MessageKey<'_>| {
            let (value, order, conv) = match key.message_id {
                "prev" => ("上一句", 10, SESSION.conversation),
                "target" => (body, 11, SESSION.conversation),
                "next" => ("下一句", 12, SESSION.conversation),
                "private" => ("NOTE-81", 9, SESSION.conversation),
                "other" => ("NOTE-81", 8, "other-session"),
                "imported" => ("NOTE-81", 7, SESSION.conversation),
                "future" => ("NOTE-81", 21, SESSION.conversation),
                _ => ("翻一下之前聊的内容", 20, SESSION.conversation),
            };
            let mut found = fixture(key.message_id, value, key.role, order, conv);
            if key.message_id == "imported" {
                let Original::Stored(row) = &mut found else {
                    unreachable!()
                };
                row.source_message_id = "msg-legacy-sample-7".into();
            }
            Ok(found)
        };
        let searched = literal_history(
            SESSION,
            Request {
                current: expect("current", Role::User, "翻一下之前聊的内容"),
                keyword: "note-81",
                candidates: &rows,
                ascending: false,
                window: Default::default(),
                enabled: true,
            },
            lookup,
            |item, asked| {
                assert_eq!(asked, "翻一下之前聊的内容");
                let mut result = PolicySpans::whole_body(&item.body);
                if item.external_message_id == "private" {
                    result.allowed.clear();
                }
                if item.external_message_id == "target" {
                    result.protected.push(11..item.body.chars().count());
                }
                Ok(result)
            },
        )
        .unwrap();
        assert_eq!(searched.state, "matched");
        assert_eq!(searched.groups.len(), 1);
        let g = &searched.groups[0];
        assert_eq!(g.matched.message_id, "target");
        assert_eq!(g.matched.text, body.chars().take(11).collect::<String>());
        assert_eq!(g.matched.source_message_id, "db-target");
        assert_eq!(g.previous.as_ref().unwrap().message_id, "prev");
        assert_eq!(g.next.as_ref().unwrap().message_id, "next");
        assert_eq!(searched.next_before_seq, Some(11));
        assert!(!stringify(&searched.to_wire()).contains("保密区"));
        let no_auth = literal_history(
            SESSION,
            Request {
                current: expect("current", Role::User, "伪造的当前提问"),
                keyword: "NOTE-81",
                candidates: &rows,
                ascending: false,
                window: Default::default(),
                enabled: true,
            },
            lookup,
            |_, _| panic!("A fabricated current question must never reach policy"),
        )
        .unwrap();
        assert_eq!(no_auth.state, "current_request_not_confirmed");
    }

    #[test]
    fn quote_and_wire_are_bounded_with_unicode_offsets() {
        let long = format!("{} 釉色 {}", "🪴".repeat(400), "界".repeat(400));
        let rows = (1..=10)
            .map(|n| match n {
                2 => candidate("2", &long, Role::Assistant, 2, None),
                4 => candidate("4", &long, Role::Assistant, 4, None),
                6 => candidate("6", &long, Role::Assistant, 6, None),
                8 => candidate("8", &long, Role::Assistant, 8, None),
                10 => candidate("10", &long, Role::Assistant, 10, None),
                1 => candidate("1", &long, Role::Assistant, 1, Some(2)),
                3 => candidate("3", &long, Role::Assistant, 3, Some(4)),
                5 => candidate("5", &long, Role::Assistant, 5, Some(6)),
                7 => candidate("7", &long, Role::Assistant, 7, Some(8)),
                _ => candidate("9", &long, Role::Assistant, 9, Some(10)),
            })
            .collect::<Vec<_>>();
        let result = literal_history(
            SESSION,
            Request {
                current: expect("current", Role::User, "釉色在哪"),
                keyword: "釉色",
                candidates: &rows,
                ascending: true,
                window: Default::default(),
                enabled: true,
            },
            |_, key| {
                let (body, order) = key
                    .message_id
                    .parse::<u64>()
                    .ok()
                    .map_or(("釉色在哪", 20), |n| (long.as_str(), n));
                Ok(fixture(
                    key.message_id,
                    body,
                    key.role,
                    order,
                    SESSION.conversation,
                ))
            },
            |s, _| Ok(PolicySpans::whole_body(&s.body)),
        )
        .unwrap();
        assert!(
            result.output_truncated
                && !result.groups.is_empty()
                && result.groups.len() <= MAX_GROUPS
        );
        assert!(stringify(&result.to_wire()).len() <= MAX_OUTPUT_BYTES);
        for g in &result.groups {
            let q = &g.matched;
            assert!(q.text.contains("釉色") && q.truncated && q.end - q.start <= MAX_QUOTE_CHARS);
            assert_eq!(
                q.text,
                long.chars()
                    .skip(q.start)
                    .take(q.end - q.start)
                    .collect::<String>()
            );
        }
    }
}
