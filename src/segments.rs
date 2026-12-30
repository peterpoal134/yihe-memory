//! A single logical append stream. Existing data remains segment zero.
//! Rotation is at a record boundary. Commit successor header, sync it, then
//! sync its identical predecessor trailer before exposing the first record.
//! Missing or substituted segments are an error, never an empty new history.
//! Ordinary snapshots read through this view and remain single-file YHM1/YHK1.
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

const LIMIT: u64 = 16 * 1024 * 1024;
const MARK: &[u8; 8] = b"\xffYHSEG2\xfe";
const LINK: usize = 40;
type Link = [u8; LINK];
struct Part {
    file: File,
    start: u64,
    end: u64,
    prefix: u64,
}
pub(crate) struct Journal {
    parts: Vec<Part>,
    path: PathBuf,
    pos: u64,
    limit: Option<u64>,
    pending_successor: bool,
}
fn bad() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "incomplete or inconsistent journal segment chain",
    )
}
fn named(p: &Path, n: usize) -> PathBuf {
    let mut s = p.as_os_str().to_os_string();
    s.push(format!(".part-{n:08}"));
    s.into()
}
fn open(p: &Path, create: bool, exclusive: bool) -> io::Result<File> {
    if let Ok(m) = fs::symlink_metadata(p)
        && !m.file_type().is_file()
    {
        return Err(bad());
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .truncate(false)
        .create(create)
        .create_new(exclusive)
        .open(p)?;
    file.try_lock()
        .map_err(|e| io::Error::other(format!("journal unavailable: {e}")))?;
    Ok(file)
}
fn metadata(link: &Link) -> (u64, u64) {
    (
        u64::from_le_bytes(link[8..16].try_into().unwrap()),
        u64::from_le_bytes(link[16..24].try_into().unwrap()),
    )
}
fn read_link(f: &mut File, at: u64) -> io::Result<Link> {
    f.seek(SeekFrom::Start(at))?;
    let mut mark = [0; LINK];
    f.read_exact(&mut mark)?;
    Ok(mark)
}
impl Journal {
    pub(crate) fn load(path: &Path, segment: bool) -> io::Result<Self> {
        let mut pending_successor = false;
        let mut parts = Vec::new();
        let mut expected: Option<Link> = None;
        let mut start = 0u64;
        let mut name = path.to_owned();
        // Even when segment zero and the first continuation are both
        // missing, later numbered parts must not be mistaken for a new DB.
        let highest = if segment {
            let dir = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            let mut prefix = path
                .file_name()
                .ok_or_else(bad)?
                .to_string_lossy()
                .to_lowercase();
            prefix.push_str(".part-");
            let mut last = 0;
            for entry in fs::read_dir(dir)? {
                let name = entry?.file_name().to_string_lossy().to_lowercase();
                if let Some(tail) = name.strip_prefix(&prefix)
                    && tail.len() >= 8
                    && tail.bytes().all(|c| c.is_ascii_digit())
                {
                    let i = tail.parse::<usize>().map_err(|_| bad())?;
                    if i == 0 || format!("{i:08}") != tail {
                        return Err(bad());
                    }
                    last = last.max(i);
                }
            }
            last
        } else {
            0
        };
        let first_missing = highest != 0;
        loop {
            let mut file = open(&name, expected.is_none() && !first_missing, false)?;
            let len = file.metadata()?.len();
            let prefix = if let Some(link) = expected {
                if read_link(&mut file, 0)? != link {
                    return Err(bad());
                }
                LINK as u64
            } else {
                0
            };
            let mut end = start
                .checked_add(len.checked_sub(prefix).ok_or_else(bad)?)
                .ok_or_else(bad)?;
            let link = if segment && len >= prefix + LINK as u64 {
                let t = read_link(&mut file, len - LINK as u64)?;
                if t.starts_with(MARK) {
                    end -= LINK as u64;
                    if metadata(&t) != ((parts.len() + 1) as u64, end) || end <= start {
                        return Err(bad());
                    }
                    Some(t)
                } else {
                    None
                }
            } else {
                None
            };
            parts.push(Part {
                file,
                start,
                end,
                prefix,
            });
            if !segment {
                break;
            }
            name = named(path, parts.len());
            if let Some(link) = link {
                expected = Some(link);
                start = end;
            } else {
                // A pre-created successor may only be an empty, fully synced
                // header for this exact position. Do not discard any payload.
                if name.try_exists()? {
                    let mut orphan = open(&name, false, false)?;
                    let tag = read_link(&mut orphan, 0)?;
                    if orphan.metadata()?.len() != LINK as u64
                        || !tag.starts_with(MARK)
                        || metadata(&tag) != (parts.len() as u64, end)
                    {
                        return Err(bad());
                    }
                    pending_successor = true;
                    if named(path, parts.len() + 1).try_exists()? {
                        return Err(bad());
                    }
                }
                break;
            }
        }
        if highest > parts.len() - 1 + usize::from(pending_successor) {
            return Err(bad());
        }
        Ok(Self {
            pending_successor,
            parts,
            path: path.to_owned(),
            pos: 0,
            limit: segment.then_some(LIMIT),
        })
    }
    pub(crate) fn len(&self) -> u64 {
        self.parts.last().unwrap().end
    }
    pub(crate) fn sync_all(&self) -> io::Result<()> {
        self.parts.last().unwrap().file.sync_all()
    }
    pub(crate) fn set_len(&mut self, n: u64) -> io::Result<()> {
        let tail = self.parts.last_mut().unwrap();
        if self.pending_successor || n < tail.start || n > tail.end {
            return Err(bad());
        }
        tail.file.set_len(n - tail.start + tail.prefix)?;
        tail.end = n;
        Ok(())
    }
    fn rotate(&mut self) -> io::Result<()> {
        let no = self.parts.len();
        let next = named(&self.path, no);
        let mut tag = [0; LINK];
        tag[..8].copy_from_slice(MARK);
        tag[8..16].copy_from_slice(&(no as u64).to_le_bytes());
        tag[16..24].copy_from_slice(&self.pos.to_le_bytes());
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| bad())?
            .as_nanos();
        tag[24..].copy_from_slice(&stamp.to_le_bytes());
        let file = match open(&next, true, true) {
            Ok(mut f) => {
                f.write_all(&tag)?;
                f.sync_all()?;
                f
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                let mut f = open(&next, false, false)?;
                if f.metadata()?.len() != LINK as u64 {
                    return Err(bad());
                }
                let saved = read_link(&mut f, 0)?;
                if !saved.starts_with(MARK) || metadata(&saved) != metadata(&tag) {
                    return Err(bad());
                }
                tag = saved;
                f.sync_all()?;
                f
            }
            Err(e) => return Err(e),
        };
        let tail = self.parts.last_mut().unwrap();
        tail.file
            .seek(SeekFrom::Start(tail.end - tail.start + tail.prefix))?;
        tail.file.write_all(&tag)?;
        tail.file.sync_all()?;
        self.parts.push(Part {
            file,
            start: self.pos,
            end: self.pos,
            prefix: LINK as u64,
        });
        Ok(())
    }
}
impl Read for Journal {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        if b.is_empty() || self.pos >= self.len() {
            return Ok(0);
        }
        let i = self.parts.partition_point(|p| p.end <= self.pos);
        let p = &mut self.parts[i];
        let count = (p.end - self.pos).min(b.len() as u64) as usize;
        p.file
            .seek(SeekFrom::Start(self.pos - p.start + p.prefix))?;
        let got = p.file.read(&mut b[..count])?;
        if got == 0 {
            return Err(bad());
        }
        self.pos += got as u64;
        Ok(got)
    }
}
impl Write for Journal {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        if b.is_empty() {
            return Ok(0);
        }
        if self.pos != self.len() {
            return Err(bad());
        }
        let end = self.pos.checked_add(b.len() as u64).ok_or_else(bad)?;
        let start = self.parts.last().unwrap().start;
        if self.pending_successor
            || self
                .limit
                .is_some_and(|n| end - start > n && self.pos > start)
        {
            self.rotate()?;
            self.pending_successor = false;
        }
        let p = self.parts.last_mut().unwrap();
        p.file
            .seek(SeekFrom::Start(self.pos - p.start + p.prefix))?;
        p.file.write_all(b)?;
        p.end = end;
        self.pos = end;
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        self.parts.last_mut().unwrap().file.flush()
    }
}
impl Seek for Journal {
    fn seek(&mut self, w: SeekFrom) -> io::Result<u64> {
        self.pos = match w {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::Current(n) => self.pos.checked_add_signed(n),
            SeekFrom::End(n) => self.len().checked_add_signed(n),
        }
        .ok_or_else(bad)?;
        Ok(self.pos)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interrupted_rotation_then_smaller_append_uses_prepared_header() {
        let base = std::env::temp_dir().join(format!(
            "yihe-prepared-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&base).unwrap();
        let p = base.join("db");
        fs::write(&p, b"first").unwrap();
        let mut tag = [0u8; LINK];
        tag[..8].copy_from_slice(MARK);
        tag[8..16].copy_from_slice(&1u64.to_le_bytes());
        tag[16..24].copy_from_slice(&5u64.to_le_bytes());
        fs::write(named(&p, 1), tag).unwrap();
        let mut j = Journal::load(&p, true).unwrap();
        j.seek(SeekFrom::End(0)).unwrap();
        j.write_all(b"more").unwrap();
        j.sync_all().unwrap();
        drop(j);
        let mut got = String::new();
        Journal::load(&p, true)
            .unwrap()
            .read_to_string(&mut got)
            .unwrap();
        assert_eq!(got, "firstmore");
        let other = base.join("lost");
        fs::write(named(&other, 4), b"old").unwrap();
        assert!(Journal::load(&other, true).is_err());
        assert!(!other.exists());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn rotations_seek_flat_snapshot_missing_and_swap() {
        let base = std::env::temp_dir().join(format!(
            "yihe-chains-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&base).unwrap();
        let p = base.join("records");
        let mut j = Journal::load(&p, true).unwrap();
        j.limit = Some(12);
        let mut all = Vec::new();
        for i in 0..29u8 {
            j.write_all(&[i; 5]).unwrap();
            all.extend_from_slice(&[i; 5])
        }
        assert!(Journal::load(&p, true).is_err());
        j.sync_all().unwrap();
        drop(j);
        let mut j = Journal::load(&p, true).unwrap();
        let mut out = Vec::new();
        j.read_to_end(&mut out).unwrap();
        assert_eq!(out, all);
        j.seek(SeekFrom::Start(9)).unwrap();
        let mut mid = [0; 24];
        j.read_exact(&mut mid).unwrap();
        assert_eq!(&mid, &all[9..33]);
        let n = j.parts.len();
        drop(j);
        let last = named(&p, n - 1);
        fs::rename(&last, base.join("held")).unwrap();
        assert!(Journal::load(&p, true).is_err());
        assert!(!last.exists());
        fs::copy(named(&p, 1), &last).unwrap();
        assert!(Journal::load(&p, true).is_err());
        fs::remove_dir_all(base).unwrap();
    }
}
