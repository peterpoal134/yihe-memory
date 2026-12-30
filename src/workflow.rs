use std::{
    collections::BTreeMap,
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task {
    pub id: u64,
    pub scope: String,
    pub title: String,
    pub state: String,
    pub tool: Option<String>,
    pub receipt: Option<String>,
    request_key: Option<String>,
}

// Bound replay by a single hex-encoded event, not the lifetime journal.
const MAX_RECORD: usize = 4 * 1024 * 1024;
const MAX_ACTIVE_BYTES: usize = 256 * 1024 * 1024;
pub struct Workflow {
    active_bytes: usize,
    log: File,
    tasks: BTreeMap<u64, Task>,
}

impl Workflow {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, String> {
        let mut log = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(io_error)?;
        log.try_lock().map_err(|e| format!("任务档案已锁定：{e}"))?;
        use std::io::{BufRead, BufReader};
        let mut reader = BufReader::new(&mut log);
        let mut tasks = BTreeMap::new();
        let mut active_bytes = 0;
        let mut end = 0u64;
        let mut bytes = Vec::new();
        loop {
            bytes.clear();
            let n = (&mut reader)
                .take(MAX_RECORD as u64 + 1)
                .read_until(b'\n', &mut bytes)
                .map_err(io_error)?;
            if n == 0 {
                break;
            }
            if n > MAX_RECORD {
                return Err("workflow event exceeds replay budget".into());
            }
            if bytes.last() != Some(&b'\n') {
                break;
            }
            let line = std::str::from_utf8(&bytes[..n - 1])
                .map_err(|e| e.to_string())?
                .trim_end_matches('\r');
            let task = decode(line)?;
            active_bytes = validate_event(&task, tasks.get(&task.id), active_bytes)?;
            tasks.insert(task.id, task);
            end += n as u64;
        }
        drop(reader);
        if end < log.metadata().map_err(io_error)?.len() {
            log.set_len(end).map_err(io_error)?;
            log.sync_data().map_err(io_error)?;
        }
        log.seek(SeekFrom::End(0)).map_err(io_error)?;
        Ok(Self {
            log,
            tasks,
            active_bytes,
        })
    }

    pub fn snapshot_to(&mut self, target: impl AsRef<Path>) -> Result<(), String> {
        let pos = self.log.stream_position().map_err(io_error)?;
        let mut out = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(target)
            .map_err(io_error)?;
        let result = (|| {
            self.log.seek(SeekFrom::Start(0))?;
            std::io::copy(&mut self.log, &mut out)?;
            out.sync_all()
        })();
        let ptr = self.log.seek(SeekFrom::Start(pos));
        result.and(ptr.map(|_| ())).map_err(io_error)
    }
    pub fn create(&mut self, scope: &str, title: &str) -> Result<Task, String> {
        self.create_request(scope, title, None, false)
    }

    /// One operator form key gets one receipt for its entire lifetime, including
    /// after completion and restart. Unkeyed fallback deduplicates pending titles.
    pub fn create_pending_once(
        &mut self,
        scope: &str,
        title: &str,
        key: Option<&str>,
    ) -> Result<Task, String> {
        self.create_request(scope, title, key, true)
    }

    fn create_request(
        &mut self,
        scope: &str,
        title: &str,
        key: Option<&str>,
        dedupe: bool,
    ) -> Result<Task, String> {
        require_text(scope, "scope")?;
        require_text(title, "title")?;
        if let Some(key) = key {
            if !(16..=96).contains(&key.len())
                || !key
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            {
                return Err("无效的待办提交编号".into());
            }
            if let Some(existing) = self
                .tasks
                .values()
                .find(|t| t.scope == scope && t.request_key.as_deref() == Some(key))
            {
                if existing.title != title {
                    return Err("同一待办提交编号的内容不同；请刷新表单".into());
                }
                return Ok(existing.clone());
            }
        } else if dedupe
            && let Some(existing) = self.tasks.values().find(|t| {
                t.scope == scope
                    && t.title == title
                    && matches!(
                        t.state.as_str(),
                        "pending" | "accepted" | "dispatched" | "unverified"
                    )
            })
        {
            return Ok(existing.clone());
        }
        let id = self
            .tasks
            .last_key_value()
            .map_or(Some(1), |(id, _)| id.checked_add(1))
            .ok_or("task ids exhausted")?;
        self.store(Task {
            id,
            scope: scope.into(),
            title: title.into(),
            state: "pending".into(),
            tool: None,
            receipt: None,
            request_key: key.map(str::to_owned),
        })
    }

    #[cfg(windows)]
    pub(crate) fn request_receipt(&self, scope: &str, key: &str) -> Option<&Task> {
        self.tasks
            .values()
            .find(|t| t.scope == scope && t.request_key.as_deref() == Some(key))
    }

    pub fn get(&self, scope: &str, id: u64) -> Option<Task> {
        self.tasks
            .get(&id)
            .filter(|task| task.scope == scope)
            .cloned()
    }

    pub fn list(&self, scope: &str) -> Vec<Task> {
        self.tasks
            .values()
            .filter(|task| task.scope == scope)
            .cloned()
            .collect()
    }

    pub fn accept(&mut self, scope: &str, id: u64) -> Result<Task, String> {
        let mut task = self.require_stage(scope, id, "pending")?;
        task.state = "accepted".into();
        self.store(task)
    }

    pub fn dispatch(&mut self, scope: &str, id: u64, tool: &str) -> Result<Task, String> {
        let mut task = self.require_stage(scope, id, "accepted")?;
        require_text(tool, "tool")?;
        task.state = "dispatched".into();
        task.tool = Some(tool.into());
        self.store(task)
    }

    pub fn settle(
        &mut self,
        scope: &str,
        id: u64,
        ok: bool,
        receipt: &str,
    ) -> Result<Task, String> {
        let mut task = self.get(scope, id).ok_or("task not found")?;
        if !matches!(task.state.as_str(), "dispatched" | "unverified") {
            return Err(format!(
                "expected dispatched or unverified, found {}",
                task.state
            ));
        }
        require_text(receipt, "receipt")?;
        task.state = if ok { "completed" } else { "failed" }.into();
        task.receipt = Some(receipt.into());
        self.store(task)
    }

    pub fn mark_unverified(&mut self, scope: &str, id: u64, receipt: &str) -> Result<Task, String> {
        let mut task = self.require_stage(scope, id, "dispatched")?;
        require_text(receipt, "receipt")?;
        task.state = "unverified".into();
        task.receipt = Some(receipt.into());
        self.store(task)
    }

    fn require_stage(&self, scope: &str, id: u64, stage: &str) -> Result<Task, String> {
        let task = self.get(scope, id).ok_or("task not found")?;
        if task.state != stage {
            return Err(format!("expected {stage}, found {}", task.state));
        }
        Ok(task)
    }

    fn store(&mut self, task: Task) -> Result<Task, String> {
        let next_bytes = validate_event(&task, self.tasks.get(&task.id), self.active_bytes)?;
        let record = format!(
            "{}\t{}\t{}\t{}\t{}\t{}{}\n",
            task.id,
            hex(&task.scope),
            hex(&task.title),
            task.state,
            task.tool.as_deref().map_or("-".into(), hex),
            task.receipt.as_deref().map_or("-".into(), hex),
            task.request_key
                .as_deref()
                .map(|k| format!("\t{}", hex(k)))
                .unwrap_or_default()
        );
        if record.len() > MAX_RECORD {
            return Err("workflow event too large".into());
        }
        let start = self.log.stream_position().map_err(io_error)?;
        if let Err(err) = self
            .log
            .write_all(record.as_bytes())
            .and_then(|_| self.log.sync_data())
        {
            self.log
                .set_len(start)
                .and_then(|_| self.log.seek(SeekFrom::Start(start)).map(|_| ()))
                .map_err(|rollback| format!("{err}; workflow rollback failed: {rollback}"))?;
            return Err(io_error(err));
        }
        self.active_bytes = next_bytes;
        self.tasks.insert(task.id, task.clone());
        Ok(task)
    }
}

fn cost(t: &Task) -> usize {
    384 + t.scope.len()
        + t.title.len()
        + t.tool.as_ref().map_or(0, String::len)
        + t.receipt.as_ref().map_or(0, String::len)
        + t.request_key.as_ref().map_or(0, String::len)
}
fn validate_event(t: &Task, old: Option<&Task>, bytes: usize) -> Result<usize, String> {
    require_text(&t.scope, "scope")?;
    require_text(&t.title, "title")?;
    if t.id == 0
        || t.request_key.as_deref().is_some_and(|k| {
            !(16..=96).contains(&k.len())
                || !k
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
    {
        return Err("invalid workflow identity".into());
    }
    if let Some(v) = &t.tool {
        require_text(v, "tool")?;
    }
    if let Some(v) = &t.receipt {
        require_text(v, "receipt")?;
    }
    let valid = match (old.map(|s| s.state.as_str()), t.state.as_str()) {
        (None, "pending") | (Some("pending"), "accepted") => {
            t.tool.is_none() && t.receipt.is_none()
        }
        (Some("accepted"), "dispatched") => t.tool.is_some() && t.receipt.is_none(),
        (Some("dispatched"), "unverified" | "completed" | "failed")
        | (Some("unverified"), "completed" | "failed") => t.tool.is_some() && t.receipt.is_some(),
        _ => false,
    };
    if !valid
        || old.is_some_and(|p| {
            p.scope != t.scope
                || p.title != t.title
                || p.request_key != t.request_key
                || (p.tool.is_some() && p.tool != t.tool)
        })
    {
        return Err("invalid workflow transition or changed identity".into());
    }
    let next = bytes - old.map_or(0, cost) + cost(t);
    if cost(t) > MAX_RECORD || next > MAX_ACTIVE_BYTES {
        return Err("workflow capacity exceeded; archive before retry".into());
    }
    Ok(next)
}
fn io_error(err: std::io::Error) -> String {
    err.to_string()
}

fn require_text(value: &str, field: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        Err(format!("{field} is required"))
    } else {
        Ok(())
    }
}

fn hex(value: &str) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(value.len() * 2);
    for &b in value.as_bytes() {
        out.push(DIGITS[(b >> 4) as usize] as char);
        out.push(DIGITS[(b & 15) as usize] as char);
    }
    out
}

fn unhex(value: &str) -> Result<String, String> {
    fn digit(b: u8) -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            _ => None,
        }
    }
    let (pairs, remainder) = value.as_bytes().as_chunks::<2>();
    let mut bytes = Vec::with_capacity(value.len() / 2);
    for pair in pairs {
        bytes.push(
            digit(pair[0]).ok_or("invalid workflow hex")? << 4
                | digit(pair[1]).ok_or("invalid workflow hex")?,
        );
    }
    if !remainder.is_empty() {
        return Err("invalid workflow hex length".into());
    }
    String::from_utf8(bytes).map_err(|e| e.to_string())
}

fn decode(line: &str) -> Result<Task, String> {
    let fields = line.split('\t').collect::<Vec<_>>();
    let ([id, scope, title, state, tool, receipt], request_key) = match fields.as_slice() {
        [id, scope, title, state, tool, receipt] => {
            ([id, scope, title, state, tool, receipt], None)
        }
        [id, scope, title, state, tool, receipt, key] => {
            ([id, scope, title, state, tool, receipt], Some(unhex(key)?))
        }
        _ => return Err("invalid workflow record".into()),
    };
    let optional = |s| {
        if s == "-" {
            Ok(None)
        } else {
            unhex(s).map(Some)
        }
    };
    Ok(Task {
        id: id.parse().map_err(|_| "invalid workflow id")?,
        scope: unhex(scope)?,
        title: unhex(title)?,
        state: (*state).into(),
        tool: optional(tool)?,
        receipt: optional(receipt)?,
        request_key,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn path() -> std::path::PathBuf {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        std::env::temp_dir().join(format!(
            "yihe-workflow-{}-{}.log",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ))
    }

    #[test]
    fn workflow_hex_preserves_unicode_and_validation_order() {
        for text in ["", "收件人\t甲\n第二行", "🌿"] {
            assert_eq!(unhex(&hex(text)).unwrap(), text);
        }
        assert_eq!(unhex("0").unwrap_err(), "invalid workflow hex length");
        assert_eq!(unhex("61f").unwrap_err(), "invalid workflow hex length");
        assert_eq!(unhex("g0f").unwrap_err(), "invalid workflow hex");
        assert!(unhex("ff").is_err());
    }

    #[test]
    fn reject_forged_or_unbounded_events_without_changing_disk() {
        let path = path();
        let mut w = Workflow::open(&path).unwrap();
        let t = w.create("example", "prepare").unwrap();
        assert!(validate_event(&t, None, MAX_ACTIVE_BYTES).is_err());
        assert!(w.create("example", &"a".repeat(MAX_RECORD / 2)).is_err());
        let mut tampered = t.clone();
        tampered.state = "accepted".into();
        tampered.scope = "another".into();
        assert!(w.store(tampered).is_err());
        drop(w);
        let good = std::fs::read(&path).unwrap();
        for suffix in [
            "1\t78\t79\taccepted\t-\t-\n",
            "2\t78\t79\tinvalid\t-\t-\n",
            "0\t78\t79\tpending\t-\t-\n",
            "2\t78\t79\tpending\t61\t-\n",
        ] {
            let bad = [good.as_slice(), suffix.as_bytes()].concat();
            std::fs::write(&path, &bad).unwrap();
            assert!(Workflow::open(&path).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), bad);
        }
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn restart_retains_state_receipt_and_id() {
        let path = path();
        let mut workflow = Workflow::open(&path).unwrap();
        let task = workflow.create("qq:42", "撰写\n提纲").unwrap();
        workflow.accept("qq:42", task.id).unwrap();
        workflow.dispatch("qq:42", task.id, "test/outline").unwrap();
        drop(workflow);
        let mut workflow = Workflow::open(&path).unwrap();
        assert_eq!(workflow.get("qq:42", task.id).unwrap().state, "dispatched");
        let settled = workflow
            .settle("qq:42", task.id, true, "提纲\t已完成")
            .unwrap();
        drop(workflow);
        let mut workflow = Workflow::open(&path).unwrap();
        assert_eq!(workflow.get("qq:42", task.id), Some(settled));
        assert_eq!(workflow.create("qq:42", "next").unwrap().id, task.id + 1);
        drop(workflow);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn scopes_and_transition_order_are_enforced() {
        let path = path();
        let mut workflow = Workflow::open(&path).unwrap();
        let task = workflow.create("qq:42", "汇总清单").unwrap();
        let id = task.id;
        assert_eq!(workflow.get("qq:99", id), None);
        assert!(workflow.list("qq:99").is_empty());
        assert!(workflow.accept("qq:99", id).is_err());
        assert!(workflow.dispatch("qq:42", id, "test/summarize").is_err());
        workflow.accept("qq:42", id).unwrap();
        assert!(workflow.dispatch("qq:99", id, "test/summarize").is_err());
        workflow.dispatch("qq:42", id, "test/summarize").unwrap();
        assert!(workflow.settle("qq:99", id, true, "one row added").is_err());
        assert!(workflow.settle("qq:42", id, true, "").is_err());
        let failed = workflow
            .settle("qq:42", id, false, "no input rows")
            .unwrap();
        assert_eq!(failed.state, "failed");
        assert!(workflow.settle("qq:42", id, true, "one row added").is_err());
        drop(workflow);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn uncertain_dispatch_cannot_retry_and_can_reconcile_after_restart() {
        let path = path();
        let mut workflow = Workflow::open(&path).unwrap();
        let task = workflow.create("qq:42", "汇总清单").unwrap();
        let id = task.id;
        assert!(workflow.mark_unverified("qq:42", id, "timeout").is_err());
        workflow.accept("qq:42", id).unwrap();
        workflow.dispatch("qq:42", id, "test/summarize").unwrap();
        assert!(workflow.mark_unverified("qq:99", id, "timeout").is_err());
        let unknown = workflow.mark_unverified("qq:42", id, "timeout").unwrap();
        assert_eq!(unknown.state, "unverified");
        drop(workflow);
        let mut workflow = Workflow::open(&path).unwrap();
        assert_eq!(workflow.get("qq:42", id), Some(unknown));
        assert!(workflow.accept("qq:42", id).is_err());
        assert!(workflow.dispatch("qq:42", id, "test/summarize").is_err());
        assert!(
            workflow
                .mark_unverified("qq:42", id, "timeout again")
                .is_err()
        );
        assert!(workflow.settle("qq:99", id, true, "one row added").is_err());
        let settled = workflow
            .settle("qq:42", id, true, "confirmed one row added")
            .unwrap();
        assert_eq!(settled.state, "completed");
        assert!(workflow.settle("qq:42", id, true, "one row added").is_err());
        drop(workflow);
        let workflow = Workflow::open(&path).unwrap();
        assert_eq!(workflow.get("qq:42", id), Some(settled));
        drop(workflow);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn incomplete_tail_is_recovered_before_next_append() {
        let path = path();
        let mut workflow = Workflow::open(&path).unwrap();
        let task = workflow.create("qq:42", "核对清单").unwrap();
        drop(workflow);
        OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"1\tpartial")
            .unwrap();
        let mut workflow = Workflow::open(&path).unwrap();
        let accepted = workflow.accept("qq:42", task.id).unwrap();
        drop(workflow);
        let workflow = Workflow::open(&path).unwrap();
        assert_eq!(workflow.get("qq:42", task.id), Some(accepted));
        drop(workflow);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn owner_chat_request_is_idempotent_across_reopen_without_dispatch() {
        let p = path();
        let mut q = Workflow::open(&p).unwrap();
        let a = q
            .create_pending_once("private:owner", "可见待办", Some("fixture-chat-request-1"))
            .unwrap();
        assert_eq!(a.state, "pending");
        assert!(a.tool.is_none());
        assert!(a.receipt.is_none());
        assert!(
            q.create_pending_once("private:owner", "不同待办", Some("fixture-chat-request-1"))
                .is_err()
        );
        drop(q);
        let mut q = Workflow::open(&p).unwrap();
        let dup = q
            .create_pending_once("private:owner", "可见待办", Some("fixture-chat-request-1"))
            .unwrap();
        assert_eq!(dup.id, a.id);
        assert_eq!(q.list("private:owner").len(), 1);
        assert!(q.list("private:secondary").is_empty());
        drop(q);
        std::fs::remove_file(p).unwrap();
    }
}
