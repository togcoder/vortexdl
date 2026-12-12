use crate::state::SegmentSnapshot;
use std::collections::VecDeque;
use std::fs::File;
use std::io;
use std::sync::{Arc, Mutex};

/// A contiguous byte range `[pos, end)` to be written straight to its final file offset.
///
/// `pos` advances forward on writes while `end` can shrink backward when an idle worker
/// steals the second half of this range (`split`). Both live under one `Mutex` so writes
/// and splits can never disagree on byte ownership.
pub struct Segment {
    start: u64,
    range: Mutex<(u64, u64)>,
}

impl Segment {
    pub fn new(pos: u64, end: u64) -> Self {
        Self {
            start: pos,
            range: Mutex::new((pos, end)),
        }
    }

    pub fn range(&self) -> (u64, u64) {
        *self.range.lock().expect("segment mutex poisoned")
    }

    pub fn snapshot(&self) -> SegmentSnapshot {
        let (pos, end) = self.range();
        SegmentSnapshot {
            start: self.start,
            pos,
            end,
        }
    }

    pub fn remaining(&self) -> u64 {
        let (pos, end) = self.range();
        end.saturating_sub(pos)
    }

    /// Writes as much of `data` as still belongs to `[pos, end)` directly at `pos`.
    /// Returns `Ok((written, still_has_remaining))`.
    pub fn write(&self, file: &File, data: &[u8]) -> io::Result<(usize, bool)> {
        let mut r = self.range.lock().expect("segment mutex poisoned");
        let (pos, end) = *r;
        if pos >= end {
            return Ok((0, false));
        }
        let n = (data.len() as u64).min(end - pos) as usize;
        write_all_at(file, &data[..n], pos)?;
        r.0 += n as u64;
        Ok((n, r.0 < r.1))
    }

    /// Splits the remaining range in half and returns the tail `[mid, end)`.
    pub fn split(&self, min_half: u64) -> Option<Segment> {
        let mut r = self.range.lock().expect("segment mutex poisoned");
        let (pos, end) = *r;
        let remaining = end.saturating_sub(pos);
        let min_half = min_half.max(1);
        if remaining < min_half.saturating_mul(2) {
            return None;
        }
        let mid = pos + remaining / 2;
        r.1 = mid;
        Some(Segment::new(mid, end))
    }
}

/// Coordinates segment assignment, work-stealing, and safe `requeue` on connection drops.
pub struct SegmentTable {
    inner: Mutex<TableInner>,
}

struct TableInner {
    all: Vec<Arc<Segment>>,
    pending: VecDeque<Arc<Segment>>,
}

impl SegmentTable {
    pub fn new(ranges: Vec<(u64, u64)>) -> Self {
        let all: Vec<Arc<Segment>> = ranges
            .into_iter()
            .filter(|(p, e)| p < e)
            .map(|(p, e)| Arc::new(Segment::new(p, e)))
            .collect();
        let pending = all.iter().cloned().collect();
        Self {
            inner: Mutex::new(TableInner { all, pending }),
        }
    }

    /// Claims the next pending segment, or steals the tail half of the largest active segment.
    pub fn claim(&self, min_split_half: u64) -> Option<Arc<Segment>> {
        let mut inner = self.inner.lock().expect("segment table mutex poisoned");
        while let Some(seg) = inner.pending.pop_front() {
            if seg.remaining() > 0 {
                return Some(seg);
            }
        }
        let victim = inner
            .all
            .iter()
            .max_by_key(|s| s.remaining())?
            .clone();
        let stolen = Arc::new(victim.split(min_split_half)?);
        inner.all.push(stolen.clone());
        Some(stolen)
    }

    /// Returns an unfinished segment to the pending queue after a transient drop or stall.
    pub fn requeue(&self, seg: Arc<Segment>) {
        if seg.remaining() == 0 {
            return;
        }
        let mut inner = self.inner.lock().expect("segment table mutex poisoned");
        if !inner.pending.iter().any(|existing| Arc::ptr_eq(existing, &seg)) {
            inner.pending.push_back(seg);
        }
    }

    pub fn has_pending(&self) -> bool {
        let inner = self.inner.lock().expect("segment table mutex poisoned");
        inner.pending.iter().any(|s| s.remaining() > 0)
    }

    pub fn remaining_ranges(&self) -> Vec<(u64, u64)> {
        let inner = self.inner.lock().expect("segment table mutex poisoned");
        let mut ranges: Vec<(u64, u64)> = inner
            .all
            .iter()
            .map(|s| s.range())
            .filter(|(p, e)| p < e)
            .collect();
        ranges.sort_by_key(|r| r.0);
        ranges
    }

    pub fn remaining_bytes(&self) -> u64 {
        let inner = self.inner.lock().expect("segment table mutex poisoned");
        inner.all.iter().map(|s| s.remaining()).sum()
    }

    pub fn snapshots(&self) -> Vec<SegmentSnapshot> {
        let inner = self.inner.lock().expect("segment table mutex poisoned");
        let mut snaps: Vec<_> = inner.all.iter().map(|s| s.snapshot()).collect();
        snaps.sort_by_key(|s| s.start);
        snaps
    }
}

/// Splits `[0, size)` into `n` contiguous non-overlapping ranges.
pub fn initial_segments(size: u64, n: usize) -> Vec<(u64, u64)> {
    if size == 0 {
        return Vec::new();
    }
    let n = (n as u64).clamp(1, size);
    let chunk = size / n;
    (0..n)
        .map(|i| {
            let start = i * chunk;
            let end = if i == n - 1 { size } else { start + chunk };
            (start, end)
        })
        .collect()
}

#[cfg(windows)]
fn write_all_at(file: &File, mut buf: &[u8], mut offset: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        let n = file.seek_write(buf, offset)?;
        if n == 0 {
            return Err(io::ErrorKind::WriteZero.into());
        }
        buf = &buf[n..];
        offset += n as u64;
    }
    Ok(())
}

#[cfg(unix)]
fn write_all_at(file: &File, buf: &[u8], offset: u64) -> io::Result<()> {
    use std::os::unix::fs::FileExt;
    file.write_all_at(buf, offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initial_segments_partition_byte_space_exactly() {
        let segs = initial_segments(10_003, 4);
        assert_eq!(segs.len(), 4);
        assert_eq!(segs[0].0, 0);
        assert_eq!(segs.last().unwrap().1, 10_003);
        for w in segs.windows(2) {
            assert_eq!(w[0].1, w[1].0);
        }
    }

    #[test]
    fn table_claims_splits_and_requeues_without_loss() {
        let table = SegmentTable::new(vec![(0, 1000)]);
        let s1 = table.claim(100).unwrap();
        assert_eq!(s1.range(), (0, 1000));

        // Work-stealing splits s1 into [0, 500) and [500, 1000).
        let s2 = table.claim(100).unwrap();
        assert_eq!(s1.range(), (0, 500));
        assert_eq!(s2.range(), (500, 1000));

        // Requeue s2 and claim again (should reuse s2 instead of splitting s1 again).
        table.requeue(s2);
        let reclaimed = table.claim(100).unwrap();
        assert_eq!(reclaimed.range(), (500, 1000));
        assert_eq!(table.remaining_bytes(), 1000);
    }
}
