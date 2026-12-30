//! Read only the filtered, single-owner SQLite snapshot created by agents/migrate.py.
//! The original archive is kept separately. Validate provenance again before any writes.
use std::{
    collections::{HashMap, HashSet},
    ffi::{CStr, CString, c_char, c_int, c_void},
    path::Path,
    ptr::{null, null_mut},
};

const ROW: c_int = 100;
const DONE: c_int = 101;
const MAX_ROWS: usize = 250_000;
const MAX_TEXT: usize = 1024 * 1024;
const MAX_BATCH_TEXT: usize = 128 * 1024 * 1024;

#[link(name = "winsqlite3")]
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
    fn sqlite3_step(stmt: *mut c_void) -> c_int;
    fn sqlite3_finalize(stmt: *mut c_void) -> c_int;
    fn sqlite3_bind_text(
        stmt: *mut c_void,
        i: c_int,
        text: *const c_char,
        n: c_int,
        drop: Option<unsafe extern "C" fn(*mut c_void)>,
    ) -> c_int;
    fn sqlite3_column_text(stmt: *mut c_void, i: c_int) -> *const u8;
    fn sqlite3_column_bytes(stmt: *mut c_void, i: c_int) -> c_int;
    fn sqlite3_column_type(stmt: *mut c_void, i: c_int) -> c_int;
    fn sqlite3_column_int64(stmt: *mut c_void, i: c_int) -> i64;
    fn sqlite3_column_double(stmt: *mut c_void, i: c_int) -> f64;
}

#[derive(Debug)]
pub struct LegacyMessage {
    pub db_id: i64,
    pub event_id: String,
    pub conversation_id: String,
    pub role: String,
    pub text: String,
    pub recorded_at: f64,
}
#[derive(Debug, PartialEq, Eq)]
pub enum DocumentKind {
    Summary,
    Fact,
}
#[derive(Debug, PartialEq, Eq)]
pub struct EvidenceSpan {
    pub db_message_id: i64,
    pub start: i64,
    pub end: i64,
}
#[derive(Debug)]
pub struct LegacyDocument {
    pub key: String,
    pub conversation_id: String,
    pub kind: DocumentKind,
    pub role: String,
    pub text: String,
    pub recorded_at: f64,
    pub created_at: f64,
    pub importance: f64,
    pub status: String,
    pub disclosure: String,
    pub pinned: bool,
    pub evidence: Vec<EvidenceSpan>,
    pub dependencies: Vec<i64>,
}
#[derive(Debug, Default)]
pub struct ImportBatch {
    pub messages: Vec<LegacyMessage>,
    pub documents: Vec<LegacyDocument>,
}

struct Db(*mut c_void);
impl Drop for Db {
    fn drop(&mut self) {
        unsafe {
            sqlite3_close(self.0);
        }
    }
}
struct Stmt<'a> {
    raw: *mut c_void,
    _db: &'a Db,
    _args: Vec<CString>,
}
impl Drop for Stmt<'_> {
    fn drop(&mut self) {
        unsafe {
            sqlite3_finalize(self.raw);
        }
    }
}
impl Db {
    fn open(path: &Path, flags: c_int) -> Result<Self, String> {
        let path = CString::new(path.to_str().ok_or("legacy path must be UTF-8")?)
            .map_err(|_| "invalid legacy path")?;
        let mut raw = null_mut();
        let status = unsafe { sqlite3_open_v2(path.as_ptr(), &mut raw, flags, null()) };
        if status != 0 || raw.is_null() {
            if !raw.is_null() {
                unsafe {
                    sqlite3_close(raw);
                }
            }
            return Err(format!("migration snapshot open failed: {status}"));
        }
        Ok(Self(raw))
    }
    fn prepare(&self, sql: &CStr, params: &[&str]) -> Result<Stmt<'_>, String> {
        let args = params
            .iter()
            .map(|s| CString::new(*s).map_err(|_| "invalid legacy binding"))
            .collect::<Result<Vec<_>, _>>()?;
        let mut raw = null_mut();
        let status = unsafe { sqlite3_prepare_v2(self.0, sql.as_ptr(), -1, &mut raw, null_mut()) };
        if status != 0 || raw.is_null() {
            if !raw.is_null() {
                unsafe {
                    sqlite3_finalize(raw);
                }
            }
            return Err(format!("migration snapshot schema mismatch: {status}"));
        }
        let stmt = Stmt {
            raw,
            _db: self,
            _args: args,
        };
        for (i, s) in stmt._args.iter().enumerate() {
            let status =
                unsafe { sqlite3_bind_text(stmt.raw, (i + 1) as c_int, s.as_ptr(), -1, None) };
            if status != 0 {
                return Err("legacy SQLite binding failed".into());
            }
        }
        Ok(stmt)
    }
}
impl Stmt<'_> {
    fn more(&self) -> Result<bool, String> {
        match unsafe { sqlite3_step(self.raw) } {
            ROW => Ok(true),
            DONE => Ok(false),
            e => Err(format!("legacy SQLite read failed: {e}")),
        }
    }
    fn int(&self, i: c_int) -> i64 {
        unsafe { sqlite3_column_int64(self.raw, i) }
    }
    fn number(&self, i: c_int) -> Result<f64, String> {
        let kind = unsafe { sqlite3_column_type(self.raw, i) };
        let v = unsafe { sqlite3_column_double(self.raw, i) };
        if !matches!(kind, 1 | 2) || !v.is_finite() {
            Err("invalid numeric legacy field".into())
        } else {
            Ok(v)
        }
    }
    fn string(&self, i: c_int) -> Result<String, String> {
        let p = unsafe { sqlite3_column_text(self.raw, i) };
        let n = unsafe { sqlite3_column_bytes(self.raw, i) };
        if p.is_null() || n < 0 || (n as usize) > MAX_TEXT {
            return Err("invalid or oversized legacy text field".into());
        }
        let bytes = unsafe { std::slice::from_raw_parts(p, n as usize) };
        Ok(std::str::from_utf8(bytes)
            .map_err(|_| "invalid legacy text encoding")?
            .into())
    }
}

fn bounded_id(value: String) -> Result<String, String> {
    if value.trim().is_empty() || value.len() > 512 || value.chars().any(char::is_control) {
        return Err("迁移会话标识无效".into());
    }
    Ok(value)
}

fn count_bytes(total: &mut usize, body: &str) -> Result<(), String> {
    *total += body.len();
    if *total > MAX_BATCH_TEXT {
        return Err("迁移数据超过单批字节上限".into());
    }
    Ok(())
}

pub(crate) fn owner_snapshot(path: &Path) -> Result<(ImportBatch, String), String> {
    let db = Db::open(path, 1)?;
    // One read transaction and one chronological pass over each input table.
    db.prepare(c"BEGIN", &[])?.more()?;
    let mut batch = ImportBatch::default();
    let mut bank = String::new();
    let mut bytes = 0;
    let messages = db.prepare(
        c"SELECT id,message_id,role,text,recorded_at,owner,conversation_id
          FROM messages ORDER BY recorded_at,id",
        &[],
    )?;
    while messages.more()? {
        if batch.messages.len() >= MAX_ROWS {
            return Err("迁移原话超过单批上限".into());
        }
        let owner = messages.string(5)?;
        if owner.len() != 64
            || !owner.bytes().all(|b| b.is_ascii_hexdigit())
            || (!bank.is_empty() && owner != bank)
        {
            return Err("迁移数据身份不一致".into());
        }
        bank = owner;
        let role = messages.string(2)?;
        if !matches!(role.as_str(), "user" | "assistant") {
            return Err("迁移原话角色无效".into());
        }
        let text = messages.string(3)?;
        count_bytes(&mut bytes, &text)?;
        batch.messages.push(LegacyMessage {
            db_id: messages.int(0),
            event_id: messages.string(1)?,
            role,
            text,
            recorded_at: messages.number(4)?,
            conversation_id: bounded_id(messages.string(6)?)?,
        });
    }
    let sources: HashMap<_, _> = batch
        .messages
        .iter()
        .map(|m| {
            (
                m.db_id,
                (m.conversation_id.as_str(), m.text.chars().count() as i64),
            )
        })
        .collect();
    if sources.is_empty() || sources.len() != batch.messages.len() {
        return Err("原话为空或编号重复".into());
    }
    let docs = db.prepare(
        c"SELECT id,kind,role,text,recorded_at,created_at,importance,status,disclosure,pinned,owner,conversation_id
          FROM documents ORDER BY recorded_at,id", &[])?;
    while docs.more()? {
        if batch.documents.len() >= MAX_ROWS {
            return Err("迁移记忆超过单批上限".into());
        }
        let key = docs.string(0)?;
        let conversation_id = bounded_id(docs.string(11)?)?;
        let status = docs.string(7)?;
        let disclosure = docs.string(8)?;
        if docs.string(10)? != bank || status != "active" || disclosure != "normal" {
            return Err("迁移记忆的归属或披露范围不符".into());
        }
        let kind = match docs.string(1)?.as_str() {
            "summary" => DocumentKind::Summary,
            "fact" => DocumentKind::Fact,
            _ => return Err("迁移记忆类型无效".into()),
        };
        let d = db.prepare(
            c"SELECT message_id FROM document_dependencies WHERE document_id=?1 ORDER BY message_id",
            &[&key])?;
        let mut seen = HashSet::new();
        let mut dependencies = Vec::new();
        while d.more()? {
            let id = d.int(0);
            if dependencies.len() >= 1024
                || !seen.insert(id)
                || sources
                    .get(&id)
                    .is_none_or(|(room, _)| *room != conversation_id)
            {
                return Err("迁移记忆依赖无效或跨会话".into());
            }
            dependencies.push(id);
        }
        let e = db.prepare(
            c"SELECT message_id,start,end FROM document_sources WHERE document_id=?1 ORDER BY message_id,start,end",
            &[&key])?;
        let mut evidence = Vec::new();
        while e.more()? {
            let (db_message_id, start, end) = (e.int(0), e.int(1), e.int(2));
            if evidence.len() >= 1024
                || !seen.contains(&db_message_id)
                || start < 0
                || start >= end
                || end > sources[&db_message_id].1
            {
                return Err("迁移出处核验失败".into());
            }
            evidence.push(EvidenceSpan {
                db_message_id,
                start,
                end,
            });
        }
        if evidence.is_empty() {
            return Err("迁移记忆缺少原话出处".into());
        }
        let text = docs.string(3)?;
        count_bytes(&mut bytes, &text)?;
        batch.documents.push(LegacyDocument {
            key,
            conversation_id,
            kind,
            role: docs.string(2)?,
            text,
            recorded_at: docs.number(4)?,
            created_at: docs.number(5)?,
            importance: docs.number(6)?,
            status,
            disclosure,
            pinned: docs.int(9) != 0,
            evidence,
            dependencies,
        });
    }
    Ok((batch, bank))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn write(path: &Path, statements: &[&CStr]) {
        let db = Db::open(path, 6).unwrap();
        for query in statements {
            assert!(!db.prepare(query, &[]).unwrap().more().unwrap());
        }
    }

    #[test]
    fn owner_snapshot_checks_chronology_scope_and_provenance() {
        let dir = std::env::temp_dir().join(format!(
            "yihe-archive-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        let f = dir.join("filtered.sqlite");
        write(&f, &[
            c"CREATE TABLE messages(id INTEGER PRIMARY KEY,owner,conversation_id,message_id,role,text,recorded_at)",
            c"CREATE TABLE documents(id PRIMARY KEY,owner,conversation_id,kind,role,text,recorded_at,created_at,importance,status,disclosure,pinned)",
            c"CREATE TABLE document_sources(document_id,message_id,start,end)",
            c"CREATE TABLE document_dependencies(document_id,message_id)",
            c"INSERT INTO messages VALUES(1,hex(zeroblob(32)),'a','key','user','带伞',2),(2,hex(zeroblob(32)),'b','key','assistant','雨天',1)",
            c"INSERT INTO documents VALUES('d',hex(zeroblob(32)),'a','fact','user','记得带伞',2,3,.8,'active','normal',1)",
            c"INSERT INTO document_sources VALUES('d',1,0,2)",
            c"INSERT INTO document_dependencies VALUES('d',1)",
        ]);
        let (batch, bank) = owner_snapshot(&f).unwrap();
        assert_eq!(bank, "0".repeat(64));
        assert_eq!(
            batch.messages.iter().map(|m| m.db_id).collect::<Vec<_>>(),
            [2, 1]
        );
        assert_eq!(batch.messages[0].role, "assistant");
        assert_eq!(batch.documents[0].evidence[0].db_message_id, 1);
        for (mutate, restore) in [
            (
                c"UPDATE document_sources SET end=3",
                c"UPDATE document_sources SET end=2",
            ),
            (
                c"UPDATE document_sources SET message_id=2",
                c"UPDATE document_sources SET message_id=1",
            ),
            (
                c"UPDATE document_dependencies SET message_id=2",
                c"UPDATE document_dependencies SET message_id=1",
            ),
            (
                c"UPDATE documents SET disclosure='never_say'",
                c"UPDATE documents SET disclosure='normal'",
            ),
            (
                c"UPDATE documents SET status='archived'",
                c"UPDATE documents SET status='active'",
            ),
            (
                c"UPDATE documents SET owner=replace(hex(zeroblob(32)),'0','1')",
                c"UPDATE documents SET owner=hex(zeroblob(32))",
            ),
            (
                c"UPDATE messages SET owner=replace(hex(zeroblob(32)),'0','1') WHERE id=2",
                c"UPDATE messages SET owner=hex(zeroblob(32))",
            ),
        ] {
            write(&f, &[mutate]);
            assert!(owner_snapshot(&f).is_err());
            write(&f, &[restore]);
            owner_snapshot(&f).unwrap();
        }
        std::fs::remove_file(f).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}
