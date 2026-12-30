use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};

pub const MAX_ATTEMPTS: u32 = 3;
pub const MAX_BATCH: usize = 12;

pub fn unix_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ReportedUsage {
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub hit: Option<u64>,
    pub miss: Option<u64>,
}
impl ReportedUsage {
    fn reported(self) -> bool {
        [self.input, self.output, self.hit, self.miss]
            .iter()
            .any(Option::is_some)
    }
    fn sum(&mut self, next: Self) {
        fn add(a: &mut Option<u64>, b: Option<u64>) {
            if let Some(b) = b {
                *a = Some(a.unwrap_or(0).saturating_add(b));
            }
        }
        add(&mut self.input, next.input);
        add(&mut self.output, next.output);
        add(&mut self.hit, next.hit);
        add(&mut self.miss, next.miss);
    }
}
#[derive(Debug, Default)]
pub struct DeriveMetrics {
    pub attempts: u64,
    pub reported_responses: u64,
    pub usage: ReportedUsage,
    pub by_outcome: BTreeMap<String, u64>,
}
impl DeriveMetrics {
    pub fn unknown_attempts(&self) -> u64 {
        self.attempts.saturating_sub(self.reported_responses)
    }
}
#[derive(Debug)]
struct RequestLog {
    result: Option<(String, ReportedUsage)>,
}
const RESTART_DETAIL: &str = "worker interrupted before recording a result";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub id: u64,
    pub scope: String,
    pub source_id: String,
    pub state: String,
    pub attempts: u32,
    pub enqueued_at: u64,
    pub ready_at: u64,
    pub batch_limit: usize,
    pub detail: Option<String>,
}

/// A local job queue owned by a single service process. Jobs run only on claim.
pub struct Jobs {
    file: File,
    entries: BTreeMap<u64, Job>,
    requests: BTreeMap<u64, RequestLog>,
    queued_ids: BTreeSet<u64>,
    queued_sources: HashMap<(String, String), u64>,
    logging_failed: bool,
}

impl Jobs {
    /// Copy only committed bytes using the handle that owns the journal lock.
    /// The destination must not already exist.
    pub fn snapshot_to(&mut self, destination: impl AsRef<Path>) -> Result<(), String> {
        let destination = destination.as_ref();
        let start = self.file.stream_position().map_err(io)?;
        let end = start;
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(destination)
            .map_err(io)?;
        let result = (|| -> std::io::Result<()> {
            self.file.seek(SeekFrom::Start(0))?;
            let copied = std::io::copy(&mut (&mut self.file).take(end), &mut output)?;
            if copied != end {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "journal snapshot is incomplete",
                ));
            }
            output.sync_all()
        })();
        let restored = self.file.seek(SeekFrom::Start(start));
        drop(output);

        if let Err(error) = result.and(restored.map(|_| ())) {
            return match std::fs::remove_file(destination) {
                Ok(()) => Err(io(error)),
                Err(cleanup) => Err(format!("{}; snapshot cleanup failed: {cleanup}", io(error))),
            };
        }
        Ok(())
    }

    pub fn open(path: impl AsRef<Path>) -> Result<Self, String> {
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(io)?;
        file.try_lock()
            .map_err(|e| format!("memory jobs journal unavailable: {e}"))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).map_err(io)?;
        let end = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        let mut entries = BTreeMap::new();
        let mut requests = BTreeMap::new();
        for line in std::str::from_utf8(&bytes[..end])
            .map_err(|e| e.to_string())?
            .lines()
        {
            if line.starts_with("@") {
                decode_request(line, &mut requests)?;
            } else {
                let entry = decode(line)?;
                entries.insert(entry.id, entry);
            }
        }
        if end != bytes.len() {
            file.set_len(end as u64).map_err(io)?;
            file.sync_data().map_err(io)?;
        }
        file.seek(SeekFrom::End(0)).map_err(io)?;
        let queued_ids = entries
            .values()
            .filter(|j| j.state == "queued")
            .map(|j| j.id)
            .collect();
        let queued_sources = entries
            .values()
            .map(|j| ((j.scope.clone(), j.source_id.clone()), j.id))
            .collect();
        let mut jobs = Self {
            file,
            entries,
            requests,
            queued_ids,
            queued_sources,
            logging_failed: false,
        };
        let legacy: Vec<_> = jobs
            .entries
            .values()
            .filter(|job| job.enqueued_at == 0)
            .cloned()
            .collect();
        for mut job in legacy {
            job.enqueued_at = unix_seconds();
            jobs.store(job)?;
        }
        let interrupted: Vec<_> = jobs
            .entries
            .values()
            .filter(|job| job.state == "processing")
            .cloned()
            .collect();
        for mut job in interrupted {
            job.state = if job.attempts < MAX_ATTEMPTS {
                "queued"
            } else {
                "failed"
            }
            .into();
            job.detail = Some(RESTART_DETAIL.into());
            jobs.store(job)?;
        }
        Ok(jobs)
    }

    pub fn enqueue(&mut self, scope: &str, source_id: &str) -> Result<Job, String> {
        validate_id(scope, "scope")?;
        validate_id(source_id, "source_id")?;
        if let Some(id) = self.queued_sources.get(&(scope.into(), source_id.into())) {
            return self
                .entries
                .get(id)
                .cloned()
                .ok_or_else(|| "job source index inconsistent".into());
        }
        let id = self
            .entries
            .last_key_value()
            .map_or(Some(1), |(id, _)| id.checked_add(1))
            .ok_or("memory job IDs exhausted")?;
        self.store(Job {
            id,
            scope: scope.into(),
            source_id: source_id.into(),
            state: "queued".into(),
            attempts: 0,
            enqueued_at: unix_seconds(),
            ready_at: 0,
            batch_limit: MAX_BATCH,
            detail: None,
        })
    }

    pub fn get(&self, scope: &str, id: u64) -> Option<Job> {
        self.entries
            .get(&id)
            .filter(|job| job.scope == scope)
            .cloned()
    }

    pub fn list(&self, scope: &str) -> Vec<Job> {
        self.entries
            .values()
            .filter(|job| job.scope == scope)
            .cloned()
            .collect()
    }

    #[cfg(test)]
    pub fn next(&self, scope: &str) -> Option<Job> {
        self.entries
            .values()
            .find(|job| job.scope == scope && job.state == "queued")
            .cloned()
    }

    pub fn queued(&self, now: u64) -> impl Iterator<Item = &Job> {
        self.queued_ids
            .iter()
            .filter_map(|id| self.entries.get(id))
            .filter(move |job| job.ready_at <= now)
    }

    pub fn auto_retry(
        &mut self,
        scope: &str,
        id: u64,
        detail: &str,
        now: u64,
    ) -> Result<Job, String> {
        let mut job = self.require(scope, id, "processing")?;
        job.detail = Some(detail.into());
        if job.attempts < MAX_ATTEMPTS {
            job.state = "queued".into();
            job.ready_at = now.saturating_add(5_u64.saturating_mul(1 << job.attempts.min(5)));
        } else {
            job.state = "failed".into();
        }
        self.store(job)
    }

    pub fn split_after_truncation(
        &mut self,
        scope: &str,
        id: u64,
        batch_count: usize,
    ) -> Result<Job, String> {
        if !(2..=MAX_BATCH).contains(&batch_count) {
            return Err("only a multi-input batch can be split".into());
        }
        let mut job = self.require(scope, id, "processing")?;
        job.batch_limit = job.batch_limit.min(batch_count.div_ceil(2));
        job.state = "queued".into();
        // Truncation is tracked once in usage. A smaller child has its own bounded tries.
        job.attempts = 0;
        job.ready_at = 0;
        job.detail = Some("模型输出过长，已缩小批量".into());
        self.store(job)
    }

    pub fn can_measure(&self) -> bool {
        !self.logging_failed
    }

    pub fn begin_request(&mut self, count: usize) -> Result<u64, String> {
        if self.logging_failed {
            return Err("整理用量账本异常，已暂停整理".into());
        }
        if !(1..=MAX_BATCH).contains(&count) {
            return Err("无效整理批量".into());
        }
        let id = self
            .requests
            .last_key_value()
            .map_or(Some(1), |(id, _)| id.checked_add(1))
            .ok_or("整理用量编号耗尽")?;
        self.append_usage(&format!("@begin\t{id}\t{count}\n"))?;
        self.requests.insert(id, RequestLog { result: None });
        Ok(id)
    }

    pub fn end_request(
        &mut self,
        id: u64,
        elapsed_ms: u128,
        outcome: &str,
        usage: ReportedUsage,
    ) -> Result<(), String> {
        if !valid_outcome(outcome) || self.requests.get(&id).is_none_or(|v| v.result.is_some()) {
            return Err("无效整理用量结果".into());
        }
        let one = |n: Option<u64>| n.map(|n| n.to_string()).unwrap_or_else(|| "-".into());
        self.append_usage(&format!(
            "@end\t{id}\t{elapsed_ms}\t{outcome}\t{}\t{}\t{}\t{}\n",
            one(usage.input),
            one(usage.output),
            one(usage.hit),
            one(usage.miss)
        ))?;
        if let Some(record) = self.requests.get_mut(&id) {
            record.result = Some((outcome.into(), usage));
        }
        Ok(())
    }

    fn append_usage(&mut self, record: &str) -> Result<(), String> {
        self.append_record(record)
            .inspect_err(|_| self.logging_failed = true)
    }

    pub fn metrics(&self) -> DeriveMetrics {
        let mut result = DeriveMetrics {
            attempts: self.requests.len() as u64,
            ..Default::default()
        };
        for request in self.requests.values() {
            let Some((outcome, usage)) = &request.result else {
                *result.by_outcome.entry("interrupted".into()).or_default() += 1;
                continue;
            };
            *result.by_outcome.entry(outcome.clone()).or_default() += 1;
            if usage.reported() {
                result.reported_responses += 1;
                result.usage.sum(*usage);
            }
        }
        result
    }

    pub fn claim(&mut self, scope: &str, id: u64) -> Result<Job, String> {
        let mut job = self.require(scope, id, "queued")?;
        if job.attempts >= MAX_ATTEMPTS {
            return Err("memory job retry limit reached".into());
        }
        job.attempts += 1;
        job.state = "processing".into();
        job.detail = None;
        self.store(job)
    }

    pub fn finish(&mut self, scope: &str, id: u64, ok: bool, detail: &str) -> Result<Job, String> {
        let mut job = self.require(scope, id, "processing")?;
        if detail.trim().is_empty() {
            return Err("memory job result detail is required".into());
        }
        job.state = if ok { "succeeded" } else { "failed" }.into();
        job.detail = Some(detail.into());
        self.store(job)
    }

    pub fn retry(&mut self, scope: &str, id: u64) -> Result<Job, String> {
        let mut job = self.require(scope, id, "failed")?;
        if job.attempts >= MAX_ATTEMPTS {
            return Err("memory job retry limit reached".into());
        }
        job.state = "queued".into();
        job.ready_at = 0;
        self.store(job)
    }

    fn require(&self, scope: &str, id: u64, state: &str) -> Result<Job, String> {
        let job = self.get(scope, id).ok_or("memory job not found")?;
        if job.state == state {
            Ok(job)
        } else {
            Err(format!("expected {state}, found {}", job.state))
        }
    }

    pub fn claim_many(&mut self, input: &[(&str, u64)]) -> Result<Vec<Job>, String> {
        if input.is_empty() || input.len() > MAX_BATCH {
            return Err("invalid job batch size".into());
        }
        let mut ids = BTreeSet::new();
        let mut jobs = Vec::with_capacity(input.len());
        let mut payload = String::new();
        for (scope, id) in input {
            if !ids.insert(*id) {
                return Err("repeated job in a batch".into());
            }
            let mut job = self.require(scope, *id, "queued")?;
            if job.attempts >= MAX_ATTEMPTS {
                return Err("memory job retry limit reached".into());
            }
            job.attempts += 1;
            job.state = "processing".into();
            job.detail = None;
            payload.push_str(&Self::record(&job));
            jobs.push(job);
        }
        self.append_record(&payload)?;
        for job in &jobs {
            self.update_indexes(job);
        }
        Ok(jobs)
    }

    fn record(job: &Job) -> String {
        format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            job.id,
            job.scope,
            job.source_id,
            job.state,
            job.attempts,
            job.detail
                .as_deref()
                .map(encode_detail)
                .unwrap_or_else(|| "-".into()),
            job.enqueued_at,
            job.ready_at,
            job.batch_limit,
        )
    }

    fn update_indexes(&mut self, job: &Job) {
        self.queued_sources
            .entry((job.scope.clone(), job.source_id.clone()))
            .or_insert(job.id);
        if job.state == "queued" {
            self.queued_ids.insert(job.id);
        } else {
            self.queued_ids.remove(&job.id);
        }
        self.entries.insert(job.id, job.clone());
    }

    fn store(&mut self, job: Job) -> Result<Job, String> {
        self.append_record(&Self::record(&job))?;
        self.update_indexes(&job);
        Ok(job)
    }

    fn append_record(&mut self, record: &str) -> Result<(), String> {
        let start = self.file.stream_position().map_err(io)?;
        if let Err(error) = self
            .file
            .write_all(record.as_bytes())
            .and_then(|_| self.file.sync_data())
        {
            self.file
                .set_len(start)
                .and_then(|_| self.file.seek(SeekFrom::Start(start)).map(|_| ()))
                .map_err(|rollback| format!("{error}; memory jobs rollback failed: {rollback}"))?;
            return Err(io(error));
        }
        Ok(())
    }
}

fn io(error: std::io::Error) -> String {
    error.to_string()
}

fn validate_id(id: &str, field: &str) -> Result<(), String> {
    if id.is_empty() || id.len() > 256 || id.trim() != id || id.chars().any(char::is_control) {
        Err(format!("invalid memory job {field}"))
    } else {
        Ok(())
    }
}

fn encode_detail(input: &str) -> String {
    let mut result = String::from("+");
    for c in input.chars() {
        match c {
            '\\' => result.push_str("\\\\"),
            '\n' => result.push_str("\\n"),
            '\r' => result.push_str("\\r"),
            '\t' => result.push_str("\\t"),
            c => result.push(c),
        }
    }
    result
}

fn decode_detail(input: &str) -> Result<Option<String>, String> {
    if input == "-" {
        return Ok(None);
    }
    let mut chars = input.strip_prefix('+').ok_or("invalid job detail")?.chars();
    let mut result = String::new();
    while let Some(c) = chars.next() {
        result.push(if c == '\\' {
            match chars.next() {
                Some('\\') => '\\',
                Some('n') => '\n',
                Some('r') => '\r',
                Some('t') => '\t',
                _ => return Err("invalid job detail escape".into()),
            }
        } else {
            c
        });
    }
    Ok(Some(result))
}

fn decode(line: &str) -> Result<Job, String> {
    let parts: Vec<_> = line.split('\t').collect();
    let ([id, scope, source_id, state, attempts, detail], enqueued_at, ready_at, batch_limit) =
        match parts.as_slice() {
            [id, scope, source_id, state, attempts, detail] => (
                [id, scope, source_id, state, attempts, detail],
                0,
                0,
                MAX_BATCH,
            ),
            [
                id,
                scope,
                source_id,
                state,
                attempts,
                detail,
                enqueued,
                ready,
                limit,
            ] => (
                [id, scope, source_id, state, attempts, detail],
                enqueued.parse().map_err(|_| "invalid job queue time")?,
                ready.parse().map_err(|_| "invalid job ready time")?,
                limit
                    .parse()
                    .ok()
                    .filter(|v| (1..=MAX_BATCH).contains(v))
                    .ok_or("invalid job batch limit")?,
            ),
            _ => return Err("invalid memory job record".into()),
        };
    validate_id(scope, "scope")?;
    validate_id(source_id, "source_id")?;
    Ok(Job {
        id: id.parse().map_err(|_| "invalid job ID")?,
        scope: (*scope).into(),
        source_id: (*source_id).into(),
        state: (*state).into(),
        attempts: attempts.parse().map_err(|_| "invalid job attempts")?,
        detail: decode_detail(detail)?,
        enqueued_at,
        ready_at,
        batch_limit,
    })
}

fn valid_outcome(outcome: &str) -> bool {
    matches!(outcome, "ok" | "invalid" | "truncated" | "unavailable")
}

fn decode_request(line: &str, requests: &mut BTreeMap<u64, RequestLog>) -> Result<(), String> {
    let parts: Vec<_> = line.split('\t').collect();
    fn number(x: &str) -> Result<u64, String> {
        x.parse().map_err(|_| "invalid usage number".into())
    }
    fn optional(x: &str) -> Result<Option<u64>, String> {
        if x == "-" {
            Ok(None)
        } else {
            number(x).map(Some)
        }
    }
    match parts.as_slice() {
        ["@begin", id, count] if (1..=MAX_BATCH as u64).contains(&number(count)?) => {
            if requests
                .insert(number(id)?, RequestLog { result: None })
                .is_some()
            {
                return Err("duplicate usage attempt".into());
            }
        }
        ["@end", id, elapsed, outcome, input, output, hit, miss] if valid_outcome(outcome) => {
            let _: u128 = elapsed.parse().map_err(|_| "invalid usage duration")?;
            let row = requests
                .get_mut(&number(id)?)
                .ok_or("usage attempt absent")?;
            if row.result.is_some() {
                return Err("duplicate usage result".into());
            }
            row.result = Some((
                (*outcome).into(),
                ReportedUsage {
                    input: optional(input)?,
                    output: optional(output)?,
                    hit: optional(hit)?,
                    miss: optional(miss)?,
                },
            ));
        }
        _ => return Err("invalid memory usage record".into()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn snapshot_copies_committed_queue_from_exclusive_owner() {
        let src = temp_path();
        let dest = temp_path();
        let mut q = Jobs::open(&src).unwrap();
        assert!(Jobs::open(&src).is_err());
        let job = q.enqueue("qq:1", "msg:17").unwrap();
        q.snapshot_to(&dest).unwrap();
        assert!(q.snapshot_to(&dest).is_err());
        q.claim("qq:1", job.id).unwrap();
        q.finish("qq:1", job.id, true, "saved").unwrap();
        assert_eq!(
            Jobs::open(&dest)
                .unwrap()
                .get("qq:1", job.id)
                .unwrap()
                .state,
            "queued"
        );
        drop(q);
        assert_eq!(
            Jobs::open(&src).unwrap().get("qq:1", job.id).unwrap().state,
            "succeeded"
        );
        for p in [src, dest] {
            std::fs::remove_file(p).unwrap();
        }
    }

    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn temp_path() -> std::path::PathBuf {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        std::env::temp_dir().join(format!(
            "yihe-jobs-{}-{}.log",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ))
    }

    #[test]
    fn explicit_retry_stops_at_attempt_limit() {
        let path = temp_path();
        let mut jobs = Jobs::open(&path).unwrap();
        let id = jobs.enqueue("qq:1", "chat:5").unwrap().id;
        for attempt in 1..=MAX_ATTEMPTS {
            assert_eq!(jobs.claim("qq:1", id).unwrap().attempts, attempt);
            assert_eq!(
                jobs.finish("qq:1", id, false, "model offline")
                    .unwrap()
                    .state,
                "failed"
            );
            assert_eq!(jobs.next("qq:1"), None);
            if attempt < MAX_ATTEMPTS {
                jobs.retry("qq:1", id).unwrap();
            }
        }
        assert!(jobs.retry("qq:1", id).is_err());
        drop(jobs);
        let mut jobs = Jobs::open(&path).unwrap();
        assert!(jobs.retry("qq:1", id).is_err());
        drop(jobs);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn restart_requeues_interrupted_until_budget_is_exhausted() {
        let path = temp_path();
        let mut jobs = Jobs::open(&path).unwrap();
        let id = jobs.enqueue("demo:1", "action:9").unwrap().id;
        for attempt in 1..=MAX_ATTEMPTS {
            assert_eq!(jobs.claim("demo:1", id).unwrap().attempts, attempt);
            drop(jobs);
            jobs = Jobs::open(&path).unwrap();
            let job = jobs.get("demo:1", id).unwrap();
            assert_eq!(job.attempts, attempt);
            assert_eq!(job.detail.as_deref(), Some(RESTART_DETAIL));
            assert_eq!(
                job.state,
                if attempt < MAX_ATTEMPTS {
                    "queued"
                } else {
                    "failed"
                }
            );
        }
        drop(jobs);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn queue_is_scoped_deduplicated_and_persists_results() {
        let path = temp_path();
        let mut jobs = Jobs::open(&path).unwrap();
        assert!(jobs.enqueue("qq:1", "bad\tid").is_err());
        let job = jobs.enqueue("qq:1", "source:12").unwrap();
        assert_eq!(jobs.enqueue("qq:1", "source:12").unwrap(), job);
        assert_ne!(jobs.enqueue("qq:2", "source:12").unwrap().id, job.id);
        assert_eq!(jobs.list("qq:1"), vec![job.clone()]);
        assert!(jobs.claim("qq:2", job.id).is_err());
        jobs.claim("qq:1", job.id).unwrap();
        let finished = jobs.finish("qq:1", job.id, true, "经验\nAB\tC\\D").unwrap();
        assert!(jobs.retry("qq:1", job.id).is_err());
        drop(jobs);
        let jobs = Jobs::open(&path).unwrap();
        assert_eq!(jobs.get("qq:1", job.id), Some(finished));
        drop(jobs);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn automatic_retry_split_and_usage_survive_reopen() {
        let path = temp_path();
        let mut q = Jobs::open(&path).unwrap();
        let a = q.enqueue("qq:1", "msg:1").unwrap();
        let b = q.enqueue("qq:1", "msg:2").unwrap();
        let start = unix_seconds();
        q.claim("qq:1", a.id).unwrap();
        let first = q.begin_request(1).unwrap();
        q.end_request(
            first,
            17,
            "invalid",
            ReportedUsage {
                input: Some(120),
                output: Some(0),
                hit: None,
                miss: None,
            },
        )
        .unwrap();
        let a = q
            .auto_retry("qq:1", a.id, "bad model response", start)
            .unwrap();
        assert!(q.queued(start).all(|x| x.id != a.id));
        assert_eq!(a.ready_at, start + 10);
        q.claim("qq:1", b.id).unwrap();
        let second = q.begin_request(2).unwrap();
        q.end_request(second, 12, "truncated", ReportedUsage::default())
            .unwrap();
        q.split_after_truncation("qq:1", b.id, 12).unwrap();
        q.begin_request(1).unwrap();
        drop(q);
        let mut q = Jobs::open(&path).unwrap();
        assert_eq!(q.get("qq:1", b.id).unwrap().batch_limit, 6);
        let met = q.metrics();
        assert_eq!(met.attempts, 3);
        assert_eq!(met.reported_responses, 1);
        assert_eq!(met.unknown_attempts(), 2);
        assert_eq!(met.usage.input, Some(120));
        assert_eq!(met.usage.output, Some(0));
        assert_eq!(met.usage.hit, None);
        assert_eq!(met.by_outcome["interrupted"], 1);
        for i in 2..=MAX_ATTEMPTS {
            assert_eq!(q.claim("qq:1", a.id).unwrap().attempts, i);
            let state = q
                .auto_retry("qq:1", a.id, "unavailable", start + 30)
                .unwrap();
            assert_eq!(
                state.state,
                if i < MAX_ATTEMPTS { "queued" } else { "failed" }
            );
        }
        assert!(q.retry("qq:1", a.id).is_err());
        drop(q);
        std::fs::remove_file(path).unwrap();
    }
}
