use crate::json::{Value, parse, stringify};
use crate::model::post_json;
use std::net::SocketAddrV4;
use std::time::{Duration, Instant};

const MAX_INPUTS: usize = 33; // Query plus 32 caller-selected in-scope candidates.
const MAX_INPUT_BYTES: usize = 2048;
const MAX_DIMENSIONS: usize = 8192;

#[derive(Clone, Copy)]
pub struct Provider<'a> {
    pub addr: SocketAddrV4,
    pub model: &'a str,
    pub timeout: Duration,
}

#[derive(Debug, PartialEq)]
pub struct Recall<K> {
    pub keys: Vec<K>,
    pub mode: RecallMode,
}

pub(crate) struct RawRecall {
    pub keys: Vec<(u64, f32)>,
    pub mode: RecallMode,
}
#[derive(Debug, PartialEq, Eq)]
pub enum RecallMode {
    Semantic,
    Partial,
    LexicalOnly(&'static str),
}

/// Call a configured local embedding service. Reorder responses by index.
pub fn embed(
    addr: SocketAddrV4,
    model: &str,
    inputs: &[&str],
    timeout: Duration,
) -> Result<Vec<Vec<f64>>, String> {
    if model.trim().is_empty()
        || model.len() > 256
        || inputs.is_empty()
        || inputs.len() > MAX_INPUTS
        || inputs
            .iter()
            .any(|s| s.trim().is_empty() || s.len() > MAX_INPUT_BYTES)
    {
        return Err("invalid embedding request size".into());
    }
    let request = Value::Object(
        [
            (
                "input".into(),
                Value::Array(inputs.iter().map(|s| Value::String((*s).into())).collect()),
            ),
            ("model".into(), Value::String(model.into())),
            ("encoding_format".into(), Value::String("float".into())),
        ]
        .into_iter()
        .collect(),
    );
    let response = post_json(addr, "/v1/embeddings", &stringify(&request), timeout)?;
    let data = parse(std::str::from_utf8(&response).map_err(|_| "invalid embedding encoding")?)
        .map_err(|_| "invalid embedding JSON")?;
    let rows = data
        .get("data")
        .and_then(Value::as_array)
        .filter(|rows| rows.len() == inputs.len())
        .ok_or("invalid embedding count")?;
    let mut vectors = vec![None; inputs.len()];
    let mut dimensions = None;
    for row in rows {
        let index = match row.get("index") {
            Some(Value::Number(n)) => n.parse::<usize>().ok(),
            _ => None,
        }
        .filter(|&index| index < vectors.len())
        .ok_or("invalid embedding index")?;
        if vectors[index].is_some() {
            return Err("duplicate embedding index".into());
        }
        let values = row
            .get("embedding")
            .and_then(Value::as_array)
            .filter(|v| {
                !v.is_empty()
                    && v.len() <= MAX_DIMENSIONS
                    && dimensions.is_none_or(|d| d == v.len())
            })
            .ok_or("invalid embedding dimensions")?;
        dimensions = Some(values.len());
        let vector: Vec<f64> = values
            .iter()
            .map(|value| match value {
                Value::Number(n) => n
                    .parse::<f64>()
                    .ok()
                    .filter(|x| x.is_finite())
                    .ok_or("invalid embedding number"),
                _ => Err("invalid embedding number"),
            })
            .collect::<Result<_, _>>()?;
        if norm(&vector).is_none() {
            return Err("invalid embedding vector".into());
        }
        vectors[index] = Some(vector);
    }
    vectors
        .into_iter()
        .map(|v| v.ok_or_else(|| "missing embedding index".into()))
        .collect()
}

fn norm(vector: &[f64]) -> Option<f64> {
    if vector.len() > MAX_DIMENSIONS || vector.iter().any(|x| !x.is_finite()) {
        return None;
    }
    // hypot avoids squaring values that may overflow or underflow.
    let value = vector.iter().fold(0.0_f64, |n, x| n.hypot(*x));
    (value.is_finite() && value > 0.0).then_some(value)
}

/// Score real vectors by cosine similarity. Invalid dimensions and vectors are skipped.
/// Tied scores retain the caller's ordering.
#[cfg(test)]
pub fn rank<K: Clone>(query: &[f64], records: &[(K, Vec<f64>)], top_k: usize) -> Vec<(K, f64)> {
    if top_k == 0 {
        return vec![];
    }
    let Some(qnorm) = norm(query) else {
        return vec![];
    };
    let mut results: Vec<_> = records
        .iter()
        .filter(|(_, embedding)| embedding.len() == query.len())
        .filter_map(|(key, embedding)| {
            let enorm = norm(embedding)?;
            let score = query
                .iter()
                .zip(embedding)
                .map(|(a, b)| (a / qnorm) * (b / enorm))
                .sum::<f64>();
            Some((key, score.clamp(-1.0, 1.0)))
        })
        .collect();
    results.sort_by(|a, b| b.1.total_cmp(&a.1));
    results
        .into_iter()
        .take(top_k)
        .map(|(key, score)| (key.clone(), score))
        .collect()
}

/// Optional semantic recall; lexical ranks remain available if the service is not configured
/// or fails. Supply only authorized, bounded candidate text; this module does not set scope.
#[cfg(test)]
pub fn recall<K: Clone>(
    query: &str,
    candidates: &[(K, &str)],
    lexical: &[K],
    top_k: usize,
    provider: Option<Provider<'_>>,
) -> Recall<K> {
    let fallback = |reason| Recall {
        keys: lexical.iter().take(top_k).cloned().collect(),
        mode: RecallMode::LexicalOnly(reason),
    };
    let Some(provider) = provider else {
        return fallback("embedding provider not configured");
    };
    if top_k == 0 || candidates.is_empty() {
        return fallback("no semantic candidates");
    }
    let candidates = &candidates[..candidates.len().min(MAX_INPUTS - 1)];
    let inputs: Vec<&str> = std::iter::once(query)
        .chain(candidates.iter().map(|(_, s)| *s))
        .collect();
    let Ok(vectors) = embed(provider.addr, provider.model, &inputs, provider.timeout) else {
        return fallback("embedding request failed");
    };
    let mut vectors = vectors.into_iter();
    let Some(query_vector) = vectors.next() else {
        return fallback("no query embedding");
    };
    let records: Vec<_> = candidates
        .iter()
        .map(|(k, _)| k.clone())
        .zip(vectors)
        .collect();
    Recall {
        keys: rank(&query_vector, &records, top_k)
            .into_iter()
            .map(|(k, _)| k)
            .collect(),
        mode: RecallMode::Semantic,
    }
}

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Mutex;

#[path = "vector_cache.rs"]
mod cache;
#[path = "pages.rs"]
mod pages;
use std::sync::Arc;
const INDEX_BATCH: usize = 12;
pub(crate) const RAW_BUDGET: usize = 4096;
// Keep the existing small batch: quantized providers may change
// near-threshold similarities with batch composition.
const WARM_BATCH: usize = 16;
// Alternate whole adjacent blocks from the two ends. Keeping unrelated
// eras out of the same padded batch also limits quantization drift.
// The tail can be short. Each position is visited exactly once.
fn backfill_slot(i: usize, n: usize) -> usize {
    debug_assert!(i < n);
    let block = i / WARM_BATCH;
    let offset = (block / 2) * WARM_BATCH + i % WARM_BATCH;
    if block.is_multiple_of(2) {
        n - 1 - offset
    } else {
        offset
    }
}
// Padded sequences dominate work. A single long original travels alone.
// No record is dropped. The next tick resumes at the missing key.
fn cap_batch(missing: &mut Vec<u64>, query: &str, bytes: impl Fn(u64) -> usize) {
    let warm = query.is_empty();
    let budget = if warm { 2304 } else { 1600 };
    let mut width = query.len();
    let query_rows = usize::from(!warm);
    let mut keep = missing.len();
    for (index, &id) in missing.iter().enumerate() {
        width = width.max(bytes(id));
        let padded = (query_rows + index + 1) * width;
        if padded > budget && (index > 0 || (!warm && width > 800)) {
            keep = index;
            break;
        }
    }
    missing.truncate(keep);
}
const MAX_INDEX_KEYS: usize = 16;
const MIN_SCORE: f64 = 0.30;
#[derive(Debug, PartialEq, Eq, Hash)]
struct IndexKey {
    addr: SocketAddrV4,
    model: String,
    scope: String,
}
#[derive(Default)]
struct ScopeIndex {
    opened: bool,
    revision: Option<Revision>,
    waiting: std::collections::VecDeque<(u64, String, u64)>,
    total: usize,
    initial: usize,
    hits: usize,
    generated: usize,
    load_us: u128,
    busy: bool,
    retry_after: Option<Instant>,
    failures: u8,
    smaller_batches: u8,
    rows: HashMap<u64, pages::Entry>,
    pages: pages::Pages,
}
#[derive(Default)]
pub struct SemanticIndex {
    readers: Mutex<HashMap<String, std::collections::VecDeque<u64>>>,
    reader_changed: std::sync::Condvar,
    next_reader: std::sync::atomic::AtomicU64,
    cache: cache::Control,
    warm_lane: Mutex<()>,
    inner: Mutex<HashMap<IndexKey, Arc<Mutex<ScopeIndex>>>>,
}

/// Serialize only adapter reads of the same scope, outside the store lock.
/// This guard contains no query or memory text. A stalled embedder must
/// never accumulate a backlog or hold up a different scope.
pub(crate) struct ReadTurn<'a> {
    index: &'a SemanticIndex,
    key: &'a str,
    id: u64,
}
impl Drop for ReadTurn<'_> {
    fn drop(&mut self) {
        if let Ok(mut map) = self.index.readers.lock() {
            if let Some(line) = map.get_mut(self.key) {
                line.retain(|&id| id != self.id);
                if line.is_empty() {
                    map.remove(self.key);
                }
            }
            self.index.reader_changed.notify_all();
        }
    }
}
impl SemanticIndex {
    pub(crate) fn read_turn<'a>(&'a self, key: &'a str, budget: Duration) -> Option<ReadTurn<'a>> {
        let mut map = self.readers.lock().ok()?;
        let line = map.entry(key.to_string()).or_default();
        if line.len() >= 4 {
            return None;
        }
        let id = self
            .next_reader
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        line.push_back(id);
        let turn = ReadTurn {
            index: self,
            key,
            id,
        };
        let first = line.len() == 1;
        if first {
            drop(map);
            return Some(turn);
        }
        let waiting = self.reader_changed.wait_timeout_while(map, budget, |m| {
            m.get(key).and_then(|q| q.front()) != Some(&id)
        });
        let ready = waiting.is_ok_and(|(m, result)| {
            !result.timed_out() && m.get(key).and_then(|q| q.front()) == Some(&id)
        });
        ready.then_some(turn)
    }
}
#[cfg(test)]
mod reader_checks {
    use super::*;
    #[test]
    fn timeout_does_not_starve_the_next_reader_or_block_another_scope() {
        let index = SemanticIndex::default();
        let head = index.read_turn("a", Duration::ZERO).unwrap();
        assert!(index.read_turn("b", Duration::ZERO).is_some());
        assert!(index.read_turn("a", Duration::from_millis(4)).is_none());
        assert_eq!(index.readers.lock().unwrap()["a"].len(), 1);
        std::thread::scope(|scope| {
            let next = scope.spawn(|| index.read_turn("a", Duration::from_secs(2)).is_some());
            drop(head);
            assert!(next.join().unwrap());
        });
        assert!(index.readers.lock().unwrap().is_empty());
    }
    #[test]
    fn overload_falls_back_immediately_and_cleans_up() {
        let index = SemanticIndex::default();
        let head = index.read_turn("a", Duration::ZERO).unwrap();
        std::thread::scope(|scope| {
            let mut workers = Vec::new();
            for _ in 0..3 {
                workers
                    .push(scope.spawn(|| index.read_turn("a", Duration::from_secs(3)).is_some()));
            }
            let start = Instant::now();
            while index.readers.lock().unwrap()["a"].len() != 4 {
                assert!(start.elapsed() < Duration::from_secs(2));
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(index.read_turn("a", Duration::from_secs(1)).is_none());
            drop(head);
            for worker in workers {
                assert!(worker.join().unwrap());
            }
        });
        assert!(index.readers.lock().unwrap().is_empty());
    }
}

fn clip_input(text: &str) -> &str {
    let mut end = text.len().min(MAX_INPUT_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].trim()
}

fn fingerprint(input: &str) -> u64 {
    let mut state = DefaultHasher::new();
    input.hash(&mut state);
    state.finish()
}

fn unit(vector: Vec<f64>) -> Option<Vec<f32>> {
    let length = norm(&vector)?;
    Some(vector.into_iter().map(|x| (x / length) as f32).collect())
}

// A view is valid only while both append journals have exactly the same
// revisions. Updates to disclosure, withdrawals, or knowledge force a rebuild.
// Pure raw appends may extend a validated projection without resending history.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Revision {
    pub serial: usize,
    pub facts: usize,
    pub rows: usize,
    pub audience: u64,
}
impl Revision {
    // Match the exact published projection or a prefix whose only difference
    // is raw appends. A change to disclosure, audience or facts is never a prefix.
    fn allows_prefix(self, cached: Self) -> bool {
        self == cached
            || (cached.rows < self.rows
                && cached.facts == self.facts
                && cached.audience == self.audience
                && cached.serial.checked_add(self.rows - cached.rows) == Some(self.serial))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Supply {
    Full,
    Tail(Revision),
    Ready,
    Deferred,
}
/// The caller supplies both candidate sources for the same identity scope.
pub(crate) struct SearchView<'a> {
    pub(crate) scope: &'a str,
    pub(crate) query: &'a str,
    pub(crate) candidates: &'a [(u64, &'a str)],
    pub(crate) lexical: &'a [u64],
    pub(crate) top_k: usize,
}

#[cfg(test)]
impl<'a> SearchView<'a> {
    fn new(
        scope: &'a str,
        query: &'a str,
        candidates: &'a [(u64, &'a str)],
        lexical: &'a [u64],
        top_k: usize,
    ) -> Self {
        Self {
            scope,
            query,
            candidates,
            lexical,
            top_k,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Ticket {
    pub revision: Revision,
    pub supply: Supply,
}
impl Ticket {
    pub fn start(self) -> Option<usize> {
        match self.supply {
            Supply::Full => Some(0),
            Supply::Tail(old) => Some(old.rows),
            _ => None,
        }
    }
}
impl SemanticIndex {
    pub fn plan(
        &self,
        scope: &str,
        version: Revision,
        p: Provider<'_>,
        raw: bool,
        background: bool,
    ) -> Ticket {
        let mut t = Ticket {
            revision: version,
            supply: Supply::Deferred,
        };
        if !self.enabled() {
            return t;
        }
        let key = IndexKey {
            addr: p.addr,
            model: p.model.into(),
            scope: scope.into(),
        };
        let Ok(map) = self.inner.lock() else { return t };
        if let Some(cell) = map.get(&key) {
            let Ok(state) = cell.try_lock() else { return t };
            if state.busy {
                return t;
            }
            if let Some(old) = state.revision {
                if old == version {
                    t.supply = Supply::Ready;
                    return t;
                }
                if raw && version.allows_prefix(old) {
                    t.supply = Supply::Tail(old);
                    return t;
                }
            }
        }
        if background || version.rows < 16384 {
            t.supply = Supply::Full
        }
        t
    }
    pub(crate) fn search_view(
        &self,
        view: SearchView<'_>,
        provider: Provider<'_>,
        ticket: Ticket,
    ) -> Recall<u64> {
        self.search_core(view, provider, Some(ticket), |p, input| {
            embed(p.addr, p.model, input, p.timeout)
        })
    }
    /// Same request, cache and retry budget as search_view. Keep the raw
    /// cosine only for in-process ranking. Neither scores nor the expanded
    /// set are forwarded to a model or attached to an adapter response.
    pub(crate) fn raw_view(
        &self,
        scope: &str,
        q: &str,
        rows: &[(u64, &str)],
        p: Provider<'_>,
        t: Ticket,
    ) -> RawRecall {
        let mut keys = Vec::new();
        let result = self.scored_search(
            SearchView {
                scope,
                query: q,
                candidates: rows,
                lexical: &[],
                top_k: if q.chars().any(|ch| ch.is_ascii_digit()) {
                    192
                } else {
                    RAW_BUDGET
                },
            },
            p,
            Some(t),
            |p, input| embed(p.addr, p.model, input, p.timeout),
            |ranked| keys.extend(ranked.iter().map(|&(id, v)| (id, v as f32))),
        );
        RawRecall {
            keys,
            mode: result.mode,
        }
    }
    pub fn warm_view(
        &self,
        scope: &str,
        rows: &[(u64, &str)],
        p: Provider<'_>,
        t: Ticket,
    ) -> Duration {
        if t.supply == Supply::Deferred {
            return Duration::from_millis(120);
        }
        let Ok(_slot) = self.warm_lane.try_lock() else {
            return Duration::from_millis(85);
        };
        let run = self.cache.current();
        if !run.current() {
            return Duration::from_millis(500);
        }
        if run.pending() && (rows.is_empty() || !run.calibrate(p)) {
            return Duration::from_secs(2);
        }
        match self
            .search_view(
                SearchView {
                    scope,
                    query: "",
                    candidates: rows,
                    lexical: &[],
                    top_k: 1,
                },
                p,
                t,
            )
            .mode
        {
            RecallMode::LexicalOnly(
                "embedding request failed" | "embedding provider backing off",
            ) => Duration::from_secs(20),
            RecallMode::LexicalOnly(
                "semantic index warming" | "semantic index already processing a request",
            ) => Duration::from_millis(60),
            _ => Duration::from_secs(2),
        }
    }
}

impl SemanticIndex {
    /// The caller must supply the complete, current, authorized **normal-disclosure**
    /// corpus for the exact identity scope. Pass no that-turn-only disclosure exception
    /// here. Stable IDs and text fingerprints invalidate revised records. Vectors
    /// use a bounded hot segment and process-owned pages, rebuilt in batches on restart.
    #[cfg(test)]
    pub fn recall(
        &self,
        scope: &str,
        query: &str,
        candidates: &[(u64, &str)],
        lexical: &[u64],
        top_k: usize,
        provider: Provider<'_>,
    ) -> Recall<u64> {
        self.recall_using(
            SearchView::new(scope, query, candidates, lexical, top_k),
            provider,
            |p, input| embed(p.addr, p.model, input, p.timeout),
        )
    }

    /// Index one bounded batch without inventing an interactive query. Idle ticks
    /// do not contact the provider if every eligible revision is already cached.
    #[cfg(test)]
    pub fn warm(
        &self,
        scope: &str,
        candidates: &[(u64, &str)],
        provider: Provider<'_>,
    ) -> Duration {
        // Both warmers share one nonblocking slot. Foreground queries do not wait on it.
        let Ok(_slot) = self.warm_lane.try_lock() else {
            return Duration::from_millis(85);
        };
        let run = self.cache.current();
        if !run.current() {
            return Duration::from_millis(500);
        }
        if run.pending() {
            if candidates.is_empty() {
                return Duration::from_secs(2);
            }
            if !run.calibrate(provider) {
                return Duration::from_secs(20);
            }
        }
        let status = self
            .recall_using(
                SearchView::new(scope, "", candidates, &[], 1),
                provider,
                |p, input| embed(p.addr, p.model, input, p.timeout),
            )
            .mode;
        match status {
            RecallMode::LexicalOnly(
                "semantic index warming" | "semantic index already processing a request",
            ) => Duration::from_millis(50),
            RecallMode::LexicalOnly(
                "embedding request failed" | "embedding provider backing off",
            ) => Duration::from_secs(20),
            _ => Duration::from_secs(15),
        }
    }
    #[cfg(test)]
    fn recall_using(
        &self,
        view: SearchView<'_>,
        provider: Provider<'_>,
        call: impl FnOnce(Provider<'_>, &[&str]) -> Result<Vec<Vec<f64>>, String>,
    ) -> Recall<u64> {
        self.search_core(view, provider, None, call)
    }
    fn search_core(
        &self,
        view: SearchView<'_>,
        provider: Provider<'_>,
        ticket: Option<Ticket>,
        call: impl FnOnce(Provider<'_>, &[&str]) -> Result<Vec<Vec<f64>>, String>,
    ) -> Recall<u64> {
        self.scored_search(view, provider, ticket, call, |_| {})
    }
    fn scored_search(
        &self,
        view: SearchView<'_>,
        provider: Provider<'_>,
        ticket: Option<Ticket>,
        call: impl FnOnce(Provider<'_>, &[&str]) -> Result<Vec<Vec<f64>>, String>,
        observe: impl FnOnce(&[(u64, f64)]),
    ) -> Recall<u64> {
        let SearchView {
            scope,
            query,
            candidates,
            lexical,
            top_k,
        } = view;
        let fallback = |reason| Recall {
            keys: lexical.iter().take(top_k).copied().collect(),
            mode: RecallMode::LexicalOnly(reason),
        };
        if !provider.addr.ip().is_loopback() || scope.is_empty() || scope.len() > 128 {
            return fallback("embedding provider or scope invalid");
        }
        if top_k == 0 {
            return fallback("no semantic candidates");
        }
        let warming = query.is_empty();
        let run = self.cache.current();
        if !run.current() {
            return fallback("keyword mode");
        }
        if run.pending() {
            return fallback("semantic index warming");
        }
        let namespace = scope;
        let key = IndexKey {
            addr: provider.addr,
            model: provider.model.to_owned(),
            scope: scope.to_owned(),
        };
        let handle = {
            let Ok(mut state) = self.inner.lock() else {
                return fallback("embedding index unavailable");
            };
            if !run.current() {
                return fallback("index settings changed");
            }
            if !state.contains_key(&key) && state.len() >= MAX_INDEX_KEYS {
                return fallback("semantic index scope capacity exceeded");
            }
            Arc::clone(state.entry(key).or_default())
        };
        let (missing, allowed, total, read_only) = 'plan: {
            let Ok(mut lock) = handle.try_lock() else {
                return fallback("semantic index already processing a request");
            };
            let scope = &mut *lock;
            // Loading the tail must not hide completed pages. Neither the
            // raw corpus nor the append queue is touched by this reader.
            if !warming
                && (namespace.ends_with(":raw") || namespace.ends_with(":qq-originals"))
                && let Some(t) = ticket
                && (scope.busy
                    || t.supply == Supply::Deferred
                    || matches!(t.supply,Supply::Tail(prev) if scope.revision!=Some(prev)))
                && let Some(rev) = scope.revision
                && t.revision.allows_prefix(rev)
                && !scope.rows.is_empty()
                && !scope.retry_after.is_some_and(|d| d > Instant::now())
            {
                break 'plan (Vec::new(), HashMap::new(), scope.total, Some(t.revision));
            }
            if scope.busy {
                return fallback("semantic index already processing a request");
            }
            let refreshing = ticket.map_or(Supply::Full, |t| t.supply);
            let ver = ticket.map(|t| t.revision);
            let batch = if warming { WARM_BATCH } else { INDEX_BATCH };
            let limit = (batch >> scope.smaller_batches.min(4)).max(1);
            match refreshing {
                Supply::Deferred => return fallback("semantic index warming"),
                Supply::Ready if scope.revision != ver => {
                    return fallback("semantic index warming");
                }
                Supply::Ready => {}
                Supply::Tail(old) => {
                    if scope.revision != Some(old) {
                        return fallback("semantic index warming");
                    }
                    let Some(v) = ver else {
                        return fallback("invalid semantic corpus");
                    };
                    if candidates.len() > v.rows - old.rows
                        || candidates.iter().any(|(id, s)| {
                            *id < old.rows as u64
                                || *id >= v.rows as u64
                                || clip_input(s).is_empty()
                        })
                    {
                        return fallback("invalid semantic corpus");
                    }
                    let mut unique = HashSet::new();
                    if !candidates.iter().all(|(id, _)| unique.insert(*id)) {
                        return fallback("invalid semantic corpus");
                    }
                    for (id, s) in candidates {
                        let snippet = clip_input(s);
                        scope
                            .waiting
                            .push_back((*id, snippet.to_owned(), fingerprint(snippet)));
                    }
                    scope.total += candidates.len();
                    scope.revision = ver;
                }
                Supply::Full => {
                    if let (Some(new), Some(old)) = (ver, scope.revision)
                        && (new.serial < old.serial || new.facts < old.facts)
                    {
                        return fallback("semantic index warming");
                    }
                    let allowed = candidates
                        .iter()
                        .map(|(id, text)| {
                            let s = clip_input(text);
                            (*id, (s, fingerprint(s)))
                        })
                        .collect::<HashMap<_, _>>();
                    if allowed.len() != candidates.len()
                        || allowed.values().any(|(s, _)| s.is_empty())
                    {
                        return fallback("invalid semantic corpus");
                    }
                    self.cache.open_scope(&run, namespace, &allowed, scope);
                    scope.waiting.clear();
                    scope.revision = ver;
                    if scope.rows.len() < allowed.len() {
                        for i in 0..candidates.len() {
                            let slot = if ver.is_some() {
                                backfill_slot(i, candidates.len())
                            } else if warming && candidates.len() > limit {
                                if i % 2 == 0 {
                                    i / 2
                                } else {
                                    candidates.len() - 1 - i / 2
                                }
                            } else {
                                i
                            };
                            let id = candidates[slot].0;
                            if !scope.rows.contains_key(&id) {
                                let (s, fp) = allowed[&id];
                                scope.waiting.push_back((id, s.to_owned(), fp));
                                if ver.is_none() && scope.waiting.len() == limit {
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            // Per-revision corpora have a background owner. Query text must
            // not change stored document vectors. Readers use the already
            // indexed subset or lexical fallback while the next batch runs.
            if !warming && ver.is_some() && !scope.waiting.is_empty() && scope.rows.is_empty() {
                return fallback("semantic index warming");
            }
            if scope.total == 0 {
                return fallback("no semantic candidates");
            }
            let limit = if !warming && ver.is_some() { 0 } else { limit };
            let mut missing = scope
                .waiting
                .iter()
                .take(limit)
                .map(|(id, _, _)| *id)
                .collect::<Vec<_>>();
            let small = scope
                .waiting
                .iter()
                .take(limit)
                .map(|(id, s, rev)| (*id, (s.to_owned(), *rev)))
                .collect::<HashMap<_, _>>();
            cap_batch(&mut missing, query, |id| small[&id].0.len());
            if warming && missing.is_empty() {
                return fallback("semantic index already warm");
            }
            if scope.retry_after.is_some_and(|d| d > Instant::now()) {
                return fallback("embedding provider backing off");
            }
            scope.busy = true;
            (missing, small, scope.total, None)
        };

        // At most one additional reader, with no queue and no retries.
        let access_key = format!("committed:{namespace}");
        let _turn = if read_only.is_some() {
            let Some(turn) = self.read_turn(&access_key, Duration::ZERO) else {
                return fallback("semantic index already processing a request");
            };
            Some(turn)
        } else {
            None
        };
        let input: Vec<_> = (!warming)
            .then_some(query)
            .into_iter()
            .chain(missing.iter().map(|id| allowed[id].0.as_str()))
            .collect();
        let result = call(provider, &input);
        let Ok(mut lock) = handle.lock() else {
            return fallback("embedding index unavailable");
        };
        let scope = &mut *lock;
        let (query_vector, partial) = if let Some(requested) = read_only {
            // Model I/O happened outside all store and index locks. The
            // writer may have committed or the projection may have changed.
            if !run.current() {
                return fallback("index settings changed");
            }
            let Some(actual) = scope.revision else {
                return fallback("semantic index warming");
            };
            if !requested.allows_prefix(actual) || scope.rows.is_empty() {
                return fallback("semantic index warming");
            }
            let Ok(mut encoded) = result else {
                return fallback("embedding request failed");
            };
            if encoded.len() != 1 {
                return fallback("embedding response count mismatch");
            }
            let Some(q) = encoded.pop().and_then(unit) else {
                return fallback("invalid embedding vector");
            };
            if q.is_empty()
                || q.len() > MAX_DIMENSIONS
                || q.len() != scope.pages.dimensions()
                || run.invalid_dimension(q.len())
            {
                return fallback("incompatible query vector");
            }
            (q, requested != actual || scope.total != scope.rows.len())
        } else {
            scope.busy = false;
            if !run.current() {
                return fallback("index settings changed");
            }
            let Ok(result) = result else {
                scope.failures = scope.failures.saturating_add(1);
                scope.smaller_batches = scope.smaller_batches.saturating_add(1);
                let seconds = 10 << scope.failures.min(5);
                scope.retry_after = Some(Instant::now() + Duration::from_secs(seconds));
                return fallback("embedding request failed");
            };
            scope.retry_after = None;
            scope.failures = 0;
            if result.len() != input.len() {
                return fallback("embedding response count mismatch");
            }
            let mut vectors = result.into_iter().map(unit).collect::<Option<Vec<_>>>();
            let Some(vectors) = vectors.as_mut() else {
                return fallback("invalid embedding vector");
            };
            let dimensions = vectors.first().map_or(0, Vec::len);
            let query_vector = if warming {
                None
            } else {
                Some(vectors.remove(0))
            };
            if (scope.pages.dimensions() != 0 && scope.pages.dimensions() != dimensions)
                || run.invalid_dimension(dimensions)
            {
                scope.rows.clear();
                scope.revision = None;
                scope.waiting.clear();
                scope.pages = pages::Pages::default();
                run.bad();
                return fallback("embedding dimensions changed, index rebuilding");
            }
            if dimensions == 0
                || dimensions > MAX_DIMENSIONS
                || vectors.iter().any(|v| v.len() != dimensions)
            {
                return fallback("invalid candidate embedding dimensions");
            }
            let batch = missing
                .iter()
                .zip(vectors.iter())
                .map(|(&id, v)| (id, allowed[&id].1, v.as_slice()))
                .collect::<Vec<_>>();
            self.cache.append(&run, namespace, &batch);
            if !run.current() {
                return fallback("index settings changed");
            }
            scope.generated += batch.len();
            for (id, v) in missing.iter().zip(vectors.drain(..)) {
                match scope.pages.insert(*id, allowed[id].1, &v) {
                    Ok(entry) => {
                        scope.waiting.pop_front();
                        scope.rows.insert(*id, entry);
                    }
                    Err(_) => {
                        scope.retry_after = Some(Instant::now() + Duration::from_secs(20));
                        return fallback("index scratch storage unavailable");
                    }
                }
            }
            if scope.pages.finish().is_err() {
                scope.pages = pages::Pages::default();
                scope.rows.clear();
                scope.waiting.clear();
                scope.revision = None;
                scope.retry_after = Some(Instant::now() + Duration::from_secs(20));
                return fallback("index scratch storage unavailable");
            }
            let Some(query_vector) = query_vector else {
                return fallback(if total == scope.rows.len() {
                    "index maintenance"
                } else {
                    "semantic index warming"
                });
            };
            (query_vector, total != scope.rows.len())
        };
        let floor = if provider.model.eq_ignore_ascii_case("bge-m3") {
            if namespace.ends_with(":raw") {
                0.50
            } else {
                0.56
            }
        } else {
            MIN_SCORE
        };
        let Ok(semantic) = scope.pages.rank(&query_vector, floor, top_k) else {
            if read_only.is_some() {
                return fallback("index scratch storage unavailable");
            }
            scope.rows.clear();
            scope.revision = None;
            scope.waiting.clear();
            scope.pages = pages::Pages::default();
            return fallback("index scratch storage unavailable");
        };
        drop(lock);
        if !run.current() {
            return fallback("index settings changed");
        }
        if semantic.is_empty() {
            return fallback(if partial {
                "semantic index warming"
            } else {
                "no relevant semantic candidates"
            });
        }
        // The optional wider band costs at most five additional text checks
        // per query regardless of collection size. It never enters fact ranking.
        let mut semantic = semantic;
        if namespace.ends_with(":raw") && provider.model.eq_ignore_ascii_case("bge-m3") {
            let keep = semantic
                .partition_point(|(_, v)| *v >= 0.56)
                .max(5)
                .min(semantic.len());
            semantic.truncate(keep);
        }
        observe(&semantic);
        // Alternate the strongest semantic and lexical results. Allowing lexical
        // to fill all slots first hides paraphrase results even on a complete index.
        let mut keys = Vec::with_capacity(top_k.min(total));
        let mut seen = HashSet::new();
        let mut semantic = semantic.into_iter().map(|(id, _)| id).fuse();
        let mut lexical = lexical.iter().copied().fuse();
        while keys.len() < top_k {
            let pair = [semantic.next(), lexical.next()];
            if pair == [None, None] {
                break;
            }
            for id in pair.into_iter().flatten() {
                if seen.insert(id) {
                    keys.push(id);
                    if keys.len() == top_k {
                        break;
                    }
                }
            }
        }
        Recall {
            keys,
            mode: if partial {
                RecallMode::Partial
            } else {
                RecallMode::Semantic
            },
        }
    }
}

#[cfg(test)]
fn local_bge_port() -> u16 {
    std::env::var("TEST_LOCAL_BGE_PORT")
        .expect("set TEST_LOCAL_BGE_PORT to a local BGE service port")
        .parse::<u16>()
        .ok()
        .filter(|p| *p > 0)
        .expect("invalid TEST_LOCAL_BGE_PORT")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{Ipv4Addr, SocketAddr, TcpListener};
    use std::thread;

    #[test]
    #[ignore = "needs the local BGE endpoint"]
    fn installed_bge_qq_original_recall() {
        let p = Provider {
            addr: SocketAddrV4::new(Ipv4Addr::LOCALHOST, local_bge_port()),
            model: "bge-m3",
            timeout: Duration::from_secs(12),
        };
        let e = SemanticIndex::default();
        let rows = [
            (1, "下雨天记得带伞，雨伞放在玄关。"),
            (2, "家里的小猫已经吃过饭了。"),
        ];
        let a = e.recall(
            "private:owner:qq-originals",
            "我以前说下雨出门要拿什么？",
            &rows,
            &[],
            1,
            p,
        );
        assert_eq!(a.mode, RecallMode::Semantic);
        assert_eq!(a.keys, [1]);
        let b = e.recall(
            "private:owner:qq-originals",
            "家里的猫喂过了吗？",
            &rows,
            &[],
            1,
            p,
        );
        assert_eq!(b.keys, [2]);
    }
    #[test]
    fn cosine_ranks_and_skips_invalid_vectors() {
        let rows = [
            ("报价", vec![0.0, 1.0]),
            ("雨天带伞", vec![5.0, 0.0]),
            ("尺寸", vec![0.5, 1.0]),
            ("invalid", vec![1.0]),
            ("zero", vec![0.0, 0.0]),
        ];
        assert_eq!(
            rank(&[2.0, 0.0], &rows, 2)
                .iter()
                .map(|x| x.0)
                .collect::<Vec<_>>(),
            ["雨天带伞", "尺寸"]
        );
    }

    #[test]
    fn absent_or_rejected_provider_uses_lexical() {
        let candidates = [(1, "记得带伞")];
        let missing = recall("出门下雨怎么办", &candidates, &[1], 2, None);
        assert_eq!(
            missing,
            Recall {
                keys: vec![1],
                mode: RecallMode::LexicalOnly("embedding provider not configured")
            }
        );
        let provider = Provider {
            addr: SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 1), 80),
            model: "fake",
            timeout: Duration::from_secs(1),
        };
        let failed = recall("出门下雨怎么办", &candidates, &[1], 2, Some(provider));
        assert_eq!(
            failed,
            Recall {
                keys: vec![1],
                mode: RecallMode::LexicalOnly("embedding request failed")
            }
        );
    }

    #[test]
    fn local_provider_handles_shuffled_indices_and_chinese_recall() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let SocketAddr::V4(addr) = listener.local_addr().unwrap() else {
            unreachable!()
        };
        let worker = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line, "POST /v1/embeddings HTTP/1.1\r\n");
            let mut length = None;
            loop {
                line.clear();
                assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
                if let Some(s) = line.strip_prefix("Content-Length: ") {
                    length = Some(s.trim().parse().unwrap());
                }
            }
            let mut body = vec![0; length.unwrap()];
            reader.read_exact(&mut body).unwrap();
            let text = std::str::from_utf8(&body).unwrap();
            assert!(text.contains("出门下雨怎么办"));
            let body = r#"{"data":[{"index":2,"embedding":[0,1]},{"index":0,"embedding":[1,0]},{"index":1,"embedding":[1,0]}]}"#;
            write!(
                reader.into_inner(),
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        });
        let result = recall(
            "出门下雨怎么办",
            &[(1, "记得带伞"), (2, "报价见表")],
            &[2],
            1,
            Some(Provider {
                addr,
                model: "fake",
                timeout: Duration::from_secs(2),
            }),
        );
        worker.join().unwrap();
        assert_eq!(
            result,
            Recall {
                keys: vec![1],
                mode: RecallMode::Semantic
            }
        );
    }

    #[test]
    fn complete_index_recovers_old_paraphrase_without_cross_scope_or_reembedding() {
        let engine = SemanticIndex::default();
        let provider = Provider {
            addr: SocketAddrV4::new(Ipv4Addr::LOCALHOST, 31111),
            model: "fake",
            timeout: Duration::from_secs(1),
        };
        let missing = [2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13];
        // The old entry has no common words with the query and would be out of
        // the old top-32 candidate window.
        let mut corpus: Vec<_> = (2..=90).map(|id| (id, "generic reminder")).collect();
        corpus.push((1, "umbrella by hall door"));
        let evaluate = |input: &[&str]| -> Result<_, String> {
            Ok(input
                .iter()
                .map(|t| {
                    if *t == "prepared for wet weather" || *t == "umbrella by hall door" {
                        vec![1., 0.]
                    } else {
                        vec![0., 1.]
                    }
                })
                .collect())
        };
        for i in 0..8 {
            let output = engine.recall_using(
                SearchView::new(
                    "private:owner",
                    "prepared for wet weather",
                    &corpus,
                    &missing,
                    12,
                ),
                provider,
                |_, input| {
                    assert!(input.len() > 1 && input.len() <= INDEX_BATCH + 1);
                    evaluate(input)
                },
            );
            if i < 7 {
                assert_eq!(
                    output.mode,
                    RecallMode::LexicalOnly("semantic index warming")
                );
            } else {
                assert_eq!(output.mode, RecallMode::Semantic);
                assert_eq!(output.keys.first(), Some(&1));
            }
        }
        let again = engine.recall_using(
            SearchView::new(
                "private:owner",
                "prepared for wet weather",
                &corpus,
                &missing,
                12,
            ),
            provider,
            |_, input| {
                assert_eq!(input, ["prepared for wet weather"]);
                evaluate(input)
            },
        );
        assert_eq!(again.keys.first(), Some(&1));
        let outsider = engine.recall_using(
            SearchView::new(
                "private:secondary",
                "prepared for wet weather",
                &[(1, "independent content")],
                &[],
                12,
            ),
            provider,
            |_, input| {
                assert_eq!(input, ["prepared for wet weather", "independent content"]);
                evaluate(input)
            },
        );
        assert!(outsider.keys.is_empty());
        assert_eq!(
            outsider.mode,
            RecallMode::LexicalOnly("no relevant semantic candidates")
        );
        // Removing a record cannot use its embedding in a later request.
        corpus.pop();
        let excluded = engine.recall_using(
            SearchView::new(
                "private:owner",
                "prepared for wet weather",
                &corpus,
                &missing,
                12,
            ),
            provider,
            |_, input| {
                assert_eq!(input, ["prepared for wet weather"]);
                evaluate(input)
            },
        );
        assert!(!excluded.keys.contains(&1));
        assert_eq!(
            excluded.mode,
            RecallMode::LexicalOnly("no relevant semantic candidates")
        );
        // Updating a stable ID's text cannot keep an old cached vector.
        corpus[0].1 = "umbrella by hall door";
        let revised = engine.recall_using(
            SearchView::new(
                "private:owner",
                "prepared for wet weather",
                &corpus,
                &missing,
                12,
            ),
            provider,
            |_, input| {
                assert_eq!(input, ["prepared for wet weather", "umbrella by hall door"]);
                evaluate(input)
            },
        );
        assert_eq!(revised.keys.first(), Some(&2));
    }

    #[test]
    fn stable_ticket_extend_revoke_and_reject_stale_generation() {
        let index = SemanticIndex::default();
        let p = Provider {
            addr: SocketAddrV4::new(Ipv4Addr::LOCALHOST, 31111),
            model: "fake",
            timeout: Duration::from_secs(1),
        };
        let s = "private:owner:raw";
        let first = Revision {
            serial: 1,
            facts: 5,
            rows: 1,
            audience: 77,
        };
        let initial = index.plan(s, first, p, true, true);
        assert_eq!(initial.supply, Supply::Full);
        index.search_core(
            SearchView::new(s, "", &[(0, "first")], &[], 1),
            p,
            Some(initial),
            |_, a| {
                assert_eq!(a, ["first"]);
                Ok(vec![vec![0., 1.]])
            },
        );
        let stable = index.plan(s, first, p, true, false);
        assert_eq!(stable.supply, Supply::Ready);
        let add = Revision {
            serial: 2,
            rows: 2,
            ..first
        };
        let append = index.plan(s, add, p, true, true);
        assert_eq!(append.start(), Some(1));
        index.search_core(
            SearchView::new(s, "", &[(1, "second")], &[], 1),
            p,
            Some(append),
            |_, a| {
                assert_eq!(a, ["second"]);
                Ok(vec![vec![1., 0.]])
            },
        );
        let changed = Revision {
            serial: 3,
            facts: 6,
            ..add
        };
        assert_eq!(
            index
                .plan(
                    s,
                    Revision {
                        audience: 78,
                        ..add
                    },
                    p,
                    true,
                    true
                )
                .supply,
            Supply::Full
        );
        let revoke = index.plan(s, changed, p, true, true);
        assert_eq!(revoke.supply, Supply::Full);
        index.search_core(
            SearchView::new(s, "", &[(0, "first")], &[], 1),
            p,
            Some(revoke),
            |_, _| panic!("no new documents"),
        );
        for t in [stable, append, initial] {
            let stale = index.search_core(
                SearchView::new(s, "second", &[], &[], 3),
                p,
                Some(t),
                |_, _| panic!("stale provider call"),
            );
            assert!(stale.keys.is_empty());
        }
        let t = index.plan(s, changed, p, true, false);
        let current = index.search_core(
            SearchView::new(s, "second", &[], &[], 3),
            p,
            Some(t),
            |_, a| {
                assert_eq!(a, ["second"]);
                Ok(vec![vec![1., 0.]])
            },
        );
        assert!(!current.keys.contains(&1));
        assert_eq!(
            index
                .plan(
                    "unloaded",
                    Revision {
                        rows: 1_000_000,
                        ..first
                    },
                    p,
                    true,
                    false
                )
                .supply,
            Supply::Deferred
        );
    }

    #[test]
    fn warmer_sends_only_candidates_and_is_quiet_after_all_are_indexed() {
        let index = SemanticIndex::default();
        let provider = Provider {
            addr: SocketAddrV4::new(Ipv4Addr::LOCALHOST, 31111),
            model: "fake",
            timeout: Duration::from_secs(1),
        };
        let corpus = [(1, "screw diameter"), (2, "bright desk corner")];
        let mut warm_batches = 0;
        let first = index.recall_using(
            SearchView::new("private:owner", "", &corpus, &[], 1),
            provider,
            |_, input| {
                warm_batches += 1;
                assert_eq!(input, ["screw diameter", "bright desk corner"]);
                Ok(vec![vec![0., 1.], vec![1., 0.]])
            },
        );
        assert_eq!(first.mode, RecallMode::LexicalOnly("index maintenance"));
        let idle = index.recall_using(
            SearchView::new("private:owner", "", &corpus, &[], 1),
            provider,
            |_, _| {
                panic!("stable full index must not call provider on idle tick");
            },
        );
        assert_eq!(
            idle.mode,
            RecallMode::LexicalOnly("semantic index already warm")
        );
        let next = index.recall_using(
            SearchView::new("private:owner", "sunlit workspace", &corpus, &[1], 1),
            provider,
            |_, input| {
                assert_eq!(input, ["sunlit workspace"]);
                Ok(vec![vec![1., 0.]])
            },
        );
        assert_eq!(
            next,
            Recall {
                keys: vec![2],
                mode: RecallMode::Semantic
            }
        );
        assert_eq!(warm_batches, 1);
    }

    #[test]
    fn failed_provider_uses_lexical_and_idle_retries_back_off() {
        let index = SemanticIndex::default();
        let provider = Provider {
            addr: SocketAddrV4::new(Ipv4Addr::LOCALHOST, 31111),
            model: "fake",
            timeout: Duration::from_secs(1),
        };
        let corpus = [(9, "window")];
        let failed = index.recall_using(
            SearchView::new("private:owner", "door", &corpus, &[9], 1),
            provider,
            |_, _| Err("fixture".into()),
        );
        assert_eq!(failed.keys, [9]);
        assert_eq!(
            failed.mode,
            RecallMode::LexicalOnly("embedding request failed")
        );
        let paused = index.recall_using(
            SearchView::new("private:owner", "", &corpus, &[], 1),
            provider,
            |_, _| panic!("must back off"),
        );
        assert_eq!(
            paused.mode,
            RecallMode::LexicalOnly("embedding provider backing off")
        );
    }
}

#[cfg(test)]
mod growth {
    use super::*;
    fn provider() -> Provider<'static> {
        Provider {
            addr: SocketAddrV4::new(std::net::Ipv4Addr::LOCALHOST, 29999),
            model: "bge-m3",
            timeout: Duration::from_secs(1),
        }
    }
    fn synthetic(input: &[&str]) -> Result<Vec<Vec<f64>>, String> {
        assert!(input.len() <= MAX_INPUTS);
        Ok(input
            .iter()
            .map(|s| {
                let mut row = vec![0.; 1024];
                row[if matches!(*s, "earliest" | "question") {
                    0
                } else {
                    1
                }] = 1.;
                row
            })
            .collect())
    }
    #[test]
    fn page_growth_removal_revision_and_cold_search() {
        let engine = SemanticIndex::default();
        let mut corpus: Vec<_> = (1..=5021).rev().map(|id| (id, "normal")).collect();
        corpus.last_mut().unwrap().1 = "earliest";
        let call = |s: &str, rows: &[(u64, &str)]| {
            engine.recall_using(
                SearchView::new("archive", s, rows, &[], 2),
                provider(),
                |_, x| synthetic(x),
            )
        };
        call("", &corpus);
        let partial = call("question", &corpus);
        assert_eq!(partial.mode, RecallMode::Partial);
        assert_eq!(partial.keys, [1]);
        while call("", &corpus).mode == RecallMode::LexicalOnly("semantic index warming") {}
        assert!(
            engine
                .inner
                .lock()
                .unwrap()
                .values()
                .next()
                .unwrap()
                .lock()
                .unwrap()
                .pages
                .spilled()
        );
        // Invalidate one early slot, then exercise a real spill slot.
        for pos in [0, 2600, 5020] {
            corpus[pos].1 = "normal";
            call("", &corpus);
        }
        assert!(call("question", &corpus).keys.is_empty());
        corpus[2600].1 = "earliest";
        let result = call("question", &corpus);
        assert_eq!(result.mode, RecallMode::Semantic);
        assert_eq!(result.keys, [corpus[2600].0]);
        corpus.remove(2600);
        assert!(call("question", &corpus).keys.is_empty());
        call("", &[]);
        let map = engine.inner.lock().unwrap();
        assert!(map.values().next().unwrap().lock().unwrap().rows.is_empty());
    }
    #[test]
    fn busy_provider_does_not_block_across_scopes_or_queue_requests() {
        let engine = SemanticIndex::default();
        let (tx, rx) = std::sync::mpsc::channel();
        let (wake, wait) = std::sync::mpsc::channel();
        let rows = [(1, "earliest")];
        std::thread::scope(|pool| {
            let shared = &engine;
            let writer = pool.spawn(move || {
                shared.recall_using(
                    SearchView::new("a", "", &rows, &[], 1),
                    provider(),
                    |_, x| {
                        tx.send(()).unwrap();
                        wait.recv_timeout(Duration::from_secs(6)).unwrap();
                        synthetic(x)
                    },
                )
            });
            rx.recv_timeout(Duration::from_secs(2)).unwrap();
            for _ in 0..2000 {
                let r = engine.recall_using(
                    SearchView::new("a", "question", &rows, &[7], 1),
                    provider(),
                    |_, _| panic!("duplicate model request"),
                );
                assert_eq!(r.keys, [7]);
            }
            assert_eq!(
                engine
                    .recall_using(
                        SearchView::new("b", "question", &rows, &[], 1),
                        provider(),
                        |_, x| synthetic(x)
                    )
                    .keys,
                [1]
            );
            wake.send(()).unwrap();
            writer.join().unwrap();
        });
    }
    #[test]
    #[ignore = "release stress, 24k by 1024"]
    fn stress_large_index() {
        let engine = SemanticIndex::default();
        let mut rows: Vec<_> = (1..=24_000).rev().map(|id| (id, "normal")).collect();
        let large = Instant::now();
        let mut batches = 0;
        loop {
            let r = engine.recall_using(
                SearchView::new("load", "", &rows, &[], 8),
                provider(),
                |_, x| {
                    batches += 1;
                    synthetic(x)
                },
            );
            if r.mode == RecallMode::LexicalOnly("index maintenance") {
                break;
            }
            assert_eq!(r.mode, RecallMode::LexicalOnly("semantic index warming"));
            assert!(batches < 2000);
        }
        let elapsed = large.elapsed().as_millis();
        rows[12000].1 = "earliest";
        let mut times = vec![];
        for i in 0..64 {
            let t = Instant::now();
            let result = engine.recall_using(
                SearchView::new("load", "question", &rows, &[2], 2),
                provider(),
                |_, x| {
                    assert_eq!(x.len(), if i == 0 { 2 } else { 1 });
                    synthetic(x)
                },
            );
            assert_eq!(result.mode, RecallMode::Semantic);
            assert_eq!(result.keys, [12000, 2]);
            times.push(t.elapsed().as_micros());
        }
        times.sort();
        println!(
            "stress rows=24000 dims=1024 batches={batches} build_ms={elapsed} p50_us={} p95_us={} max_us={}",
            times[32], times[60], times[63]
        );
    }
    #[test]
    #[ignore = "requires local BGE service"]
    fn real_large_recall() {
        let engine = SemanticIndex::default();
        let port = local_bge_port();
        let provider = Provider {
            addr: SocketAddrV4::new(std::net::Ipv4Addr::LOCALHOST, port),
            model: "bge-m3",
            timeout: Duration::from_secs(30),
        };
        for (scope, count) in [
            ("private:owner", 4201usize),
            ("private:owner:qq-originals", 1101usize),
        ] {
            let items: Vec<_> = (1..=count)
                .rev()
                .map(|id| {
                    (
                        id as u64,
                        if id == 1 {
                            "下雨天记得带伞，雨伞放在玄关。".to_string()
                        } else {
                            format!("水果编号{id}")
                        },
                    )
                })
                .collect();
            let corpus = items
                .iter()
                .map(|(id, s)| (*id, s.as_str()))
                .collect::<Vec<_>>();
            let start = Instant::now();
            for i in 0..=count {
                let r = engine.recall_using(
                    SearchView::new(scope, "", &corpus, &[], 1),
                    provider,
                    |p, x| embed(p.addr, p.model, x, p.timeout),
                );
                if r.mode == RecallMode::LexicalOnly("index maintenance") {
                    break;
                }
                assert!(i < count);
                assert_eq!(r.mode, RecallMode::LexicalOnly("semantic index warming"));
            }
            let r = engine.recall(scope, "雨具收在哪里", &corpus, &[], 1, provider);
            assert_eq!(r.mode, RecallMode::Semantic);
            assert_eq!(r.keys, [1]);
            println!(
                "real-bge n={count} earliest=1 elapsed_ms={}",
                start.elapsed().as_millis()
            );
        }
    }
}

#[cfg(test)]
mod load_limits {
    use super::*;
    #[test]
    fn long_originals_do_not_pad_a_whole_batch() {
        let mut keys = (1..=16).collect::<Vec<u64>>();
        cap_batch(&mut keys, "", |i| if i == 1 { 2048 } else { 5 });
        assert_eq!(keys, [1]);
        let mut keys = (1..=12).collect::<Vec<u64>>();
        cap_batch(&mut keys, "用户问题", |_| 1200);
        assert!(keys.is_empty());
        let mut keys = (1..=16).collect::<Vec<u64>>();
        cap_batch(&mut keys, "", |_| 128);
        assert_eq!(keys.len(), 16);
    }
    #[test]
    fn batch_budget_counts_query_padding_and_includes_exact_fits() {
        for (query, widths, keep) in [
            ("", [1152, 1152, 1], 2),
            ("", [1152, 1153, 1], 1),
            ("", [3000, 1, 1], 1),
            ("q", [800, 1, 1], 1),
            ("q", [801, 1, 1], 0),
            ("q", [1, 1, 400], 3),
            ("q", [1, 1, 401], 2),
        ] {
            let mut keys = vec![0, 1, 2];
            cap_batch(&mut keys, query, |id| widths[id as usize]);
            assert_eq!(keys, &[0, 1, 2][..keep]);
        }
        let mut keys = vec![0, 1, 2];
        cap_batch(&mut keys, &"中".repeat(267), |_| 1);
        assert!(keys.is_empty());
    }

    #[test]
    fn backfill_covers_full_and_short_blocks_and_keeps_queries_separate() {
        for n in 1..=257 {
            let mut chosen = (0..n).map(|i| backfill_slot(i, n)).collect::<Vec<_>>();
            assert_eq!(chosen[0], n - 1);
            if n > WARM_BATCH {
                assert_eq!(chosen[WARM_BATCH], 0);
            }
            chosen.sort_unstable();
            assert_eq!(chosen, (0..n).collect::<Vec<_>>());
        }
        let idx = SemanticIndex::default();
        let p = Provider {
            addr: SocketAddrV4::new(std::net::Ipv4Addr::LOCALHOST, 1),
            model: "fake",
            timeout: Duration::from_secs(1),
        };
        let rev = Revision {
            serial: 2,
            rows: 2,
            facts: 0,
            audience: 1,
        };
        let t = idx.plan("s", rev, p, true, false);
        let initial = idx.search_core(
            SearchView::new("s", "question", &[(0, "a"), (1, "b")], &[1], 1),
            p,
            Some(t),
            |_, _| panic!("must not combine question with documents"),
        );
        assert_eq!(initial.keys, vec![1]);
        let t = idx.plan("s", rev, p, true, true);
        idx.search_core(SearchView::new("s", "", &[], &[], 2), p, Some(t), |_, v| {
            assert_eq!(v, ["b", "a"]);
            Ok(vec![vec![0., 1.], vec![1., 0.]])
        });
        let t = idx.plan("s", rev, p, true, false);
        let hit = idx.search_core(
            SearchView::new("s", "question", &[], &[], 1),
            p,
            Some(t),
            |_, v| {
                assert_eq!(v, ["question"]);
                Ok(vec![vec![0., 1.]])
            },
        );
        assert_eq!(hit.keys, vec![1]);
    }
    #[test]
    fn warm_many_short_rows_resume_and_finish_without_resending_the_corpus() {
        let idx = SemanticIndex::default();
        let p = Provider {
            addr: SocketAddrV4::new(std::net::Ipv4Addr::LOCALHOST, 1),
            model: "fake",
            timeout: Duration::from_secs(1),
        };
        let s = "s";
        let corpus = (0..137u64)
            .map(|i| (i, format!("sample-{i}")))
            .collect::<Vec<_>>();
        let rows = corpus
            .iter()
            .map(|(id, line)| (*id, line.as_str()))
            .collect::<Vec<_>>();
        let rev = Revision {
            serial: 137,
            rows: 137,
            facts: 0,
            audience: 0,
        };
        let mut seen = std::collections::HashSet::new();
        let batches = rows.len().div_ceil(WARM_BATCH);
        for n in 0..batches + 2 {
            let t = idx.plan(s, rev, p, true, true);
            if n > 0 {
                assert_eq!(t.supply, Supply::Ready)
            }
            let batch = if n == 0 { rows.as_slice() } else { &[] };
            idx.search_core(SearchView::new(s, "", batch, &[], 1), p, Some(t), |_, a| {
                assert!(n < batches && a.len() <= WARM_BATCH);
                assert!(a.iter().all(|x| seen.insert(x.to_string())));
                Ok(vec![vec![0., 1.]; a.len()])
            });
        }
        assert_eq!(seen.len(), 137);
    }
    #[test]
    fn busy_warm_lane_does_not_delay_or_issue_a_second_request() {
        let model = Provider {
            addr: SocketAddrV4::new(std::net::Ipv4Addr::LOCALHOST, 1),
            model: "fixture",
            timeout: Duration::from_secs(1),
        };
        let index = SemanticIndex::default();
        let _lock = index.warm_lane.lock().unwrap();
        for _ in 0..5000 {
            assert_eq!(
                index.warm("fixture", &[(1, "text")], model),
                Duration::from_millis(85)
            );
        }
    }
}

#[cfg(test)]
mod committed_projection_tests {
    use super::*;
    use std::net::Ipv4Addr;
    fn provider() -> Provider<'static> {
        Provider {
            addr: SocketAddrV4::new(Ipv4Addr::LOCALHOST, 31242),
            model: "memory-test",
            timeout: Duration::from_secs(2),
        }
    }
    const START: Revision = Revision {
        serial: 5,
        facts: 1,
        rows: 1,
        audience: 90,
    };
    fn seed(index: &SemanticIndex, key: &str) {
        let p = provider();
        let t = index.plan(key, START, p, true, true);
        index.search_core(
            SearchView::new(key, "", &[(0, "archive")], &[], 1),
            p,
            Some(t),
            |_, _| Ok(vec![vec![1., 0.]]),
        );
    }
    #[test]
    fn committed_prefix_survives_active_writer_without_duplicate_calls() {
        for key in ["owner:raw", "owner:qq-originals"] {
            let index = SemanticIndex::default();
            let p = provider();
            seed(&index, key);
            let two = Revision {
                rows: 2,
                serial: 6,
                ..START
            };
            let writer = index.plan(key, two, p, true, true);
            index.search_core(
                SearchView::new(key, "", &[(1, "append")], &[], 1),
                p,
                Some(writer),
                |_, _| {
                    let current = Revision {
                        rows: 3,
                        serial: 7,
                        ..START
                    };
                    let read = index.plan(key, current, p, true, false);
                    assert_eq!(read.supply, Supply::Deferred);
                    let seen = index.search_core(
                        SearchView::new(key, "input", &[], &[], 1),
                        p,
                        Some(read),
                        |_, texts| {
                            assert_eq!(texts, ["input"]);
                            // Overlapping readers fail fast without contacting the provider.
                            let other = index.search_core(
                                SearchView::new(key, "simultaneous", &[], &[], 1),
                                p,
                                Some(read),
                                |_, _| panic!(),
                            );
                            assert!(other.keys.is_empty());
                            Ok(vec![vec![1., 0.]])
                        },
                    );
                    assert_eq!(seen.mode, RecallMode::Partial);
                    assert_eq!(seen.keys, [0]);
                    // An invalid query cannot erase the active writer's pages.
                    let bad = index.search_core(
                        SearchView::new(key, "bad", &[], &[], 1),
                        p,
                        Some(read),
                        |_, _| Ok(vec![vec![1.]]),
                    );
                    assert!(bad.keys.is_empty());
                    for v in [
                        START,
                        Revision {
                            serial: 8,
                            ..current
                        },
                        Revision {
                            facts: 9,
                            ..current
                        },
                        Revision {
                            audience: 44,
                            ..current
                        },
                    ] {
                        let t = index.plan(key, v, p, true, false);
                        assert_eq!(t.supply, Supply::Deferred);
                        let denied = index.search_core(
                            SearchView::new(key, "input", &[], &[], 1),
                            p,
                            Some(t),
                            |_, _| panic!(),
                        );
                        assert!(denied.keys.is_empty())
                    }
                    Ok(vec![vec![0., 1.]])
                },
            );
            let t = index.plan(key, two, p, true, false);
            assert_eq!(t.supply, Supply::Ready);
            let final_hit = index.search_core(
                SearchView::new(key, "after", &[], &[], 1),
                p,
                Some(t),
                |_, _| Ok(vec![vec![0., 1.]]),
            );
            assert_eq!(final_hit.keys, [1]);
            assert_eq!(final_hit.mode, RecallMode::Semantic);
        }
    }
    #[test]
    fn revalidate_if_access_changes_while_query_is_being_encoded() {
        let index = SemanticIndex::default();
        let key = "owner:raw";
        let p = provider();
        seed(&index, key);
        let read = Ticket {
            revision: START,
            supply: Supply::Deferred,
        };
        let r = index.search_core(
            SearchView::new(key, "concurrent query", &[], &[], 1),
            p,
            Some(read),
            |_, _| {
                let update = Revision {
                    serial: 6,
                    audience: 99,
                    ..START
                };
                let t = index.plan(key, update, p, true, true);
                assert_eq!(t.supply, Supply::Full);
                index.search_core(
                    SearchView::new(key, "", &[(0, "different")], &[], 1),
                    p,
                    Some(t),
                    |_, _| Ok(vec![vec![1., 0.]]),
                );
                Ok(vec![vec![1., 0.]])
            },
        );
        assert!(r.keys.is_empty());
    }
    #[test]
    fn deferred_fact_queries_must_not_share_raw_read_path() {
        let index = SemanticIndex::default();
        let key = "owner:facts";
        let p = provider();
        seed(&index, key);
        let read = Ticket {
            revision: START,
            supply: Supply::Deferred,
        };
        let r = index.search_core(
            SearchView::new(key, "query", &[], &[], 1),
            p,
            Some(read),
            |_, _| panic!(),
        );
        assert!(r.keys.is_empty());
    }
}
