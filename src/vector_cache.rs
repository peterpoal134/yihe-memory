//! Only numeric local cache keys, normalized f32 vectors and integrity checks.
//! A row can never authorize recall. The caller supplies the current allowed
//! originals and performs the final disclosure check after ranking.
use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    marker::PhantomData,
    path::Path,
    ptr::{null, null_mut},
};
type SqlResult<T> = Result<T, ()>;
#[cfg_attr(windows, link(name = "winsqlite3"))]
#[cfg_attr(not(windows), link(name = "sqlite3"))]
unsafe extern "C" {
    fn sqlite3_open_v2(
        path: *const c_char,
        db: *mut *mut c_void,
        flags: c_int,
        vfs: *const c_char,
    ) -> c_int;
    fn sqlite3_close(db: *mut c_void) -> c_int;
    fn sqlite3_prepare_v2(
        db: *mut c_void,
        sql: *const c_char,
        n: c_int,
        stmt: *mut *mut c_void,
        tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_finalize(stmt: *mut c_void) -> c_int;
    fn sqlite3_bind_int64(stmt: *mut c_void, p: c_int, v: i64) -> c_int;
    fn sqlite3_bind_blob(
        stmt: *mut c_void,
        p: c_int,
        data: *const c_void,
        size: c_int,
        copy: *mut c_void,
    ) -> c_int;
    fn sqlite3_column_int64(stmt: *mut c_void, p: c_int) -> i64;
    fn sqlite3_column_bytes(stmt: *mut c_void, p: c_int) -> c_int;
    fn sqlite3_column_blob(stmt: *mut c_void, p: c_int) -> *const c_void;
    fn sqlite3_step(stmt: *mut c_void) -> c_int;
    fn sqlite3_reset(stmt: *mut c_void) -> c_int;
    fn sqlite3_limit(db: *mut c_void, category: c_int, cap: c_int) -> c_int;
}
struct Db(*mut c_void);
struct Stmt<'a>(*mut c_void, PhantomData<&'a Db>);
impl Drop for Db {
    fn drop(&mut self) {
        unsafe {
            sqlite3_close(self.0);
        }
    }
}
impl Drop for Stmt<'_> {
    fn drop(&mut self) {
        unsafe {
            sqlite3_finalize(self.0);
        }
    }
}
fn ok(rc: c_int) -> SqlResult<()> {
    if rc == 0 { Ok(()) } else { Err(()) }
}
fn regular(path: &Path) -> SqlResult<()> {
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Ok(m) if m.is_file() && !m.file_type().is_symlink() => {
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if m.file_attributes() & 0x400 != 0 {
                    return Err(());
                }
            }
            Ok(())
        }
        _ => Err(()),
    }
}
impl Db {
    fn open(path: &Path) -> SqlResult<Self> {
        regular(path)?;
        for ext in ["sqlite3-journal", "sqlite3-wal", "sqlite3-shm"] {
            regular(&path.with_extension(ext))?;
        }
        let s = CString::new(path.to_str().ok_or(())?).map_err(|_| ())?;
        let mut db = null_mut();
        // READWRITE | CREATE | NOFOLLOW. No URI, custom extensions or shared cache.
        let result = unsafe { sqlite3_open_v2(s.as_ptr(), &mut db, 0x01000006, null()) };
        if db.is_null() {
            return Err(());
        }
        let db = Self(db);
        ok(result)?;
        unsafe {
            sqlite3_limit(db.0, 0, 128 * 1024);
        }
        db.exec(c"PRAGMA trusted_schema=OFF")?;
        db.exec(c"PRAGMA cache_size=-512")?;
        db.exec(c"PRAGMA synchronous=NORMAL")?;
        db.exec(c"CREATE TABLE IF NOT EXISTS vec_v1 (scope INTEGER, id INTEGER, model INTEGER NOT NULL, revision INTEGER NOT NULL, checksum INTEGER NOT NULL, value BLOB NOT NULL, PRIMARY KEY(scope,id)) WITHOUT ROWID")?;
        Ok(db)
    }
    fn prepare(&self, sql: &CStr) -> SqlResult<Stmt<'_>> {
        let mut stmt = null_mut();
        ok(unsafe { sqlite3_prepare_v2(self.0, sql.as_ptr(), -1, &mut stmt, null_mut()) })?;
        if stmt.is_null() {
            return Err(());
        }
        Ok(Stmt(stmt, PhantomData))
    }
    fn exec(&self, sql: &CStr) -> SqlResult<()> {
        let mut s = self.prepare(sql)?;
        while s.next()? {}
        Ok(())
    }
}
impl Stmt<'_> {
    fn bind(&mut self, values: &[u64]) -> SqlResult<()> {
        ok(unsafe { sqlite3_reset(self.0) })?;
        for (i, v) in values.iter().enumerate() {
            ok(unsafe { sqlite3_bind_int64(self.0, (i + 1) as i32, *v as i64) })?;
        }
        Ok(())
    }
    fn blob(&mut self, value: &[u8]) -> SqlResult<()> {
        let len = i32::try_from(value.len()).map_err(|_| ())?;
        // SQLITE_TRANSIENT copies the slice before the binding call returns.
        ok(unsafe {
            sqlite3_bind_blob(
                self.0,
                6,
                value.as_ptr().cast(),
                len,
                (-1isize) as *mut c_void,
            )
        })
    }
    fn next(&mut self) -> SqlResult<bool> {
        match unsafe { sqlite3_step(self.0) } {
            100 => Ok(true),
            101 => Ok(false),
            _ => Err(()),
        }
    }
    fn key(&self, i: i32) -> u64 {
        unsafe { sqlite3_column_int64(self.0, i) as u64 }
    }
    fn vector(&self, n: usize) -> Option<&[u8]> {
        let ptr = unsafe { sqlite3_column_blob(self.0, 4) };
        let len = unsafe { sqlite3_column_bytes(self.0, 4) };
        if ptr.is_null() || len <= 0 || len as usize != n {
            return None;
        }
        // Borrowing the statement prevents step/reset/finalize while the slice is live.
        Some(unsafe { std::slice::from_raw_parts(ptr.cast(), n) })
    }
}
use super::{MAX_DIMENSIONS, ScopeIndex};
use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
};
type Corpus<'a> = HashMap<u64, (&'a str, u64)>;
fn stamp(t: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    t.hash(&mut h);
    h.finish()
}
#[derive(Clone, Copy)]
pub(super) struct Identity {
    pub model: u64,
    pub dim: usize,
}
impl Identity {
    pub fn probe(name: &str, v: &[f32]) -> Self {
        let bits = v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        Self {
            model: stamp(("bge-normalized-f32-v1", name, bits)),
            dim: v.len(),
        }
    }
}
fn unpack(s: &Stmt<'_>, ns: u64, key: Identity, allowed: &Corpus<'_>) -> Option<(u64, Vec<f32>)> {
    let id = s.key(0);
    let rev = s.key(2);
    if key.dim == 0
        || key.dim > MAX_DIMENSIONS
        || s.key(1) != key.model
        || allowed.get(&id)?.1 != rev
    {
        return None;
    }
    let raw = s.vector(4 * key.dim)?;
    if stamp((ns, id, key.model, rev, raw)) != s.key(3) {
        return None;
    }
    let v = raw
        .as_chunks::<4>()
        .0
        .iter()
        .map(|x| f32::from_le_bytes([x[0], x[1], x[2], x[3]]))
        .collect::<Vec<_>>();
    let length = v.iter().map(|&x| x as f64 * x as f64).sum::<f64>();
    ((length - 1.0).abs() < 1e-4).then_some((rev, v))
}
fn purge(db: &Db, ns: u64, ids: &[u64]) -> SqlResult<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let mut s = db.prepare(c"DELETE FROM vec_v1 WHERE scope=?1 AND id=?2")?;
    for id in ids {
        s.bind(&[ns, *id])?;
        s.next()?;
    }
    Ok(())
}
fn restore(
    path: &Path,
    ns: u64,
    key: Identity,
    allowed: &Corpus<'_>,
    state: &mut ScopeIndex,
) -> SqlResult<()> {
    let db = Db::open(path)?;
    let mut stale = Vec::new();
    let mut stmt =
        db.prepare(c"SELECT id,model,revision,checksum,value FROM vec_v1 WHERE scope=?1")?;
    stmt.bind(&[ns])?;
    while stmt.next()? {
        let id = stmt.key(0);
        if let Some((rev, v)) = unpack(&stmt, ns, key, allowed) {
            if let std::collections::hash_map::Entry::Vacant(entry) = state.rows.entry(id) {
                entry.insert(state.pages.insert(id, rev, &v).map_err(|_| ())?);
                state.hits += 1;
            }
        } else {
            stale.push(id);
            // Purge obsolete rows transactionally after the read cursor closes.
        }
    }
    drop(stmt);
    if state.pages.finish().is_err() {
        state.pages = super::pages::Pages::default();
        state.rows.clear();
        state.hits = 0;
        return Err(());
    }
    if !stale.is_empty() {
        db.exec(c"BEGIN IMMEDIATE")?;
        purge(&db, ns, &stale)?;
        db.exec(c"COMMIT")?;
    }
    Ok(())
}
fn update(
    path: &Path,
    ns: u64,
    key: Identity,
    stale: &[u64],
    fresh: &[(u64, u64, &[f32])],
) -> SqlResult<()> {
    let db = Db::open(path)?;
    db.exec(c"BEGIN IMMEDIATE")?;
    purge(&db, ns, stale)?;
    if !fresh.is_empty() {
        let mut stmt=db.prepare(c"INSERT OR REPLACE INTO vec_v1(scope,id,model,revision,checksum,value) VALUES(?1,?2,?3,?4,?5,?6)")?;
        for &(id, rev, v) in fresh {
            if v.len() != key.dim || v.len() > MAX_DIMENSIONS {
                return Err(());
            }
            let buf = v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>();
            stmt.bind(&[
                ns,
                id,
                key.model,
                rev,
                stamp((ns, id, key.model, rev, buf.as_slice())),
            ])?;
            stmt.blob(&buf)?;
            stmt.next()?;
        }
    }
    db.exec(c"COMMIT")
}

use super::SemanticIndex;
use std::{
    fs,
    io::Write,
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock, RwLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Instant,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Hybrid,
    Temp,
    Low,
}
impl Mode {
    fn text(self) -> &'static str {
        match self {
            Self::Hybrid => "sqlite",
            Self::Low => "low",
            Self::Temp => "temporary",
        }
    }
    fn parse(w: &str) -> Option<Self> {
        match w {
            "sqlite" => Some(Self::Hybrid),
            "low" => Some(Self::Low),
            "temporary" => Some(Self::Temp),
            _ => None,
        }
    }
    pub fn hot(self) -> usize {
        match self {
            Self::Hybrid => 16 * 1024 * 1024,
            Self::Low => 64 * 1024,
            Self::Temp => 4 * 1024 * 1024,
        }
    }
}
const PREF: &str = "retrieval-v1.conf";
const CACHE: &str = "semantic-cache-v1.sqlite3";
#[cfg(any(windows, test))]
fn worth_reading(len: u64, rows: usize, dim: usize) -> bool {
    // Skip tiny caches and files dominated by unrelated scopes. Bound I/O
    // even for a sparse or unexpectedly large file. Low mode never prefetches.
    (16 * 1024 * 1024..=8u64 * 1024 * 1024 * 1024).contains(&len)
        && rows >= 4096
        && (1..=MAX_DIMENSIONS).contains(&dim)
        && len <= (rows as u64).saturating_mul(dim as u64).saturating_mul(16)
}
#[cfg(test)]
#[test]
fn read_ahead_budget_scales_with_eligible_rows_and_is_capped() {
    assert!(worth_reading(4681154560, 1_000_000, 1024));
    assert!(worth_reading(468119552, 100_000, 1024));
    assert!(!worth_reading(4681154560, 4200, 1024));
    assert!(!worth_reading(1024, 5000, 1024));
    assert!(!worth_reading(u64::MAX, usize::MAX, 1024));
    assert!(!worth_reading(20 * 1024 * 1024, 4096, 0));
}
pub(super) struct Run {
    pub enabled: bool,
    pub mode: Mode,
    pub active: AtomicBool,
    pub serial: usize,
    root: Option<PathBuf>,
    identity: OnceLock<Identity>,
    prefetched: AtomicBool,
    failed: AtomicBool,
    probe_after: Mutex<Option<Instant>>,
}
impl Run {
    fn new(root: Option<PathBuf>, enabled: bool, mode: Mode, serial: usize) -> Self {
        Self {
            enabled,
            mode,
            serial,
            root,
            active: AtomicBool::new(true),
            identity: OnceLock::new(),
            prefetched: AtomicBool::new(false),
            failed: AtomicBool::new(false),
            probe_after: Mutex::new(None),
        }
    }
    pub fn current(&self) -> bool {
        self.enabled && self.active.load(Ordering::Acquire)
    }
    pub fn persistent(&self) -> bool {
        self.mode != Mode::Temp && self.root.is_some() && !self.failed.load(Ordering::Acquire)
    }
    // Large blobs frequently live on SQLite overflow pages. On a cold file,
    // walking the B-tree one 4 KiB read at a time can dominate startup.
    // Best-effort cached sequential reads only, independent of DB validation.
    // Never hold a copy of the file or follow a redirected cache path.
    fn read_ahead(&self, path: &Path, rows: usize, key: Identity) {
        #[cfg(windows)]
        {
            use std::io::Read;
            use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
            if self.mode != Mode::Hybrid
                || rows < 4096
                || !self.current()
                || self.prefetched.load(Ordering::Acquire)
                || regular(path).is_err()
            {
                return;
            }
            let Ok(mut f) = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(0x00200000) // FILE_FLAG_OPEN_REPARSE_POINT
                .open(path)
            else {
                return;
            };
            let Ok(meta) = f.metadata() else { return };
            if !meta.is_file() || meta.file_attributes() & 0x400 != 0 {
                return;
            }
            let len = meta.len();
            if !worth_reading(len, rows, key.dim) || self.prefetched.swap(true, Ordering::AcqRel) {
                return;
            }
            let start = Instant::now();
            let mut buf = vec![0u8; 1024 * 1024];
            let mut left = len;
            while left > 0 && self.current() && start.elapsed() < std::time::Duration::from_secs(5)
            {
                let n = left.min(buf.len() as u64) as usize;
                match f.read(&mut buf[..n]) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => left -= read as u64,
                }
            }
        }
        #[cfg(not(windows))]
        let _ = (path, rows, key, self.prefetched.load(Ordering::Relaxed));
    }
    pub fn pending(&self) -> bool {
        self.persistent() && self.identity.get().is_none()
    }
    pub fn calibrate(&self, p: super::Provider<'_>) -> bool {
        if !self.pending() {
            return true;
        }
        // Multiple warmers use one lane. Back off across all scopes when a
        // local service is still starting. A broken provider must not busy-loop.
        {
            let mut next = self.probe_after.lock().unwrap_or_else(|e| e.into_inner());
            if next.is_some_and(|t| t > Instant::now()) {
                return false;
            }
            *next = Some(Instant::now() + std::time::Duration::from_secs(20));
        }
        // A fixed, non-user probe detects changed weights under a reused model
        // name and avoids treating a randomly assigned local port as a new model.
        let Ok(v) = super::embed(
            p.addr,
            p.model,
            &["语义索引版本校验 · Memory index v1"],
            p.timeout,
        ) else {
            return false;
        };
        let Some(v) = v.into_iter().next().and_then(super::unit) else {
            return false;
        };
        let _ = self.identity.set(Identity::probe(p.model, &v));
        self.current()
    }
    pub fn invalid_dimension(&self, dim: usize) -> bool {
        self.persistent() && self.identity.get().is_some_and(|k| k.dim != dim)
    }
    pub fn bad(&self) {
        self.failed.store(true, Ordering::Release)
    }
    fn save(&self) -> Result<(), String> {
        let root = self.root.as_ref().ok_or("未设置数据目录")?;
        let path = root.join(PREF);
        regular(&path).map_err(|_| "检索配置路径不可用")?;
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let tmp = root.join(format!("retrieval-{}-{nonce}.new", std::process::id()));
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|_| "无法创建临时配置")?;
        let out = writeln!(
            f,
            "{} {} {}",
            if self.enabled { "hybrid" } else { "lexical" },
            self.mode.text(),
            self.serial
        )
        .and_then(|_| f.sync_all());
        drop(f);
        if out.and_then(|_| fs::rename(&tmp, &path)).is_err() {
            let _ = fs::remove_file(&tmp);
            return Err("保存失败，原设置未变".into());
        }
        Ok(())
    }
}

pub(super) struct Control {
    run: RwLock<Arc<Run>>,
    gate: Mutex<()>,
    epoch: AtomicUsize,
}
impl Default for Control {
    fn default() -> Self {
        Self::from(Run::new(None, true, Mode::Temp, 0))
    }
}
impl Control {
    fn from(run: Run) -> Self {
        Self {
            epoch: AtomicUsize::new(run.serial),
            run: RwLock::new(Arc::new(run)),
            gate: Mutex::new(()),
        }
    }
    pub fn current(&self) -> Arc<Run> {
        self.run.read().unwrap_or_else(|e| e.into_inner()).clone()
    }
    fn load(root: &Path) -> Self {
        let path = root.join(PREF);
        let parse = || -> Option<(bool, Mode, usize)> {
            regular(&path).ok()?;
            if fs::metadata(&path).ok()?.len() > 80 {
                return None;
            }
            let content = fs::read_to_string(&path).ok()?;
            let fields = content.split_whitespace().collect::<Vec<_>>();
            let [search, store, n] = fields.as_slice() else {
                return None;
            };
            let enabled = match *search {
                "hybrid" => true,
                "lexical" => false,
                _ => return None,
            };
            Some((enabled, Mode::parse(store)?, n.parse().ok()?))
        };
        let (on, mode, serial) = parse().unwrap_or_else(|| {
            if matches!(path.try_exists(), Ok(false)) {
                (true, Mode::Hybrid, 1)
            } else {
                (false, Mode::Temp, 1)
            }
        });
        Self::from(Run::new(Some(root.into()), on, mode, serial))
    }
    // Database operations are serialized; never hold this lock during a model
    // call. Advancing the generation makes any in-flight old batch disposable.
    fn operate(&self, r: &Run, f: impl FnOnce(&Path, Identity) -> SqlResult<()>) {
        if !r.persistent() {
            return;
        }
        let (Some(root), Some(tag)) = (&r.root, r.identity.get()) else {
            return;
        };
        let Ok(_guard) = self.gate.lock() else {
            r.bad();
            return;
        };
        if !r.current() || !r.persistent() {
            return;
        }
        if f(&root.join(CACHE), *tag).is_err() {
            r.bad()
        }
    }
    pub fn open_scope(&self, r: &Run, scope: &str, allowed: &Corpus<'_>, state: &mut ScopeIndex) {
        let ns = stamp(scope);
        let start = Instant::now();
        state.total = allowed.len();
        if !state.opened {
            state.opened = true;
            state.pages.limit = r.mode.hot();
            state.initial = allowed.len();
            self.operate(r, |path, key| {
                if !path.exists() && allowed.is_empty() {
                    return Ok(());
                }
                r.read_ahead(path, allowed.len(), key);
                restore(path, ns, key, allowed, state)
            });
            state.load_us = start.elapsed().as_micros();
        }
        let stale = state
            .rows
            .iter()
            .filter_map(|(id, e)| {
                if allowed.get(id).is_some_and(|v| v.1 == e.fingerprint) {
                    None
                } else {
                    Some(*id)
                }
            })
            .collect::<Vec<_>>();
        if !stale.is_empty() {
            self.operate(r, |p, key| update(p, ns, key, &stale, &[]))
        }
        state.pages.purge(&mut state.rows, allowed);
        state.pages.limit = r.mode.hot();
    }
    pub fn append(&self, r: &Run, scope: &str, batch: &[(u64, u64, &[f32])]) {
        if !batch.is_empty() {
            self.operate(r, |p, tag| update(p, stamp(scope), tag, &[], batch))
        }
    }
}
impl SemanticIndex {
    pub fn installed(root: &Path) -> Self {
        Self {
            cache: Control::load(root),
            ..Default::default()
        }
    }
    pub fn enabled(&self) -> bool {
        self.cache.current().enabled
    }
    pub fn generation(&self) -> usize {
        self.cache.epoch.load(Ordering::Acquire)
    }
    pub fn configure(&self, fields: &crate::admin::Fields) -> Result<(), String> {
        let get = |k: &str| fields.get(k).map(String::as_str).unwrap_or("");
        let enabled = match get("search") {
            "hybrid" => true,
            "lexical" => false,
            _ => return Err("请选择检索方式".into()),
        };
        let mode = Mode::parse(get("storage")).ok_or("请选择存储方式")?;
        let reset = match get("action") {
            "apply" => false,
            "rebuild" => true,
            _ => return Err("未知操作".into()),
        };
        if fields.len() != 4 {
            return Err("设置参数无效".into());
        }
        let mut map = self.inner.lock().map_err(|_| "索引暂不可用")?;
        let _gate = self.cache.gate.lock().map_err(|_| "存储暂不可用")?;
        let mut current = self.cache.run.write().map_err(|_| "配置暂不可用")?;
        if get("rev").parse::<usize>().ok() != Some(current.serial) {
            return Err("设置已变化，请刷新后再试".into());
        }
        if reset
            && (!current.enabled || current.mode == Mode::Temp || current.mode != mode || !enabled)
        {
            return Err("请先应用混合检索和 SQLite 存储".into());
        }
        if !reset
            && enabled == current.enabled
            && mode == current.mode
            && !current.failed.load(Ordering::Acquire)
        {
            return Ok(());
        }
        let fresh = Run::new(
            current.root.clone(),
            enabled,
            mode,
            current.serial.checked_add(1).ok_or("配置版本无效")?,
        );
        if reset {
            let p = current.root.as_ref().ok_or("缺少目录")?.join(CACHE);
            regular(&p).map_err(|_| "缓存不是普通文件")?;
            for ext in ["sqlite3-journal", "sqlite3-wal", "sqlite3-shm"] {
                if p.with_extension(ext).try_exists().unwrap_or(true) {
                    return Err("缓存仍在使用，请稍后重试".into());
                }
            }
            if p.exists() {
                fs::remove_file(&p).map_err(|_| "缓存被占用，未能重建")?
            }
        }
        fresh.save()?;
        current.active.store(false, Ordering::Release);
        *current = Arc::new(fresh);
        map.clear();
        self.cache.epoch.store(current.serial, Ordering::Release);
        Ok(())
    }
}

impl SemanticIndex {
    pub fn panel(&self, ready: bool, provider: bool, saved: bool, scope: &str) -> String {
        use std::fmt::Write;
        let mut total = 0;
        let mut hot = 0;
        let mut hints = 0;
        let mut indexed = 0;
        let mut hits = 0;
        let mut initial = 0;
        let mut us = 0;
        let mut busy = false;
        let mut populated = 0;
        let mut sections = String::new();
        let map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let r = self.cache.current();
        let mut counters = [(0usize, 0usize); 3];
        for (k, v) in map.iter() {
            if let Ok(state) = v.try_lock() {
                busy |= state.busy;
                hot += state.pages.hot_bytes();
                hints += state.pages.hint_bytes();
                total += state.total;
                indexed += state.rows.len();
                hits += state.hits;
                initial += state.initial;
                us += state.load_us;
                populated += state.generated;
                let slot = if k.scope.ends_with(":qq-originals") {
                    0
                } else if k.scope.ends_with(":raw") {
                    1
                } else {
                    2
                };
                counters[slot].0 += state.rows.len();
                counters[slot].1 += state.total;
            } else {
                busy = true
            }
        }
        drop(map);
        if hints > 0 {
            let _ = write!(
                sections,
                "<div>向量候选索引 {:.1} MiB · 原向量复核</div>",
                hints as f64 / 1048576.0
            );
        }
        for (label, (n, all)) in ["本人会话原话", "可检索原文", "已审核知识"]
            .into_iter()
            .zip(counters)
        {
            if all > 0 {
                let _ = write!(
                    sections,
                    "<div class=\"index-line\"><span>{label}</span><progress value=\"{n}\" max=\"{all}\"></progress><b>{n} / {all}</b></div>"
                );
            }
        }
        let status = if !r.enabled {
            "关键词检索已启用，已暂停语义查询与建索引"
        } else if !provider {
            "未配置向量服务，当前使用关键词"
        } else if !ready {
            "向量服务未就绪，当前使用关键词"
        } else if r.failed.load(Ordering::Acquire) {
            "缓存不可用，已退回临时索引。可重新应用或重建缓存"
        } else if busy || indexed < total {
            "正在更新，已完成部分可检索"
        } else if total == 0 {
            "服务已就绪，正在等待可索引的原文"
        } else {
            "当前已扫描的索引均已就绪"
        };
        let mut choices = String::new();
        for (key, label) in [
            ("sqlite", "SQLite + 内存（推荐）"),
            ("temporary", "临时索引"),
            ("low", "低内存 · SQLite 分页"),
        ] {
            let _ = write!(
                choices,
                "<option value=\"{key}\" {}>{label}</option>",
                if key == r.mode.text() { "selected" } else { "" }
            );
        }
        let file = r
            .root
            .as_ref()
            .and_then(|p| fs::metadata(p.join(CACHE)).ok())
            .map_or(0, |m| m.len());
        let pct = if initial == 0 || r.mode == Mode::Temp {
            "—".into()
        } else {
            format!("{:.1}%", 100. * hits as f64 / initial as f64)
        };
        let mut body = format!(
            r#"<section class="ix-settings"><div class="ix-head"><h2>检索方式</h2><a href="/recall?scope={scope}">返回查询</a><span class="badge">{}</span></div>
    <form class="ix-form" method="post" action="/retrieval?scope={scope}">
    <input type="hidden" name="rev" value="{}">
    <label>召回方式<select name="search"><option value="hybrid" {}>混合检索（推荐）</option><option value="lexical" {}>仅关键词</option></select></label>
    <label>向量存储<select name="storage">{}</select></label>
    <button type="submit" name="action" value="apply">应用设置</button></form>
    <p class="muted">设置仅在本机保存，应用后即时生效。关闭语义检索仍保留原话核对和同义词匹配。</p></section>
    <section><div class="ix-head"><h2>索引状态</h2><a href="/retrieval?scope={scope}">刷新状态</a></div>
    <p role="status">{status}</p>
    <div class="ix-grid">
    <div>已加载 / 总数<strong>{indexed} / {total}</strong></div><div>待计算<strong>{}</strong></div>
    <div>启动命中率<strong>{pct}</strong></div><div>缓存复用<strong>{hits}</strong></div>
    <div>新算向量<strong>{populated}</strong></div><div>读取用时<strong>{:.1} ms</strong></div>
    <div>向量内存<strong>{:.2} MiB</strong></div><div>缓存文件<strong>{:.2} MiB</strong></div></div>
    {sections}<p class="muted">按当前模式下已扫描的索引项统计。同一条原话可进入不同索引。启动命中率按首次扫描的有效条目计算。读取时间不含模型启动和推理，内存只计常驻向量。</p></section>"#,
            if saved {
                "设置已应用"
            } else if r.enabled {
                "混合检索"
            } else {
                "仅关键词"
            },
            r.serial,
            if r.enabled { "selected" } else { "" },
            if !r.enabled { "selected" } else { "" },
            choices,
            total.saturating_sub(indexed),
            us as f64 / 1000.,
            hot as f64 / 1048576.,
            file as f64 / 1048576.
        );
        body.push_str("<section><h2>本机缓存</h2><p>SQLite 保存可重建的向量。低内存模式按页读取，临时模式不会读写已有缓存。模型变化、内容更正和撤回会在索引更新时复核。</p><p>切换到关键词会释放当前索引，已加载的独立模型服务可能仍占内存。恢复混合模式后自动进行校验。</p>");
        if r.enabled && r.mode != Mode::Temp {
            let _ = write!(
                body,
                r#"<details><summary>重建向量缓存</summary><p>只清除本机向量缓存，保留全部原文和历史记录。重建期间继续使用关键词。</p>
        <form method="post" action="/retrieval?scope={scope}"><input type="hidden" name="rev" value="{}"><input type="hidden" name="search" value="hybrid"><input type="hidden" name="storage" value="{}"><button name="action" value="rebuild">确认重建缓存</button></form></details>"#,
                r.serial,
                r.mode.text()
            );
        }
        body.push_str("</section>");
        crate::admin::page_shell(
            "INDEX",
            "检索与索引",
            "选择检索方式，查看本机缓存的加载和重建进度。",
            &body,
            scope,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Home(PathBuf);
    impl Home {
        fn make() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "yihe-cache-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
        fn start(&self, probe: &[f32]) -> (SemanticIndex, Arc<Run>) {
            let i = SemanticIndex::installed(&self.0);
            let r = i.cache.current();
            assert!(r.identity.set(Identity::probe("local", probe)).is_ok());
            (i, r)
        }
    }
    impl Drop for Home {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn settings(number: usize, search: &str, storage: &str, action: &str) -> crate::admin::Fields {
        [
            ("rev", number.to_string()),
            ("search", search.into()),
            ("storage", storage.into()),
            ("action", action.into()),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect()
    }
    #[test]
    fn only_current_authorized_unchanged_vectors_can_return() {
        let home = Home::make();
        let a = &[1., 0.][..];
        let b = &[0., 1.][..];
        let (i, r) = home.start(a);
        let key = home.0.join(CACHE);
        assert!(r.enabled && r.mode == Mode::Hybrid);
        i.cache
            .append(&r, "a", &[(1, 11, a), (2, 22, b), (3, 33, a)]);
        i.cache.append(&r, "b", &[(1, 11, b)]);
        let (i, r) = home.start(a);
        let allowed = HashMap::from([(1, ("one", 11)), (3, ("edited", 34))]);
        let mut s = ScopeIndex::default();
        i.cache.open_scope(&r, "a", &allowed, &mut s);
        assert_eq!((s.rows.len(), s.hits), (1, 1));
        assert_eq!(s.pages.rank(a, 0.9, 2).unwrap()[0].0, 1);
        let mut other = ScopeIndex::default();
        i.cache.open_scope(&r, "b", &allowed, &mut other);
        assert!(other.pages.rank(a, 0.9, 2).unwrap().is_empty());
        let mut again = ScopeIndex::default();
        i.cache.open_scope(
            &r,
            "a",
            &HashMap::from([(2, ("two", 22)), (3, ("three", 33))]),
            &mut again,
        );
        assert_eq!(again.hits, 0);
        i.cache.append(&r, "a", &[(1, 11, a)]);
        let (i, r) = home.start(b);
        let mut mismatch = ScopeIndex::default();
        i.cache.open_scope(&r, "a", &allowed, &mut mismatch);
        assert_eq!(mismatch.hits, 0);
        i.cache.append(&r, "a", &[(1, 11, b)]);
        Db::open(&key)
            .unwrap()
            .exec(c"UPDATE vec_v1 SET value=zeroblob(8)")
            .unwrap();
        let mut bad = ScopeIndex::default();
        i.cache.open_scope(&r, "a", &allowed, &mut bad);
        assert_eq!(bad.hits, 0);
        assert!(r.persistent());
    }
    #[test]
    fn mode_reload_generation_barrier_and_damaged_db_preserve_originals() {
        let home = Home::make();
        let original = home.0.join("conversations.data");
        fs::write(&original, b"unchanged").unwrap();
        let (i, r) = home.start(&[1., 0.]);
        let cfg = settings(1, "lexical", "temporary", "apply");
        i.configure(&cfg).unwrap();
        assert!(i.configure(&cfg).is_err());
        i.cache.append(&r, "a", &[(1, 11, &[1., 0.])]);
        let file = home.0.join(CACHE);
        assert!(!r.current() && !file.exists());
        let (i, r) = home.start(&[1., 0.]);
        assert!(!i.enabled() && r.mode == Mode::Temp);
        i.configure(&settings(2, "hybrid", "temporary", "apply"))
            .unwrap();
        i.cache
            .append(&i.cache.current(), "a", &[(1, 11, &[1., 0.])]);
        assert!(!file.exists());
        i.configure(&settings(3, "hybrid", "sqlite", "apply"))
            .unwrap();
        fs::write(&file, b"incomplete db").unwrap();
        let (i, r) = home.start(&[1., 0.]);
        let mut s = ScopeIndex::default();
        i.cache
            .open_scope(&r, "a", &HashMap::from([(1, ("one", 11))]), &mut s);
        assert!(!r.persistent() && r.current() && s.hits == 0);
        assert_eq!(fs::read(&file).unwrap(), b"incomplete db");
        i.configure(&settings(4, "hybrid", "sqlite", "rebuild"))
            .unwrap();
        assert!(!file.exists());
        assert_eq!(fs::read(original).unwrap(), b"unchanged");
    }
    #[test]
    fn low_memory_pages_rank_cold_entries_and_do_not_duplicate() {
        let home = Home::make();
        let mut a = vec![0.; 1024];
        a[0] = 1.;
        let mut b = vec![0.; 1024];
        b[1023] = 1.;
        let (i, r) = home.start(&a);
        let batch: Vec<_> = (1..=1250)
            .map(|n| (n, n + 10, if n == 1120 { &b[..] } else { &a[..] }))
            .collect();
        let allowed: Corpus = (1..=1250).map(|n| (n, ("authorized", n + 10))).collect();
        i.cache.append(&r, "scope", &batch);
        i.configure(&settings(1, "hybrid", "low", "apply")).unwrap();
        let (i, r) = home.start(&a);
        let mut s = ScopeIndex::default();
        i.cache.open_scope(&r, "scope", &allowed, &mut s);
        assert_eq!(s.hits, 1250);
        i.cache.open_scope(&r, "scope", &allowed, &mut s);
        assert_eq!(s.hits, 1250);
        assert!(s.pages.spilled() && s.pages.hot_bytes() <= 65536);
        assert_eq!(s.pages.rank(&b, 0.9, 1).unwrap()[0].0, 1120);
        let mut allowed = allowed;
        allowed.remove(&1120);
        i.cache.open_scope(&r, "scope", &allowed, &mut s);
        assert!(s.pages.rank(&b, 0.9, 1).unwrap().is_empty());
    }
}
