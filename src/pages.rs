//! A small hot segment and a sequential spill file for *one* authorized index.
//! The scratch file is private to the process, contains normalized f32 only,
//! and is removed by the OS when the last handle closes, including on crashes.
use std::{
    collections::HashMap,
    fs::{File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
};
#[path = "signs.rs"]
mod signs;
const HOT: usize = 4 * 1024 * 1024;
const PAGE: usize = 256 * 1024;

// A spill row is stored as exactly four little-endian bytes per component.
fn row_score(row: &[u8], query: &[f32]) -> f64 {
    let (values, remainder) = row.as_chunks::<4>();
    debug_assert!(remainder.is_empty());
    debug_assert_eq!(values.len(), query.len());
    values
        .iter()
        .zip(query)
        .map(|(&bytes, &v)| f64::from(f32::from_le_bytes(bytes)) * f64::from(v))
        .sum()
}

#[derive(Default)]
pub(super) struct Pages {
    pub(super) limit: usize,
    dims: usize,
    slots: Vec<Option<u64>>,
    vacant: Vec<usize>,
    hot: Vec<f32>,
    spill: Option<std::io::BufWriter<File>>,
    write_at: Option<u64>,
    hints: signs::Signatures,
}
pub(super) struct Entry {
    pub fingerprint: u64,
    pub slot: usize,
}
fn scratch() -> io::Result<File> {
    let mut open = OpenOptions::new();
    open.read(true).write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_DELETE_ON_CLOSE. Never share read/write access.
        open.share_mode(0).custom_flags(0x04000000);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open.mode(0o600);
    }
    let dir = std::env::temp_dir();
    for attempt in 0..8 {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = dir.join(format!(
            "yihe-vectors-{}-{stamp}-{attempt}.tmp",
            std::process::id()
        ));
        match open.open(&path) {
            Ok(f) => {
                #[cfg(not(windows))]
                std::fs::remove_file(&path)?;
                return Ok(f);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("cannot reserve vector cache"))
}
impl Pages {
    pub(super) fn dimensions(&self) -> usize {
        self.dims
    }
    pub(super) fn hot_bytes(&self) -> usize {
        self.hot.capacity() * 4
    }
    pub(super) fn hint_bytes(&self) -> usize {
        self.hints.bytes()
    }
    fn ceiling(&self) -> usize {
        (if self.limit == 0 { HOT } else { self.limit }) / (4 * self.dims)
    }
    fn write(&mut self, slot: usize, v: &[f32]) -> io::Result<()> {
        let max = self.ceiling();
        if slot < max {
            let start = slot * self.dims;
            if self.hot.is_empty() {
                self.hot
                    .reserve_exact((self.dims * 16).min(max * self.dims));
            }
            if start == self.hot.len() {
                if self.hot.capacity() < start + v.len() {
                    self.hot.reserve_exact(
                        (max * self.dims - start).min((self.dims * 64).max(v.len())),
                    );
                }
                self.hot.extend_from_slice(v)
            } else {
                self.hot[start..start + self.dims].copy_from_slice(v)
            }
        } else {
            if self.spill.is_none() {
                self.spill = Some(std::io::BufWriter::with_capacity(PAGE, scratch()?))
            }
            let f = self.spill.as_mut().unwrap();
            let offset = ((slot - max) * self.dims * 4) as u64;
            if self.write_at.take() != Some(offset) {
                f.seek(SeekFrom::Start(offset))?;
            }
            let data: Vec<u8> = v.iter().flat_map(|n| n.to_le_bytes()).collect();
            f.write_all(&data)?;
            self.write_at = Some(offset + data.len() as u64);
        }
        Ok(())
    }
    pub(super) fn insert(&mut self, id: u64, fp: u64, v: &[f32]) -> io::Result<Entry> {
        if self.dims == 0 {
            self.dims = v.len()
        }
        if v.is_empty() || v.len() != self.dims {
            return Err(io::Error::other("dimensions"));
        }
        let slot = self.vacant.pop().unwrap_or(self.slots.len());
        if slot == self.slots.len() {
            self.slots.push(None);
        }
        if let Err(e) = self.write(slot, v) {
            self.vacant.push(slot);
            return Err(e);
        }
        // Low-memory and non-persistent modes retain exact streaming search.
        if self.limit >= 16 * 1024 * 1024 && self.dims >= 256 {
            self.hints.put(slot, v)
        }
        self.slots[slot] = Some(id);
        Ok(Entry {
            slot,
            fingerprint: fp,
        })
    }
    pub(super) fn purge(
        &mut self,
        rows: &mut HashMap<u64, Entry>,
        allowed: &HashMap<u64, (&str, u64)>,
    ) {
        if allowed.is_empty() {
            rows.clear();
            *self = Self::default();
            return;
        }
        let mut err = false;
        rows.retain(|id, entry| {
            if allowed.get(id).is_some_and(|v| v.1 == entry.fingerprint) {
                return true;
            }
            self.slots[entry.slot] = None;
            self.vacant.push(entry.slot);
            if self.limit >= 16 * 1024 * 1024 && self.dims >= 256 {
                self.hints.put(entry.slot, &vec![0.; self.dims])
            }
            if self.write(entry.slot, &vec![0.; self.dims]).is_err() {
                err = true;
            }
            false
        });
        if err || rows.is_empty() {
            rows.clear();
            *self = Self::default();
        }
    }
    pub(super) fn finish(&mut self) -> io::Result<()> {
        if let Some(f) = self.spill.as_mut() {
            f.flush()?
        }
        Ok(())
    }
    pub(super) fn rank(&mut self, q: &[f32], floor: f64, k: usize) -> io::Result<Vec<(u64, f64)>> {
        if q.len() != self.dims || q.is_empty() {
            return Err(io::Error::other("vector mismatch"));
        }
        self.finish()?;
        self.write_at = None;
        let mut top: Vec<(u64, f64)> = Vec::new();
        let mut consider = |id: u64, score: f64| {
            if score < floor || !score.is_finite() {
                return;
            }
            let i = top
                .partition_point(|(key, prior)| *prior > score || (*prior == score && *key < id));
            if i < k {
                top.insert(i, (id, score));
                top.truncate(k);
            }
        };
        let max = self.ceiling();
        if let Some(selected) = self.hints.select(q, &self.slots, k) {
            let stride = self.dims * 4;
            let mut bytes = vec![0; stride];
            for i in selected {
                let Some(id) = self.slots[i] else { continue };
                let score = if i < max {
                    self.hot[i * self.dims..(i + 1) * self.dims]
                        .iter()
                        .zip(q)
                        .map(|(v, a)| *v as f64 * (*a as f64))
                        .sum()
                } else {
                    let f = self
                        .spill
                        .as_mut()
                        .ok_or_else(|| io::Error::other("missing page"))?
                        .get_mut();
                    f.seek(SeekFrom::Start(((i - max) * stride) as u64))?;
                    f.read_exact(&mut bytes)?;
                    row_score(&bytes, q)
                };
                consider(id, score)
            }
            return Ok(top);
        }
        for (i, row) in self.hot.chunks_exact(self.dims).enumerate() {
            if let Some(id) = self.slots[i] {
                consider(
                    id,
                    row.iter()
                        .zip(q)
                        .map(|(a, b)| f64::from(*a) * f64::from(*b))
                        .sum(),
                );
            }
        }
        if let Some(f) = self.spill.as_mut() {
            let f = f.get_mut();
            f.rewind()?;
            let stride = 4 * self.dims;
            let per = (PAGE / stride).max(1);
            let mut buf = vec![0u8; per * stride];
            for page in self.slots[max..].chunks(per) {
                let data = &mut buf[..page.len() * stride];
                f.read_exact(data)?;
                for (&id, b) in page.iter().zip(data.chunks_exact(stride)) {
                    if let Some(id) = id {
                        consider(id, row_score(b, q));
                    }
                }
            }
        }
        Ok(top)
    }
    #[cfg(test)]
    pub(super) fn spilled(&self) -> bool {
        self.spill.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spill_and_hot_rows_agree_across_a_short_final_page() {
        const DIMS: usize = 1024;
        let mut mixed = Pages {
            limit: 4 * DIMS,
            ..Pages::default()
        };
        let mut hot = Pages::default();
        let count = PAGE / (4 * DIMS) + 4;
        for i in 0..count {
            let mut row = vec![0.0; DIMS];
            row[0] = (i % 3) as f32 * 0.125;
            row[DIMS - 1] = (i % 7) as f32 * -0.1;
            let id = (count - i) as u64;
            mixed.insert(id, id, &row).unwrap();
            hot.insert(id, id, &row).unwrap();
        }
        assert!(mixed.spilled());
        assert!(!hot.spilled());
        let mut query = vec![0.0; DIMS];
        query[0] = -0.75;
        query[DIMS - 1] = 0.625;
        for k in [count, 3, 0, count] {
            let expected = hot.rank(&query, -1., k).unwrap();
            assert_eq!(expected.len(), k);
            assert_eq!(mixed.rank(&query, -1., k).unwrap(), expected);
        }
    }
}
