use std::collections::VecDeque;
use std::sync::Arc;

/// One complete top-level MP4 box (`type` + raw header+payload bytes).
#[derive(Debug, Clone)]
pub struct Mp4Box {
    pub kind: [u8; 4],
    pub bytes: Vec<u8>,
}

/// Streaming parser for fragmented MP4 (`-movflags frag_keyframe+empty_moov+default_base_moof`).
#[derive(Debug, Default)]
pub struct Fmp4StreamParser {
    buf: Vec<u8>,
}

impl Fmp4StreamParser {
    pub fn new() -> Self {
        Self { buf: Vec::with_capacity(256 * 1024) }
    }

    pub fn push(&mut self, data: &[u8]) -> Vec<Mp4Box> {
        self.buf.extend_from_slice(data);
        let mut out = Vec::new();
        let mut offset = 0usize;

        while self.buf.len().saturating_sub(offset) >= 8 {
            let size32 = u32::from_be_bytes([
                self.buf[offset],
                self.buf[offset + 1],
                self.buf[offset + 2],
                self.buf[offset + 3],
            ]) as u64;
            let kind = [
                self.buf[offset + 4],
                self.buf[offset + 5],
                self.buf[offset + 6],
                self.buf[offset + 7],
            ];

            let box_size = if size32 == 1 {
                if self.buf.len().saturating_sub(offset) < 16 {
                    break;
                }
                u64::from_be_bytes([
                    self.buf[offset + 8],
                    self.buf[offset + 9],
                    self.buf[offset + 10],
                    self.buf[offset + 11],
                    self.buf[offset + 12],
                    self.buf[offset + 13],
                    self.buf[offset + 14],
                    self.buf[offset + 15],
                ])
            } else if size32 < 8 {
                // Invalid framing; drop 1 byte to avoid infinite stall.
                offset += 1;
                continue;
            } else {
                size32
            };

            let avail = self.buf.len().saturating_sub(offset) as u64;
            if avail < box_size {
                break;
            }

            let end = offset + box_size as usize;
            let bytes = self.buf[offset..end].to_vec();
            out.push(Mp4Box { kind, bytes });
            offset = end;
        }

        if offset > 0 {
            self.buf.drain(0..offset);
        }

        out
    }
}

/// One GOP-aligned fragment (`moof` + `mdat`).
#[derive(Debug, Clone)]
pub struct MediaFragment {
    pub seq: u64,
    pub epoch: u64,
    pub captured_at_ms: i64,
    pub bytes: Arc<[u8]>,
}

/// Snapshot cloned cheaply under lock without blocking capture.
#[derive(Debug, Clone)]
pub struct ReplaySnapshot {
    pub init_bytes: Arc<[u8]>,
    pub fragments: Vec<Arc<[u8]>>,
    pub duration_sec: f64,
    pub start_ts_ms: i64,
    pub end_ts_ms: i64,
    pub skipped_as_duplicate: bool,
}

#[derive(Debug)]
pub struct RamRingBuffer {
    epoch: u64,
    next_seq: u64,
    init_bytes: Option<Arc<[u8]>>,
    fragments: VecDeque<MediaFragment>,
    total_bytes: u64,
    last_save_ts_ms: Option<i64>,
    max_buffer_secs: u32,
    max_ram_bytes: u64,
}

impl RamRingBuffer {
    pub fn new(max_buffer_secs: u32, max_ram_bytes: u64) -> Self {
        Self {
            epoch: 0,
            next_seq: 0,
            init_bytes: None,
            fragments: VecDeque::new(),
            total_bytes: 0,
            last_save_ts_ms: None,
            max_buffer_secs: max_buffer_secs.max(15),
            max_ram_bytes: max_ram_bytes.max(64 * 1024 * 1024),
        }
    }

    pub fn set_limits(&mut self, max_buffer_secs: u32, max_ram_bytes: u64) {
        self.max_buffer_secs = max_buffer_secs.max(15);
        self.max_ram_bytes = max_ram_bytes.max(64 * 1024 * 1024);
        if let Some(last) = self.fragments.back().map(|f| f.captured_at_ms) {
            self.evict_old(last);
        }
    }

    /// Starts a new capture session epoch (e.g. after resolution/mode change).
    pub fn start_epoch(&mut self, init_segment: Vec<u8>) -> Arc<[u8]> {
        self.epoch += 1;
        let arc: Arc<[u8]> = Arc::from(init_segment);
        self.init_bytes = Some(arc.clone());
        // Drop fragments from prior incompatible init segment to keep remux guaranteed lossless.
        self.fragments.clear();
        self.total_bytes = arc.len() as u64;
        arc
    }

    pub fn push_fragment(&mut self, data: Vec<u8>, captured_at_ms: i64) -> Option<MediaFragment> {
        if self.init_bytes.is_none() || data.is_empty() {
            return None;
        }
        let len = data.len() as u64;
        let frag = MediaFragment {
            seq: self.next_seq,
            epoch: self.epoch,
            captured_at_ms,
            bytes: Arc::from(data),
        };
        self.next_seq += 1;
        self.total_bytes = self.total_bytes.saturating_add(len);
        self.fragments.push_back(frag.clone());
        self.evict_old(captured_at_ms);
        Some(frag)
    }

    fn evict_old(&mut self, now_ms: i64) {
        // Keep a small 4-second lead cushion so GOP boundary slicing never loses requested length.
        let keep_after_ms = now_ms - ((self.max_buffer_secs as i64) + 4) * 1000;
        while self.fragments.len() > 1 {
            let too_old = self
                .fragments
                .front()
                .map(|f| f.captured_at_ms < keep_after_ms)
                .unwrap_or(false);
            let too_big = self.total_bytes > self.max_ram_bytes;
            if too_old || too_big {
                if let Some(removed) = self.fragments.pop_front() {
                    self.total_bytes = self.total_bytes.saturating_sub(removed.bytes.len() as u64);
                }
            } else {
                break;
            }
        }
    }

    pub fn stats(&self) -> (f64, u64) {
        let dur = match (self.fragments.front(), self.fragments.back()) {
            (Some(first), Some(last)) => {
                ((last.captured_at_ms - first.captured_at_ms).max(0) as f64) / 1000.0 + 1.0
            }
            _ => 0.0,
        };
        (dur, self.total_bytes)
    }

    /// Snapshots fragments to save without copying heavy media bytes.
    /// When `no_duplicate_replay` is enabled, slices starting from `last_save_ts_ms`
    /// if the previous save happened less than `buffer_secs` ago.
    pub fn snapshot_replay(
        &mut self,
        now_ms: i64,
        requested_secs: u32,
        no_duplicate_replay: bool,
    ) -> Option<ReplaySnapshot> {
        let init_bytes = self.init_bytes.clone()?;
        if self.fragments.is_empty() {
            return None;
        }

        let base_cutoff = now_ms - (requested_secs.max(5) as i64) * 1000;
        let cutoff_ms = if no_duplicate_replay {
            match self.last_save_ts_ms {
                Some(prev) if prev > base_cutoff => prev,
                _ => base_cutoff,
            }
        } else {
            base_cutoff
        };

        // Guard against accidental double-press (< 1.5s since previous save).
        if no_duplicate_replay {
            if let Some(prev) = self.last_save_ts_ms {
                if now_ms.saturating_sub(prev) < 1500 {
                    return Some(ReplaySnapshot {
                        init_bytes,
                        fragments: Vec::new(),
                        duration_sec: 0.0,
                        start_ts_ms: prev,
                        end_ts_ms: now_ms,
                        skipped_as_duplicate: true,
                    });
                }
            }
        }

        // Start from the nearest keyframe fragment at or just before cutoff_ms.
        let mut start_idx = self.fragments.len().saturating_sub(1);
        for (idx, frag) in self.fragments.iter().enumerate() {
            if frag.captured_at_ms >= cutoff_ms {
                start_idx = idx;
                break;
            }
        }

        let selected: Vec<&MediaFragment> = self.fragments.iter().skip(start_idx).collect();
        if selected.is_empty() {
            return None;
        }

        let start_ts_ms = selected.first().map(|f| f.captured_at_ms).unwrap_or(now_ms);
        let end_ts_ms = selected.last().map(|f| f.captured_at_ms).unwrap_or(now_ms);
        let duration_sec = ((end_ts_ms - start_ts_ms).max(0) as f64) / 1000.0 + 1.0;

        self.last_save_ts_ms = Some(now_ms);

        Some(ReplaySnapshot {
            init_bytes,
            fragments: selected.into_iter().map(|f| f.bytes.clone()).collect(),
            duration_sec,
            start_ts_ms,
            end_ts_ms,
            skipped_as_duplicate: false,
        })
    }

    pub fn current_init(&self) -> Option<Arc<[u8]>> {
        self.init_bytes.clone()
    }

    pub fn last_save_ts_ms(&self) -> Option<i64> {
        self.last_save_ts_ms
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_box(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let len = (8 + payload.len()) as u32;
        let mut v = Vec::with_capacity(len as usize);
        v.extend_from_slice(&len.to_be_bytes());
        v.extend_from_slice(kind);
        v.extend_from_slice(payload);
        v
    }

    #[test]
    fn test_fmp4_parser_handles_partial_chunks() {
        let ftyp = make_box(b"ftyp", b"isom1234");
        let moov = make_box(b"moov", b"headerdata");
        let moof = make_box(b"moof", b"frag");
        let mdat = make_box(b"mdat", b"videoaudio123456");

        let mut stream = Vec::new();
        stream.extend_from_slice(&ftyp);
        stream.extend_from_slice(&moov);
        stream.extend_from_slice(&moof);
        stream.extend_from_slice(&mdat);

        let mut parser = Fmp4StreamParser::new();
        let mut boxes = Vec::new();
        for chunk in stream.chunks(5) {
            boxes.extend(parser.push(chunk));
        }

        assert_eq!(boxes.len(), 4);
        assert_eq!(&boxes[0].kind, b"ftyp");
        assert_eq!(&boxes[1].kind, b"moov");
        assert_eq!(&boxes[2].kind, b"moof");
        assert_eq!(&boxes[3].kind, b"mdat");
    }

    #[test]
    fn test_smart_dedup_slices_from_last_save_ts() {
        let mut rb = RamRingBuffer::new(90, 256 * 1024 * 1024);
        rb.start_epoch(b"init".to_vec());

        // Push 90 seconds of 1-second fragments starting at t=100_000ms.
        for s in 0..90 {
            rb.push_fragment(vec![s as u8; 1024], 100_000 + s * 1000);
        }

        // First save at t=189_000 gets full ~90s.
        let snap1 = rb.snapshot_replay(189_000, 90, true).unwrap();
        assert!(!snap1.skipped_as_duplicate);
        assert!(snap1.fragments.len() >= 89);

        // Push 35 more seconds (t=190_000..=224_000).
        for s in 90..125 {
            rb.push_fragment(vec![s as u8; 1024], 100_000 + s * 1000);
        }

        // Second save at t=224_000 with dedup enabled should only grab ~35s!
        let snap2 = rb.snapshot_replay(224_000, 90, true).unwrap();
        assert!(!snap2.skipped_as_duplicate);
        assert!(
            (34..=37).contains(&snap2.fragments.len()),
            "expected ~35 fragments, got {}",
            snap2.fragments.len()
        );

        // Save with dedup disabled should grab full 90s again.
        let snap3 = rb.snapshot_replay(224_000, 90, false).unwrap();
        assert!(snap3.fragments.len() >= 88);
    }

    #[test]
    fn test_duplicate_guard_skips_rapid_double_press() {
        let mut rb = RamRingBuffer::new(60, 128 * 1024 * 1024);
        rb.start_epoch(b"init".to_vec());
        rb.push_fragment(vec![1; 512], 10_000);
        let first = rb.snapshot_replay(11_000, 60, true).unwrap();
        assert!(!first.skipped_as_duplicate);
        let second = rb.snapshot_replay(11_800, 60, true).unwrap();
        assert!(second.skipped_as_duplicate);
    }
}
