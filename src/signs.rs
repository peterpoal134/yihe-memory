//! Rebuildable, per-scope binary signatures for the first retrieval pass.
//! Never return a score from this table. Re-read selected f32 vectors and
//! check them against the ordinary cosine threshold, permissions and scope.
const MAX_BYTES: usize = 256 * 1024 * 1024;
#[derive(Default)]
pub(super) struct Signatures {
    codes: Vec<u64>,
    words: usize,
    disabled: bool,
}
fn pack(v: &[f32], dst: &mut [u64]) {
    for (out, src) in dst.iter_mut().zip(v.chunks(64)) {
        let mut w = 0;
        for x in src {
            w = (w << 1) | ((x.to_bits() >> 31) as u64)
        }
        *out = w
    }
}
fn count(q: &[u64], x: &[u64]) -> u32 {
    q.iter().zip(x).map(|(&a, &b)| (a ^ b).count_ones()).sum()
}
fn distances_inner(q: &[u64], table: &[u64], slots: &[Option<u64>]) -> Vec<(u32, usize)> {
    let mut out = Vec::with_capacity(slots.len());
    for (i, (chunk, handle)) in table.chunks_exact(q.len()).zip(slots).enumerate() {
        if handle.is_some() {
            out.push((count(q, chunk), i))
        }
    }
    out
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "popcnt")]
fn distances_hw(q: &[u64], table: &[u64], slots: &[Option<u64>]) -> Vec<(u32, usize)> {
    let mut out = Vec::with_capacity(slots.len());
    for (i, (chunk, handle)) in table.chunks_exact(q.len()).zip(slots).enumerate() {
        if handle.is_some() {
            let sum = chunk
                .iter()
                .zip(q)
                .map(|(&a, &b)| (a ^ b).count_ones())
                .sum();
            out.push((sum, i));
        }
    }
    out
}
impl Signatures {
    pub(super) fn bytes(&self) -> usize {
        self.codes.capacity() * 8
    }
    pub(super) fn put(&mut self, i: usize, v: &[f32]) {
        if self.disabled {
            return;
        }
        let words = v.len().div_ceil(64);
        if words == 0 || i >= MAX_BYTES / (8 * words) || (self.words != 0 && self.words != words) {
            self.codes = Vec::new();
            self.disabled = true;
            return;
        }
        self.words = words;
        let at = i * words;
        if at + words > self.codes.len() {
            if self
                .codes
                .try_reserve(at + words - self.codes.len())
                .is_err()
            {
                self.codes = Vec::new();
                self.disabled = true;
                return;
            }
            self.codes.resize(at + words, 0);
        }
        pack(v, &mut self.codes[at..at + words]);
    }
    pub(super) fn select(&self, q: &[f32], slots: &[Option<u64>], k: usize) -> Option<Vec<usize>> {
        if self.disabled
            || slots.len() < 16384
            || self.words < 4
            || q.len().div_ceil(64) != self.words
            || slots.len() * self.words != self.codes.len()
        {
            return None;
        }
        let mut probe = vec![0; self.words];
        pack(q, &mut probe);
        let mut ranked = {
            #[cfg(target_arch = "x86_64")]
            if std::arch::is_x86_feature_detected!("popcnt") {
                // SAFETY: guarded by run-time instruction-set detection.
                unsafe { distances_hw(&probe, &self.codes, slots) }
            } else {
                distances_inner(&probe, &self.codes, slots)
            }
            #[cfg(not(target_arch = "x86_64"))]
            distances_inner(&probe, &self.codes, slots)
        };
        let keep = (ranked.len() / 128)
            .clamp(4096, 12288)
            // The reranker consumes more rows from the same first pass.
            // Preserve the exact fallback for a request larger than the set.
            .max(k);
        if keep >= ranked.len() {
            return None;
        }
        let (_, edge, rest) = ranked.select_nth_unstable(keep);
        // Uniform signatures may represent many different magnitudes.
        // Degenerate buckets must not silently hide ties.
        let cutoff = edge.0;
        if rest.iter().filter(|x| x.0 == cutoff).take(keep + 1).count() > keep {
            return None;
        }
        ranked.retain(|x| x.0 <= cutoff);
        let mut slots: Vec<_> = ranked.into_iter().map(|x| x.1).collect();
        slots.sort_unstable();
        Some(slots)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_candidate_survives_overwrite_and_removal() {
        let mut table = Signatures::default();
        let mut slots = Vec::new();
        let mut q = [0.0; 256];
        let mut rng = 6789u32;
        for i in 0..22000 {
            let mut v = [0.0; 256];
            for x in &mut v {
                rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                *x = if rng > u32::MAX / 2 { 1.0 } else { -1.0 }
            }
            table.put(i, &v);
            slots.push(Some(i as u64));
            if i == 21001 {
                q = v;
            }
        }
        assert!(table.select(&q, &slots, 32).unwrap().contains(&21001));
        slots[21001] = None;
        table.put(636, &q);
        let s = table.select(&q, &slots, 32).unwrap();
        assert!(!s.contains(&21001));
        assert!(s.contains(&636))
    }
}
