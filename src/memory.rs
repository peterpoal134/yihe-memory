//! Segmented, append-only local journal. Callers must supply an already-authorized
//! scope from trusted identity metadata, never from model or message text.
use std::{
    collections::HashMap,
    fs::OpenOptions,
    io::{BufReader, Read, Seek, SeekFrom, Write},
    path::Path,
};

#[path = "segments.rs"]
pub(crate) mod segments;
const MAGIC: &[u8] = b"YHM1";
const CAPACITY: usize = 16 * 1024 * 1024;
const MAX_RECORDS: usize = 50_000;
const MAX_SCOPE: usize = 128;
const MAX_TEXT: usize = 16 * 1024;
pub const MAX_ARCHIVE_ORIGINAL_BYTES: usize = 64 * 1024;
// JSON can encode one byte as six ASCII bytes (e.g. U+0001). Bound
// the serialized record including metadata separately from the original.
pub const MAX_ARCHIVE_FRAME_TEXT: usize = 6 * MAX_ARCHIVE_ORIGINAL_BYTES + 4096;

pub struct Memory {
    file: segments::Journal,
    retain: bool,
    scopes: HashMap<String, Vec<String>>,
    end: usize,
    count: usize,
    max_frame_text: usize,
    failed: bool,
}
fn scope_valid(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_SCOPE
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'-' | b'_' | b'.'))
}
fn hash(bytes: &[u8]) -> u32 {
    bytes.iter().fold(2166136261u32, |a, &b| {
        (a ^ u32::from(b)).wrapping_mul(16777619)
    })
}
fn io(e: std::io::Error) -> String {
    format!("memory I/O: {e}")
}
fn invalid() -> String {
    "invalid memory journal".into()
}

impl Memory {
    pub(crate) fn serial(&self) -> usize {
        self.count
    }
    /// Copy only committed bytes using the handle that owns the journal lock.
    /// The destination must not already exist.
    pub fn snapshot_to(&mut self, destination: impl AsRef<Path>) -> Result<(), String> {
        if self.failed {
            return Err("memory journal must reopen before snapshot".into());
        }
        let destination = destination.as_ref();
        let start = self.file.stream_position().map_err(io)?;
        let end = self.end as u64;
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
        if restored.is_err() {
            self.failed = true;
        }
        if let Err(error) = result.and(restored.map(|_| ())) {
            return match std::fs::remove_file(destination) {
                Ok(()) => Err(io(error)),
                Err(cleanup) => Err(format!("{}; snapshot cleanup failed: {cleanup}", io(error))),
            };
        }
        Ok(())
    }

    pub fn open(path: impl AsRef<Path>) -> Result<Self, String> {
        Self::open_bounded(path.as_ref(), MAX_TEXT)
    }
    /// Use only for the originals journal, not jobs, settings, or tool traces.
    pub(crate) fn replay_conversations(
        path: impl AsRef<Path>,
        visit: impl FnMut(&str, &str) -> Result<(), String>,
    ) -> Result<Self, String> {
        let mut db = Self::scan(path.as_ref(), MAX_ARCHIVE_FRAME_TEXT, visit)?;
        // The admin projection already owns the decoded originals.
        db.retain = false;
        Ok(db)
    }
    #[cfg(test)]
    pub(crate) fn open_conversations(path: impl AsRef<Path>) -> Result<Self, String> {
        Self::open_bounded(path.as_ref(), MAX_ARCHIVE_FRAME_TEXT)
    }
    fn open_bounded(path: &Path, max_frame_text: usize) -> Result<Self, String> {
        let mut scopes: HashMap<String, Vec<String>> = HashMap::new();
        let mut db = Self::scan(path, max_frame_text, |scope, value| {
            scopes
                .entry(scope.to_owned())
                .or_default()
                .push(value.to_owned());
            Ok(())
        })?;
        db.scopes = scopes;
        Ok(db)
    }

    // Read committed frames under the same exclusive handle used for appends.
    fn scan(
        path: &Path,
        max_frame_text: usize,
        mut visit: impl FnMut(&str, &str) -> Result<(), String>,
    ) -> Result<Self, String> {
        let archive = max_frame_text == MAX_ARCHIVE_FRAME_TEXT;
        let mut file = segments::Journal::load(path, archive).map_err(io)?;
        let mut size = usize::try_from(file.len()).map_err(|_| invalid())?;
        if !archive && size > CAPACITY {
            return Err("memory journal capacity exceeded".into());
        }
        if size == 0 {
            file.write_all(MAGIC).map_err(io)?;
            file.sync_all().map_err(io)?;
            file.rewind().map_err(io)?;
            size = MAGIC.len();
        }
        let mut reader = BufReader::with_capacity(64 * 1024, &mut file);
        let mut magic = [0u8; 4];
        reader.read_exact(&mut magic).map_err(io)?;
        if magic != MAGIC {
            return Err(invalid());
        }
        let (mut end, mut count) = (MAGIC.len(), 0);
        let mut content = Vec::new();
        while let Some((scope, value)) =
            frame(&mut reader, size - end, max_frame_text, &mut content)?
        {
            if !archive && count >= MAX_RECORDS {
                return Err(invalid());
            }
            visit(scope, value)?;
            count += 1;
            end += 8 + content.len();
        }
        drop(reader);
        // Only an incomplete header is unambiguous. A complete header with
        // an oversized declared payload can hide valid later frames. Never
        // silently discard it. Preserve even a short header before recovery.
        if end < size {
            let mut recovery = path.as_os_str().to_owned();
            recovery.push(format!(
                ".partial-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_err(|_| invalid())?
                    .as_nanos()
            ));
            let mut saved = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(Path::new(&recovery))
                .map_err(io)?;
            file.rewind().map_err(io)?;
            let copied =
                std::io::copy(&mut (&mut file).take(size as u64), &mut saved).map_err(io)?;
            if copied != size as u64 || file.len() != copied {
                return Err("memory journal changed during recovery".into());
            }
            saved.sync_all().map_err(io)?;
            file.set_len(end as u64).map_err(io)?;
            file.sync_all().map_err(io)?;
        }
        file.seek(SeekFrom::Start(end as u64)).map_err(io)?;
        Ok(Self {
            file,
            retain: true,
            scopes: HashMap::new(),
            end,
            count,
            max_frame_text,
            failed: false,
        })
    }

    pub fn append(&mut self, scope: &str, text: &str) -> Result<(), String> {
        if !scope_valid(scope) {
            return Err("invalid memory scope".into());
        }
        if text.trim().is_empty() || text.len() > self.max_frame_text {
            return Err("invalid memory text length".into());
        }
        if self.failed {
            return Err("memory journal needs reopening".into());
        }
        let len = 1 + scope.len() + text.len();
        let next = self.end.checked_add(8 + len).ok_or("memory journal full")?;
        if self.max_frame_text != MAX_ARCHIVE_FRAME_TEXT
            && (self.count >= MAX_RECORDS || next > CAPACITY)
        {
            return Err("memory journal full".into());
        }
        let mut frame = Vec::with_capacity(8 + len);
        frame.extend_from_slice(&(len as u32).to_le_bytes());
        frame.extend_from_slice(&[0; 4]);
        frame.push(scope.len() as u8);
        frame.extend_from_slice(scope.as_bytes());
        frame.extend_from_slice(text.as_bytes());
        let checksum = hash(&frame[8..]).to_le_bytes();
        frame[4..8].copy_from_slice(&checksum);
        if let Err(e) = self
            .file
            .write_all(&frame)
            .and_then(|_| self.file.sync_all())
        {
            self.failed = true;
            return Err(io(e));
        }
        if self.retain {
            self.scopes
                .entry(scope.to_owned())
                .or_default()
                .push(text.to_owned());
        }
        self.count += 1;
        self.end += frame.len();
        Ok(())
    }

    /// The exact authorized scope's records, oldest first. Internal indexing
    /// only; public-facing search should remain bounded.
    pub fn records(&self, scope: &str) -> Result<&[String], String> {
        if !scope_valid(scope) {
            return Err("invalid memory scope".into());
        }
        Ok(self.scopes.get(scope).map_or(&[], Vec::as_slice))
    }
    pub fn search(&self, scope: &str, query: &str, limit: usize) -> Result<Vec<String>, String> {
        if !scope_valid(scope) {
            return Err("invalid memory scope".into());
        }
        if query.len() > MAX_TEXT {
            return Err("memory query too long".into());
        }
        let query = query.to_lowercase();
        Ok(self
            .scopes
            .get(scope)
            .into_iter()
            .flatten()
            .rev()
            .filter(|text| query.is_empty() || text.to_lowercase().contains(&query))
            .take(limit.min(100))
            .cloned()
            .collect())
    }
}

fn frame<'a>(
    reader: &mut impl Read,
    remaining: usize,
    max_frame_text: usize,
    content: &'a mut Vec<u8>,
) -> Result<Option<(&'a str, &'a str)>, String> {
    if remaining < 8 {
        return Ok(None);
    }
    let mut header = [0u8; 8];
    reader.read_exact(&mut header).map_err(io)?;
    let len = u32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
    if !(3..=1 + MAX_SCOPE + max_frame_text).contains(&len) {
        return Err(invalid());
    }
    if remaining < 8 + len {
        return Err("incomplete memory frame or damaged length; original unchanged".into());
    }
    content.resize(len, 0);
    reader.read_exact(content).map_err(io)?;
    if hash(content) != u32::from_le_bytes(header[4..].try_into().unwrap()) {
        return Err(invalid());
    }
    let n = content[0] as usize;
    if n + 1 >= len || len - n - 1 > max_frame_text {
        return Err(invalid());
    }
    let scope = std::str::from_utf8(&content[1..1 + n]).map_err(|_| invalid())?;
    if !scope_valid(scope) {
        return Err(invalid());
    }
    let value = std::str::from_utf8(&content[1 + n..]).map_err(|_| invalid())?;
    Ok(Some((scope, value)))
}

#[cfg(test)]
mod tests {
    #[test]
    fn snapshot_from_locked_handle_does_not_replace_or_interrupt_append() {
        let src = fresh();
        let dest = fresh();
        let mut db = Memory::open(&src).unwrap();
        db.append("private:1", "before backup").unwrap();
        db.snapshot_to(&dest).unwrap();
        assert!(db.snapshot_to(&dest).is_err());
        db.append("private:1", "after backup").unwrap();
        assert_eq!(
            db.records("private:1").unwrap(),
            ["before backup", "after backup"]
        );
        assert!(db.records("private:2").unwrap().is_empty());
        assert!(db.records("*").is_err());
        assert_eq!(
            Memory::open(&dest)
                .unwrap()
                .search("private:1", "", 10)
                .unwrap(),
            ["before backup"]
        );
        drop(db);
        assert_eq!(
            Memory::open(&src)
                .unwrap()
                .search("private:1", "", 10)
                .unwrap(),
            ["after backup", "before backup"]
        );
        for p in [src, dest] {
            std::fs::remove_file(p).unwrap();
        }
    }

    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    fn fresh() -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "yihe-memory-{}-{}-{}.test",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ))
    }

    #[test]
    fn segmented_snapshot_roundtrip_and_append_are_lossless() {
        let root = fresh();
        std::fs::create_dir(&root).unwrap();
        let p = root.join("raw");
        let dest = root.join("snap");
        let body = "文".repeat(100_000);
        let mut db = Memory::open_conversations(&p).unwrap();
        db.append("private:owner", "before").unwrap();
        for _ in 0..58 {
            db.append("private:owner", &body).unwrap();
        }
        assert!(root.join("raw.part-00000001").is_file());
        db.snapshot_to(&dest).unwrap();
        db.append("private:owner", "after").unwrap();
        drop(db);
        assert!(Memory::open(&dest).is_err());
        for (name, n) in [(&p, 60), (&dest, 59)] {
            let mut db = Memory::open_conversations(name).unwrap();
            let got = db.records("private:owner").unwrap();
            assert_eq!(got.len(), n);
            assert_eq!(got[0], "before");
            assert!(got[1..59].iter().all(|s| s == &body));
            if n == 60 {
                assert_eq!(got[59], "after")
            }
            db.append("private:owner", "new").unwrap();
            drop(db);
            let mut count = 0;
            Memory::replay_conversations(name, |_, s| {
                count += 1;
                if count > n {
                    assert_eq!(s, "new")
                }
                Ok(())
            })
            .unwrap();
            assert_eq!(count, n + 1);
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn archive_profile_keeps_default_limit_and_old_framing() {
        let p = fresh();
        let dest = fresh();
        let mut old = Memory::open(&p).unwrap();
        old.append("private:owner", "legacy short record").unwrap();
        let big = "中文\t\n\"\\𠮷".repeat(2000);
        assert!(big.len() > 20 * 1024);
        assert!(old.append("private:owner", &big).is_err());
        drop(old);
        let mut archive = Memory::open_conversations(&p).unwrap();
        archive.append("private:owner", &big).unwrap();
        assert!(
            archive
                .append("private:owner", &"x".repeat(MAX_ARCHIVE_FRAME_TEXT + 1))
                .is_err()
        );
        archive.snapshot_to(&dest).unwrap();
        drop(archive);
        let disk = std::fs::read(&p).unwrap();
        assert!(disk.starts_with(MAGIC));
        assert!(Memory::open(&p).is_err());
        assert_eq!(std::fs::read(&p).unwrap(), disk);
        let opened = Memory::open_conversations(&dest).unwrap();
        assert_eq!(
            opened.records("private:owner").unwrap(),
            ["legacy short record", big.as_str()]
        );
        drop(opened);
        for file in [p, dest] {
            std::fs::remove_file(file).unwrap();
        }
    }

    #[test]
    fn persists_and_searches_after_reopen() {
        let p = fresh();
        {
            let mut m = Memory::open(&p).unwrap();
            m.append("private:owner", "草稿 Draft\n步骤").unwrap();
            m.append("private:owner", "草稿 DRAFT 2").unwrap();
        }
        {
            let m = Memory::open(&p).unwrap();
            assert_eq!(
                m.search("private:owner", "dRaFt", 2).unwrap(),
                ["草稿 DRAFT 2", "草稿 Draft\n步骤"]
            );
        }
        std::fs::remove_file(p).unwrap();
    }

    #[test]
    fn scopes_do_not_leak_by_prefix_case_or_wildcard() {
        let p = fresh();
        {
            let mut m = Memory::open(&p).unwrap();
            m.append("private:owner", "owner only").unwrap();
            m.append("private:other", "other only").unwrap();
            assert!(
                m.search("private:owner", "other only", 100)
                    .unwrap()
                    .is_empty()
            );
            assert_eq!(m.search("private:other", "", 100).unwrap(), ["other only"]);
            assert!(m.search("private:Owner", "", 100).unwrap().is_empty());
            assert!(m.search("private", "", 100).unwrap().is_empty());
            assert!(m.search("*", "", 100).is_err());
        }
        std::fs::remove_file(p).unwrap();
    }

    #[test]
    fn second_writer_denied_and_torn_tail_recovered() {
        let p = fresh();
        {
            let mut m = Memory::open(&p).unwrap();
            assert!(Memory::open(&p).is_err());
            m.append("example", "prior").unwrap();
        }
        OpenOptions::new()
            .append(true)
            .open(&p)
            .unwrap()
            .write_all(&[1, 2, 3])
            .unwrap();
        {
            let mut m = Memory::open(&p).unwrap();
            m.append("example", "after recovery").unwrap();
            assert_eq!(
                m.search("example", "", 10).unwrap(),
                ["after recovery", "prior"]
            );
        }
        std::fs::remove_file(p).unwrap();
    }
}

#[cfg(test)]
mod frame_safety {
    use super::*;
    #[test]
    fn incomplete_payload_or_length_damage_never_erases_valid_rows() {
        let dir = std::env::temp_dir().join(format!("yihe-length-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let p = dir.join("notes.data");
        let mut db = Memory::open(&p).unwrap();
        for txt in ["good one", "good two", "do not lose me"] {
            db.append("local", txt).unwrap();
        }
        drop(db);
        let raw = std::fs::read(&p).unwrap();
        // File = magic + (payload length, checksum, payload)*.
        // Check a short/zero/overlarge length in the second frame too.
        let second = MAGIC.len() + 8 + u32::from_le_bytes(raw[4..8].try_into().unwrap()) as usize;
        let n = u32::from_le_bytes(raw[second..second + 4].try_into().unwrap());
        for wrong in [0, n - 1, n + 1, u32::MAX] {
            let mut bad = raw.clone();
            bad[second..second + 4].copy_from_slice(&wrong.to_le_bytes());
            std::fs::write(&p, &bad).unwrap();
            assert!(Memory::open(&p).is_err());
            assert_eq!(std::fs::read(&p).unwrap(), bad);
        }
        let mut inflated = raw.clone();
        inflated[4..8].copy_from_slice(&((raw.len() + 20) as u32).to_le_bytes());
        for b in [&inflated[..], &raw[..raw.len() - 1], &raw[..12]] {
            std::fs::write(&p, b).unwrap();
            assert!(Memory::open(&p).is_err());
            assert_eq!(std::fs::read(&p).unwrap(), b);
        }
        let mut torn = raw.clone();
        torn.extend_from_slice(&[5, 0, 0]);
        std::fs::write(&p, &torn).unwrap();
        let db = Memory::open(&p).unwrap();
        assert_eq!(db.records("local").unwrap().len(), 3);
        drop(db);
        assert_eq!(std::fs::read(&p).unwrap(), raw);
        let backup = std::fs::read_dir(&dir)
            .unwrap()
            .map(|r| r.unwrap().path())
            .find(|q| q != &p)
            .unwrap();
        assert_eq!(std::fs::read(&backup).unwrap(), torn);
        std::fs::remove_file(backup).unwrap();
        std::fs::remove_file(p).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}
