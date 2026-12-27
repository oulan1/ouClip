//! Zero-copy native Windows capture & hardware encoding engine (ShadowPlay-grade):
//!   DXGI Desktop Duplication (`IDXGIOutput5::DuplicateOutput1`, scRGB fp16 HDR / BGRA8 SDR)
//!     -> D3D11 HLSL Pixel Shader (HDR scRGB -> BT.709 sRGB + cursor + scaling -> NV12 RTVs, all in VRAM!)
//!     -> Media Foundation Hardware Video Encoder MFT (NVIDIA AV1/HEVC/H.264, AMD AMF, Intel QSV)
//!     -> Flat GOP Arena (RAM or LowRam 1s-GOP disk spill) + flat 4:1 IMA-ADPCM WASAPI audio ring
//!
//! No `ffmpeg.exe` process runs while idling, buffering, or recording — `ffmpeg` is invoked only
//! for ~0.2-0.4s during `save_replay` / `stop_manual_recording` to mux raw bitstream + PCM into MP4.

use crate::models::{AppConfig, AspectMode, AudioMode, BufferMode, CodecPref, QualityPreset};
use crate::ram_calc::estimate_ram_usage;
use chrono::Local;
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Compact per-frame index inside a flat GOP byte arena (zero per-packet heap allocs).
#[derive(Clone, Copy)]
pub struct PacketMeta {
    pub offset: u32,
    pub len: u32,
    pub is_key: bool,
    pub ts_ms: i64,
}

struct VideoGop {
    start_ts_ms: i64,
    end_ts_ms: i64,
    metas: Vec<PacketMeta>,
    bytes: Vec<u8>,
    disk_path: Option<PathBuf>,
    byte_len: usize,
}

impl VideoGop {
    fn read_bytes(&self) -> Vec<u8> {
        if let Some(p) = &self.disk_path {
            std::fs::read(p).unwrap_or_default()
        } else {
            self.bytes.clone()
        }
    }

    fn delete_spill(&mut self) {
        if let Some(p) = self.disk_path.take() {
            let _ = std::fs::remove_file(p);
        }
    }
}

impl Drop for VideoGop {
    fn drop(&mut self) {
        self.delete_spill();
    }
}

/// Which elementary video codec the native MFT outputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeCodec {
    Av1,
    Hevc,
    H264,
}

impl NativeCodec {
    pub fn encoder_label(self, vendor_tag: &str) -> String {
        let base = match self {
            NativeCodec::Av1 => "av1",
            NativeCodec::Hevc => "hevc",
            NativeCodec::H264 => "h264",
        };
        format!("{base}_{vendor_tag}")
    }

    pub fn raw_ext(self) -> &'static str {
        match self {
            NativeCodec::Av1 => "ivf",
            NativeCodec::Hevc => "hevc",
            NativeCodec::H264 => "h264",
        }
    }

    pub fn ffmpeg_format(self) -> &'static str {
        match self {
            NativeCodec::Av1 => "ivf",
            NativeCodec::Hevc => "hevc",
            NativeCodec::H264 => "h264",
        }
    }
}

pub struct NativeSnapshot {
    pub codec: NativeCodec,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bytes: Vec<u8>,
    pub metas: Vec<PacketMeta>,
    pub start_ts_ms: i64,
    pub end_ts_ms: i64,
    pub duration_sec: f64,
    pub skipped_as_duplicate: bool,
}

/// Flat GOP arena ring buffer with optional ShadowPlay-style `LowRam` 1s-GOP disk spill.
pub struct NativeVideoRing {
    gops: VecDeque<VideoGop>,
    pending: Option<VideoGop>,
    total_ram_bytes: usize,
    total_disk_bytes: usize,
    max_duration_sec: u32,
    max_bytes: usize,
    last_save_ts_ms: Option<i64>,
    codec: NativeCodec,
    width: u32,
    height: u32,
    fps: u32,
    disk_spill_dir: Option<PathBuf>,
    gop_seq: u64,
}

impl NativeVideoRing {
    pub fn new(max_duration_sec: u32, max_bytes: u64, disk_spill_dir: Option<PathBuf>) -> Self {
        if let Some(dir) = &disk_spill_dir {
            Self::purge_dir(dir);
        }
        Self {
            gops: VecDeque::new(),
            pending: None,
            total_ram_bytes: 0,
            total_disk_bytes: 0,
            max_duration_sec: max_duration_sec.max(5),
            max_bytes: (max_bytes as usize).max(32 * 1024 * 1024),
            last_save_ts_ms: None,
            codec: NativeCodec::Hevc,
            width: 1920,
            height: 1080,
            fps: 60,
            disk_spill_dir,
            gop_seq: 1,
        }
    }

    fn purge_dir(dir: &Path) {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for e in entries.flatten() {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }

    pub fn set_limits(&mut self, max_duration_sec: u32, max_bytes: u64) {
        self.max_duration_sec = max_duration_sec.max(5);
        self.max_bytes = (max_bytes as usize).max(32 * 1024 * 1024);
        self.evict();
    }

    pub fn set_disk_spill(&mut self, dir: Option<PathBuf>) {
        if self.disk_spill_dir != dir {
            if let Some(old_dir) = self.disk_spill_dir.take() {
                Self::purge_dir(&old_dir);
            }
            if let Some(new_dir) = &dir {
                let _ = std::fs::create_dir_all(new_dir);
                Self::purge_dir(new_dir);
            }
            self.gops.clear();
            self.pending = None;
            self.total_ram_bytes = 0;
            self.total_disk_bytes = 0;
            self.disk_spill_dir = dir;
        }
    }

    pub fn reset_stream(&mut self, codec: NativeCodec, width: u32, height: u32, fps: u32) {
        self.gops.clear();
        self.pending = None;
        self.total_ram_bytes = 0;
        self.total_disk_bytes = 0;
        self.codec = codec;
        self.width = width;
        self.height = height;
        self.fps = fps.max(1);
    }

    /// Appends one raw encoded frame directly from the MFT buffer into the active flat GOP arena.
    pub fn push_packet_raw(&mut self, frame: &[u8], is_key: bool, ts_ms: i64) -> bool {
        if frame.is_empty() {
            return false;
        }
        if is_key {
            if let Some(mut prev) = self.pending.take() {
                if let Some(dir) = &self.disk_spill_dir {
                    let _ = std::fs::create_dir_all(dir);
                    self.gop_seq = self.gop_seq.wrapping_add(1);
                    let path = dir.join(format!("gop_{}_{}.bin", std::process::id(), self.gop_seq));
                    if std::fs::write(&path, &prev.bytes).is_ok() {
                        prev.bytes = Vec::new();
                        prev.disk_path = Some(path);
                        self.total_disk_bytes = self.total_disk_bytes.saturating_add(prev.byte_len);
                    } else {
                        self.total_ram_bytes = self.total_ram_bytes.saturating_add(prev.byte_len);
                    }
                } else {
                    prev.bytes.shrink_to_fit();
                    self.total_ram_bytes = self.total_ram_bytes.saturating_add(prev.byte_len);
                }
                self.gops.push_back(prev);
                self.evict();
            }
            let mut bytes = Vec::with_capacity(frame.len().max(128 * 1024));
            bytes.extend_from_slice(frame);
            self.pending = Some(VideoGop {
                start_ts_ms: ts_ms,
                end_ts_ms: ts_ms,
                metas: vec![PacketMeta {
                    offset: 0,
                    len: frame.len() as u32,
                    is_key: true,
                    ts_ms,
                }],
                bytes,
                disk_path: None,
                byte_len: frame.len(),
            });
            true
        } else if let Some(cur) = self.pending.as_mut() {
            let offset = cur.bytes.len() as u32;
            cur.bytes.extend_from_slice(frame);
            cur.end_ts_ms = ts_ms;
            cur.byte_len += frame.len();
            cur.metas.push(PacketMeta {
                offset,
                len: frame.len() as u32,
                is_key: false,
                ts_ms,
            });
            true
        } else {
            false
        }
    }

    fn evict(&mut self) {
        let newest = self
            .pending
            .as_ref()
            .map(|g| g.end_ts_ms)
            .or_else(|| self.gops.back().map(|g| g.end_ts_ms));
        let Some(newest_ts) = newest else {
            return;
        };
        let keep_ms = (self.max_duration_sec as i64) * 1000 + 2500;
        while self.gops.len() > 2 {
            let over_time = self
                .gops
                .front()
                .map(|g| newest_ts - g.start_ts_ms > keep_ms)
                .unwrap_or(false);
            let over_mem = self.disk_spill_dir.is_none() && self.total_ram_bytes > self.max_bytes;
            if over_time || over_mem {
                if let Some(old) = self.gops.pop_front() {
                    if old.disk_path.is_some() {
                        self.total_disk_bytes = self.total_disk_bytes.saturating_sub(old.byte_len);
                    } else {
                        self.total_ram_bytes = self.total_ram_bytes.saturating_sub(old.byte_len);
                    }
                }
            } else {
                break;
            }
        }
    }

    pub fn stream_info(&self) -> (NativeCodec, u32, u32, u32) {
        (self.codec, self.width, self.height, self.fps)
    }

    /// Returns `(buffered_duration_sec, ram_bytes_actually_held)`.
    pub fn stats(&self) -> (f64, u64) {
        let ram_bytes = self.total_ram_bytes + self.pending.as_ref().map(|p| p.byte_len).unwrap_or(0);
        let first = self
            .gops
            .front()
            .map(|g| g.start_ts_ms)
            .or_else(|| self.pending.as_ref().map(|p| p.start_ts_ms));
        let last = self
            .pending
            .as_ref()
            .map(|p| p.end_ts_ms)
            .or_else(|| self.gops.back().map(|g| g.end_ts_ms));
        let dur = match (first, last) {
            (Some(a), Some(b)) if b > a => ((b - a) as f64) / 1000.0,
            _ => 0.0,
        };
        (dur, ram_bytes as u64)
    }

    pub fn snapshot_replay(
        &mut self,
        now_ms: i64,
        buffer_seconds: u32,
        no_duplicate: bool,
    ) -> Option<NativeSnapshot> {
        let mut all_gops: Vec<&VideoGop> = self.gops.iter().collect();
        if let Some(p) = self.pending.as_ref() {
            all_gops.push(p);
        }
        if all_gops.is_empty() {
            return None;
        }

        let buf_ms = (buffer_seconds.max(5) as i64) * 1000;
        let mut target_start = now_ms - buf_ms;
        if no_duplicate {
            if let Some(last_ts) = self.last_save_ts_ms {
                if now_ms - last_ts < 2000 {
                    return Some(NativeSnapshot {
                        codec: self.codec,
                        width: self.width,
                        height: self.height,
                        fps: self.fps,
                        bytes: Vec::new(),
                        metas: Vec::new(),
                        start_ts_ms: now_ms,
                        end_ts_ms: now_ms,
                        duration_sec: 0.0,
                        skipped_as_duplicate: true,
                    });
                }
                if now_ms - last_ts < buf_ms {
                    target_start = last_ts;
                }
            }
        }

        let start_idx = all_gops
            .iter()
            .position(|g| g.end_ts_ms >= target_start)
            .unwrap_or(0);
        let slice = &all_gops[start_idx..];
        if slice.is_empty() {
            return None;
        }

        let start_ts_ms = slice.first().unwrap().start_ts_ms;
        let end_ts_ms = slice.last().unwrap().end_ts_ms;
        let total_bytes: usize = slice.iter().map(|g| g.byte_len).sum();
        let total_frames: usize = slice.iter().map(|g| g.metas.len()).sum();
        let mut bytes = Vec::with_capacity(total_bytes);
        let mut metas = Vec::with_capacity(total_frames);
        for g in slice {
            let base = bytes.len() as u32;
            let gbytes = g.read_bytes();
            if gbytes.is_empty() {
                continue;
            }
            bytes.extend_from_slice(&gbytes);
            for m in &g.metas {
                if (m.offset as usize) + (m.len as usize) <= gbytes.len() {
                    metas.push(PacketMeta {
                        offset: base + m.offset,
                        len: m.len,
                        is_key: m.is_key,
                        ts_ms: m.ts_ms,
                    });
                }
            }
        }
        if metas.is_empty() {
            return None;
        }
        let duration_sec = (metas.len() as f64) / (self.fps.max(1) as f64);
        self.last_save_ts_ms = Some(now_ms);

        Some(NativeSnapshot {
            codec: self.codec,
            width: self.width,
            height: self.height,
            fps: self.fps,
            bytes,
            metas,
            start_ts_ms,
            end_ts_ms,
            duration_sec,
            skipped_as_duplicate: false,
        })
    }
}

// --- Pure-Rust stereo 4:1 IMA-ADPCM audio ring (4.65 MB per 100s per track, 1 allocation!) ---
const ADPCM_BLOCK_FRAMES: usize = 480; // 10 ms @ 48 kHz
const ADPCM_BLOCK_SAMPLES: usize = ADPCM_BLOCK_FRAMES * 2; // stereo i16
const ADPCM_BLOCK_BYTES: usize = 8 + ADPCM_BLOCK_FRAMES; // 8-byte L/R state + 480 nibble bytes

static IMA_STEP_TABLE: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];
static IMA_INDEX_TABLE: [i32; 16] = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];

#[inline]
fn ima_encode_sample(sample: i16, pred: &mut i32, index: &mut i32) -> u8 {
    let step = IMA_STEP_TABLE[*index as usize];
    let mut diff = sample as i32 - *pred;
    let mut nibble = 0u8;
    if diff < 0 {
        nibble = 8;
        diff = -diff;
    }
    let mut delta = step >> 3;
    if diff >= step {
        nibble |= 4;
        diff -= step;
        delta += step;
    }
    if diff >= (step >> 1) {
        nibble |= 2;
        diff -= step >> 1;
        delta += step >> 1;
    }
    if diff >= (step >> 2) {
        nibble |= 1;
        delta += step >> 2;
    }
    if (nibble & 8) != 0 {
        *pred -= delta;
    } else {
        *pred += delta;
    }
    *pred = (*pred).clamp(-32768, 32767);
    *index = (*index + IMA_INDEX_TABLE[nibble as usize]).clamp(0, 88);
    nibble
}

#[inline]
fn ima_decode_sample(nibble: u8, pred: &mut i32, index: &mut i32) -> i16 {
    let step = IMA_STEP_TABLE[*index as usize];
    let mut delta = step >> 3;
    if (nibble & 4) != 0 {
        delta += step;
    }
    if (nibble & 2) != 0 {
        delta += step >> 1;
    }
    if (nibble & 1) != 0 {
        delta += step >> 2;
    }
    if (nibble & 8) != 0 {
        *pred -= delta;
    } else {
        *pred += delta;
    }
    *pred = (*pred).clamp(-32768, 32767);
    *index = (*index + IMA_INDEX_TABLE[(nibble & 0x0F) as usize]).clamp(0, 88);
    *pred as i16
}

fn encode_ima_block_stereo(
    pcm: &[i16],
    pred_l: &mut i32,
    idx_l: &mut i32,
    pred_r: &mut i32,
    idx_r: &mut i32,
    out: &mut [u8],
) {
    out[0..2].copy_from_slice(&(*pred_l as i16).to_le_bytes());
    out[2] = *idx_l as u8;
    out[3] = 0;
    out[4..6].copy_from_slice(&(*pred_r as i16).to_le_bytes());
    out[6] = *idx_r as u8;
    out[7] = 0;
    for i in 0..ADPCM_BLOCK_FRAMES {
        let nl = ima_encode_sample(pcm[i * 2], pred_l, idx_l);
        let nr = ima_encode_sample(pcm[i * 2 + 1], pred_r, idx_r);
        out[8 + i] = (nl & 0x0F) | ((nr & 0x0F) << 4);
    }
}

fn decode_ima_block_stereo(blk: &[u8], out_s16le: &mut Vec<u8>) {
    let mut pred_l = i16::from_le_bytes([blk[0], blk[1]]) as i32;
    let mut idx_l = (blk[2] as i32).clamp(0, 88);
    let mut pred_r = i16::from_le_bytes([blk[4], blk[5]]) as i32;
    let mut idx_r = (blk[6] as i32).clamp(0, 88);
    for i in 0..ADPCM_BLOCK_FRAMES {
        let b = blk[8 + i];
        let l = ima_decode_sample(b & 0x0F, &mut pred_l, &mut idx_l);
        let r = ima_decode_sample((b >> 4) & 0x0F, &mut pred_r, &mut idx_r);
        out_s16le.extend_from_slice(&l.to_le_bytes());
        out_s16le.extend_from_slice(&r.to_le_bytes());
    }
}

/// Flat single-allocation 4:1 IMA-ADPCM circular ring buffer.
/// Stereo 48 kHz = 48.8 KB/s (~4.4 MB/90s); Mono 48 kHz (mic) = 24.4 KB/s (~2.2 MB/90s).
pub struct PcmRingBuffer {
    buf: Vec<u8>,
    slot_ts: Vec<i64>,
    cap_slots: usize,
    write_idx: usize,
    count: usize,
    pending: Vec<i16>,
    pred_l: i32,
    idx_l: i32,
    pred_r: i32,
    idx_r: i32,
    mono: bool,
    enabled: bool,
}

const ADPCM_MONO_BLOCK_BYTES: usize = 4 + ADPCM_BLOCK_FRAMES / 2; // 244 bytes / 10ms @ 48kHz mono

fn encode_ima_block_mono(
    pcm: &[i16],
    pred: &mut i32,
    idx: &mut i32,
    out: &mut [u8],
) {
    out[0..2].copy_from_slice(&(*pred as i16).to_le_bytes());
    out[2] = *idx as u8;
    out[3] = 0;
    for i in 0..(ADPCM_BLOCK_FRAMES / 2) {
        let n0 = ima_encode_sample(pcm[i * 2], pred, idx);
        let n1 = ima_encode_sample(pcm[i * 2 + 1], pred, idx);
        out[4 + i] = (n0 & 0x0F) | ((n1 & 0x0F) << 4);
    }
}

fn decode_ima_block_mono(blk: &[u8], out_s16le: &mut Vec<u8>) {
    let mut pred = i16::from_le_bytes([blk[0], blk[1]]) as i32;
    let mut idx = (blk[2] as i32).clamp(0, 88);
    for i in 0..(ADPCM_BLOCK_FRAMES / 2) {
        let b = blk[4 + i];
        let s0 = ima_decode_sample(b & 0x0F, &mut pred, &mut idx);
        let s1 = ima_decode_sample((b >> 4) & 0x0F, &mut pred, &mut idx);
        out_s16le.extend_from_slice(&s0.to_le_bytes());
        out_s16le.extend_from_slice(&s1.to_le_bytes());
    }
}

impl PcmRingBuffer {
    pub fn new(max_seconds: u32) -> Self {
        Self::with_mode(max_seconds, false, true)
    }

    pub fn new_mono(max_seconds: u32, enabled: bool) -> Self {
        Self::with_mode(max_seconds, true, enabled)
    }

    fn with_mode(max_seconds: u32, mono: bool, enabled: bool) -> Self {
        let block_bytes = if mono { ADPCM_MONO_BLOCK_BYTES } else { ADPCM_BLOCK_BYTES };
        let cap_slots = ((max_seconds.max(10) as usize) + 4) * 100;
        let alloc_slots = if enabled { cap_slots } else { 0 };
        Self {
            buf: vec![0u8; alloc_slots * block_bytes],
            slot_ts: vec![0i64; alloc_slots],
            cap_slots,
            write_idx: 0,
            count: 0,
            pending: Vec::with_capacity(if enabled { ADPCM_BLOCK_SAMPLES } else { 0 }),
            pred_l: 0,
            idx_l: 0,
            pred_r: 0,
            idx_r: 0,
            mono,
            enabled,
        }
    }

    fn block_bytes(&self) -> usize {
        if self.mono { ADPCM_MONO_BLOCK_BYTES } else { ADPCM_BLOCK_BYTES }
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        if self.enabled == enabled {
            return;
        }
        self.enabled = enabled;
        self.write_idx = 0;
        self.count = 0;
        self.pending.clear();
        self.pred_l = 0;
        self.idx_l = 0;
        self.pred_r = 0;
        self.idx_r = 0;
        if enabled {
            let bb = self.block_bytes();
            self.buf = vec![0u8; self.cap_slots * bb];
            self.slot_ts = vec![0i64; self.cap_slots];
        } else {
            self.buf = Vec::new();
            self.slot_ts = Vec::new();
            self.pending.shrink_to_fit();
        }
    }

    pub fn set_max_seconds(&mut self, max_seconds: u32) {
        let new_cap = ((max_seconds.max(10) as usize) + 4) * 100;
        if new_cap != self.cap_slots {
            self.cap_slots = new_cap;
            self.write_idx = 0;
            self.count = 0;
            self.pending.clear();
            self.pred_l = 0;
            self.idx_l = 0;
            self.pred_r = 0;
            self.idx_r = 0;
            if self.enabled {
                let bb = self.block_bytes();
                self.buf = vec![0u8; new_cap * bb];
                self.slot_ts = vec![0i64; new_cap];
            }
        }
    }

    pub fn clear(&mut self) {
        self.write_idx = 0;
        self.count = 0;
        self.pending.clear();
        self.pred_l = 0;
        self.idx_l = 0;
        self.pred_r = 0;
        self.idx_r = 0;
    }

    pub fn ram_bytes(&self) -> u64 {
        (self.buf.len() + self.slot_ts.len() * 8) as u64
    }

    /// Pushes interleaved stereo 48 kHz `i16` samples into the flat ADPCM ring (downmixes if mono).
    pub fn push_s16_samples(&mut self, ts_ms: i64, samples: &[i16]) {
        if !self.enabled || samples.is_empty() || self.cap_slots == 0 || self.buf.is_empty() {
            return;
        }
        if self.mono {
            for lr in samples.chunks_exact(2) {
                let m = ((lr[0] as i32 + lr[1] as i32) / 2) as i16;
                self.pending.push(m);
            }
        } else {
            self.pending.extend_from_slice(samples);
        }
        let need = if self.mono { ADPCM_BLOCK_FRAMES } else { ADPCM_BLOCK_SAMPLES };
        let bb = self.block_bytes();
        let mut consumed = 0usize;
        while self.pending.len() - consumed >= need {
            let slot = self.write_idx;
            let start = slot * bb;
            if self.mono {
                encode_ima_block_mono(
                    &self.pending[consumed..consumed + need],
                    &mut self.pred_l,
                    &mut self.idx_l,
                    &mut self.buf[start..start + bb],
                );
            } else {
                encode_ima_block_stereo(
                    &self.pending[consumed..consumed + need],
                    &mut self.pred_l,
                    &mut self.idx_l,
                    &mut self.pred_r,
                    &mut self.idx_r,
                    &mut self.buf[start..start + bb],
                );
            }
            self.slot_ts[slot] = ts_ms;
            self.write_idx = (slot + 1) % self.cap_slots;
            if self.count < self.cap_slots {
                self.count += 1;
            }
            consumed += need;
        }
        if consumed > 0 {
            self.pending.drain(0..consumed);
        }
    }

    /// Decodes matching 10ms IMA-ADPCM blocks back to raw 48 kHz `s16le` PCM.
    pub fn snapshot_range(&self, start_ms: i64, end_ms: i64) -> Vec<u8> {
        let ch_bytes = if self.mono { 2usize } else { 4usize };
        let target_ms = (end_ms - start_ms).max(0) as usize;
        let expected_bytes = (target_ms * 48_000 * ch_bytes) / 1000;
        let mut out = Vec::with_capacity(expected_bytes + 9_600);
        if !self.enabled || self.buf.is_empty() || self.cap_slots == 0 {
            out.resize((expected_bytes / ch_bytes) * ch_bytes, 0);
            return out;
        }
        let bb = self.block_bytes();
        let oldest = (self.write_idx + self.cap_slots - self.count) % self.cap_slots;
        let mut first_seen: Option<i64> = None;

        for k in 0..self.count {
            let idx = (oldest + k) % self.cap_slots;
            let ts = self.slot_ts[idx];
            if ts < start_ms {
                continue;
            }
            if ts > end_ms + 40 {
                break;
            }
            if first_seen.is_none() {
                first_seen = Some(ts);
                if ts > start_ms + 25 {
                    let lead_ms = ((ts - start_ms) as usize).min(target_ms);
                    let pad = ((lead_ms * 48 * ch_bytes) / ch_bytes) * ch_bytes;
                    out.resize(pad, 0);
                }
            }
            let start = idx * bb;
            if self.mono {
                decode_ima_block_mono(&self.buf[start..start + bb], &mut out);
            } else {
                decode_ima_block_stereo(&self.buf[start..start + bb], &mut out);
            }
        }
        if out.is_empty() {
            out.resize((expected_bytes / ch_bytes) * ch_bytes, 0);
        }
        out
    }
}

/// Shared native capture state accessed by `CaptureEngine` without locking the GPU thread.
pub struct NativeState {
    pub video_ring: Arc<Mutex<NativeVideoRing>>,
    pub sys_pcm: Arc<Mutex<PcmRingBuffer>>,
    pub mic_pcm: Arc<Mutex<PcmRingBuffer>>,
    pub manual: Arc<Mutex<Option<NativeManualSession>>>,
    pub active: AtomicBool,
}

pub struct NativeManualSession {
    pub codec: NativeCodec,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub start_ts_ms: i64,
    pub bytes: Vec<u8>,
    pub metas: Vec<PacketMeta>,
    pub game: String,
    pub process_name: String,
}

impl NativeState {
    pub fn new(buffer_seconds: u32, max_ram_bytes: u64, disk_spill_dir: Option<PathBuf>) -> Self {
        Self {
            video_ring: Arc::new(Mutex::new(NativeVideoRing::new(
                buffer_seconds,
                max_ram_bytes,
                disk_spill_dir,
            ))),
            sys_pcm: Arc::new(Mutex::new(PcmRingBuffer::new(buffer_seconds))),
            mic_pcm: Arc::new(Mutex::new(PcmRingBuffer::new_mono(buffer_seconds, true))),
            manual: Arc::new(Mutex::new(None)),
            active: AtomicBool::new(false),
        }
    }
}

/// Writes an elementary video stream (`h264`/`hevc` Annex-B or `av1` wrapped in IVF) to disk.
pub fn write_native_video_file(
    path: &Path,
    codec: NativeCodec,
    width: u32,
    height: u32,
    _fps: u32,
    bytes: &[u8],
    metas: &[PacketMeta],
) -> Result<(), String> {
    use std::io::Write;
    let mut f = std::fs::File::create(path).map_err(|e| format!("raw video create error: {e}"))?;
    if codec == NativeCodec::Av1 {
        let first_ts = metas.first().map(|m| m.ts_ms).unwrap_or(0);
        let mut hdr = [0u8; 32];
        hdr[0..4].copy_from_slice(b"DKIF");
        hdr[4..6].copy_from_slice(&0u16.to_le_bytes()); // version
        hdr[6..8].copy_from_slice(&32u16.to_le_bytes()); // header length
        hdr[8..12].copy_from_slice(b"AV01");
        hdr[12..14].copy_from_slice(&(width as u16).to_le_bytes());
        hdr[14..16].copy_from_slice(&(height as u16).to_le_bytes());
        hdr[16..20].copy_from_slice(&1000u32.to_le_bytes()); // timebase den (ms)
        hdr[20..24].copy_from_slice(&1u32.to_le_bytes()); // timebase num
        hdr[24..28].copy_from_slice(&(metas.len() as u32).to_le_bytes());
        hdr[28..32].copy_from_slice(&0u32.to_le_bytes());
        f.write_all(&hdr).map_err(|e| format!("IVF header write error: {e}"))?;
        let mut prev_pts: u64 = 0;
        for (i, m) in metas.iter().enumerate() {
            let start = m.offset as usize;
            let end = start + m.len as usize;
            if end > bytes.len() {
                continue;
            }
            let raw_pts = (m.ts_ms - first_ts).max(0) as u64;
            let pts = if i == 0 { 0 } else { raw_pts.max(prev_pts + 1) };
            prev_pts = pts;
            let mut fh = [0u8; 12];
            fh[0..4].copy_from_slice(&m.len.to_le_bytes());
            fh[4..12].copy_from_slice(&pts.to_le_bytes());
            f.write_all(&fh).map_err(|e| format!("IVF frame header error: {e}"))?;
            f.write_all(&bytes[start..end]).map_err(|e| format!("IVF frame data error: {e}"))?;
        }
    } else {
        f.write_all(bytes).map_err(|e| format!("raw bitstream write error: {e}"))?;
    }
    f.flush().map_err(|e| format!("raw video flush error: {e}"))?;
    Ok(())
}

/// Muxes native elementary video + 1-2 `s16le` PCM tracks into faststart MP4 via `ffmpeg -c:v copy`.
/// Runs only during the ~0.2-0.4s clip save, never while capturing.
#[allow(clippy::too_many_arguments)]
pub fn mux_native_to_mp4(
    ffmpeg: &Path,
    cache_dir: &Path,
    cfg: &AppConfig,
    codec: NativeCodec,
    width: u32,
    height: u32,
    fps: u32,
    bytes: &[u8],
    metas: &[PacketMeta],
    sys_pcm: &[u8],
    mic_pcm: Option<&[u8]>,
    out_tmp_mp4: &Path,
) -> Result<(), String> {
    let mux_dir = cache_dir.join("mux");
    let _ = std::fs::create_dir_all(&mux_dir);
    let stamp = format!("{}_{}", std::process::id(), Local::now().timestamp_nanos_opt().unwrap_or(0));
    let v_path = mux_dir.join(format!("v_{stamp}.{}", codec.raw_ext()));
    let s_path = mux_dir.join(format!("s_{stamp}.pcm"));
    let m_path = mic_pcm.map(|_| mux_dir.join(format!("m_{stamp}.pcm")));

    write_native_video_file(&v_path, codec, width, height, fps, bytes, metas)?;
    std::fs::write(&s_path, sys_pcm).map_err(|e| format!("sys pcm write error: {e}"))?;
    if let (Some(mp), Some(mb)) = (&m_path, mic_pcm) {
        std::fs::write(mp, mb).map_err(|e| format!("mic pcm write error: {e}"))?;
    }

    let mut cmd = std::process::Command::new(ffmpeg);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }

    let actual_dur = match (metas.first(), metas.last()) {
        (Some(first), Some(last)) => ((last.ts_ms - first.ts_ms).max(100) as f64) / 1000.0,
        _ => (metas.len() as f64) / (fps.max(1) as f64),
    };
    let target_fps = fps.max(1) as f64;
    let raw_fps = if actual_dur > 0.0 {
        (metas.len() as f64) / actual_dur
    } else {
        target_fps
    };
    let eff_fps = if metas.len() > 10
        && actual_dur > 0.3
        && ((raw_fps - target_fps).abs() / target_fps) > 0.05
    {
        raw_fps.round().clamp(15.0, 240.0) as u32
    } else {
        fps.max(1)
    };
    let vid_dur = if codec == NativeCodec::Av1 {
        actual_dur
    } else {
        (metas.len() as f64) / (eff_fps.max(1) as f64)
    }
    .max(0.1);

    cmd.args(["-hide_banner", "-loglevel", "error", "-y"]);
    if codec != NativeCodec::Av1 {
        cmd.args(["-fflags", "+genpts", "-r", &eff_fps.to_string()]);
    }
    cmd.args(["-f", codec.ffmpeg_format(), "-i"]).arg(&v_path);
    cmd.args(["-f", "s16le", "-ar", "48000", "-ac", "2", "-i"]).arg(&s_path);
    if let Some(mp) = &m_path {
        cmd.args(["-f", "s16le", "-ar", "48000", "-ac", "1", "-i"]).arg(mp);
    }

    cmd.args(["-map", "0:v:0", "-map", "1:a:0"]);
    if m_path.is_some() {
        cmd.args(["-map", "2:a:0"]);
    }
    cmd.args([
        "-c:v", "copy",
        "-color_primaries", "bt709",
        "-color_trc", "bt709",
        "-colorspace", "bt709",
        "-color_range", "tv",
        "-c:a", "aac",
        "-b:a:0", "192k",
        "-metadata:s:a:0", "title=System",
    ]);
    if m_path.is_some() {
        if let Some(af) = crate::audio::mic_denoise_filter(&cfg.mic_denoise) {
            cmd.args(["-filter:a:1", &af]);
        }
        cmd.args(["-b:a:1", "160k", "-metadata:s:a:1", "title=Microphone"]);
    }
    // Use explicit -t instead of -shortest: ffmpeg 8.x drops audio streams with -shortest on raw HEVC/H.264 +genpts.
    cmd.args(["-t", &format!("{vid_dur:.3}"), "-movflags", "+faststart"]).arg(out_tmp_mp4);

    let output = cmd.output().map_err(|e| format!("ffmpeg mux spawn error: {e}"))?;

    let _ = std::fs::remove_file(&v_path);
    let _ = std::fs::remove_file(&s_path);
    if let Some(mp) = &m_path {
        let _ = std::fs::remove_file(mp);
    }

    if !output.status.success() || !out_tmp_mp4.exists() {
        let err = String::from_utf8_lossy(&output.stderr);
        let _ = std::fs::remove_file(out_tmp_mp4);
        return Err(format!("ffmpeg mux error: {}", err.trim()));
    }
    Ok(())
}

/// Computes target encoded output resolution honoring ResolutionPref and 4:3 Stretched mode.
pub fn compute_output_dims(cfg: &AppConfig, mon_w: u32, mon_h: u32) -> (u32, u32) {
    let mut target_h = match cfg.resolution {
        crate::models::ResolutionPref::P720 => 720,
        crate::models::ResolutionPref::P1080 => 1080,
        crate::models::ResolutionPref::P1440 => 1440,
        crate::models::ResolutionPref::Native => mon_h,
    };
    target_h = target_h.min(mon_h).max(360) & !1;
    let out_w = if cfg.aspect_mode == AspectMode::Stretch16x9 {
        (((target_h as f64) * 16.0 / 9.0).round() as u32) & !1
    } else {
        let scaled = ((mon_w as f64) * (target_h as f64 / mon_h.max(1) as f64)).round() as u32;
        scaled.max(360) & !1
    };
    (out_w, target_h)
}

fn codec_preference_order(cfg: &AppConfig) -> Vec<NativeCodec> {
    match (&cfg.codec, cfg.compress_lossless) {
        (CodecPref::Av1, _) => vec![NativeCodec::Av1, NativeCodec::Hevc, NativeCodec::H264],
        (CodecPref::Hevc, _) => vec![NativeCodec::Hevc, NativeCodec::Av1, NativeCodec::H264],
        (CodecPref::H264, _) => vec![NativeCodec::H264],
        (CodecPref::Auto, true) => vec![NativeCodec::Av1, NativeCodec::Hevc, NativeCodec::H264],
        (CodecPref::Auto, false) => vec![NativeCodec::H264, NativeCodec::Hevc, NativeCodec::Av1],
    }
}

/// Spawns an in-process WASAPI thread pushing stereo 48 kHz `s16le` PCM into `ring`.
#[cfg(windows)]
fn start_wasapi_pcm_ring(
    ring: Arc<Mutex<PcmRingBuffer>>,
    is_loopback: bool,
    device_id: Option<String>,
    stop_flag: Arc<AtomicBool>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        use std::collections::VecDeque as VD;
        use wasapi::{initialize_mta, Direction, SampleType, StreamMode, WaveFormat};

        let _ = initialize_mta();
        const SAMPLE_RATE: usize = 48_000;
        const CHANNELS: usize = 2;
        const F32_FRAME_BYTES: usize = CHANNELS * 4;
        let silence_10ms_s16 = vec![0i16; (SAMPLE_RATE / 100) * CHANNELS];

        let init_client = || {
            let endpoint_dir = if is_loopback {
                Direction::Render
            } else {
                Direction::Capture
            };
            let dev = if let Some(want) = device_id.as_deref().filter(|s| !s.is_empty()) {
                let mut found = None;
                if let Ok(coll) = wasapi::DeviceCollection::new(&endpoint_dir) {
                    if let Ok(cnt) = coll.get_nbr_devices() {
                        for i in 0..cnt {
                            if let Ok(d) = coll.get_device_at_index(i) {
                                if d.get_id().ok().as_deref() == Some(want) {
                                    found = Some(d);
                                    break;
                                }
                            }
                        }
                    }
                }
                found.or_else(|| wasapi::get_default_device(&endpoint_dir).ok())?
            } else {
                wasapi::get_default_device(&endpoint_dir).ok()?
            };
            let mut client = dev.get_iaudioclient().ok()?;
            let fmt = WaveFormat::new(32, 32, &SampleType::Float, SAMPLE_RATE, CHANNELS, None);
            let mode = StreamMode::PollingShared {
                autoconvert: true,
                buffer_duration_hns: 1_000_000,
            };
            client.initialize_client(&fmt, &Direction::Capture, &mode).ok()?;
            let cap = client.get_audiocaptureclient().ok()?;
            client.start_stream().ok()?;
            Some((client, cap))
        };

        let mut state = init_client();
        let mut raw_f32: VD<u8> = VD::with_capacity(64 * 1024);
        let mut f32_scratch: Vec<u8> = Vec::with_capacity(32 * 1024);
        let mut s16_scratch: Vec<i16> = Vec::with_capacity(8 * 1024);
        let start = Instant::now();
        let mut frames_emitted: u64 = 0;

        while !stop_flag.load(Ordering::Relaxed) {
            if let Some((_, ref cap)) = state {
                loop {
                    match cap.get_next_packet_size() {
                        Ok(Some(frames)) if frames > 0 => {
                            if cap.read_from_device_to_deque(&mut raw_f32).is_err() {
                                state = None;
                                break;
                            }
                        }
                        Ok(_) => break,
                        Err(_) => {
                            state = None;
                            break;
                        }
                    }
                }
            } else if frames_emitted % (SAMPLE_RATE as u64 * 2) == 0 {
                state = init_client();
            }

            let take = (raw_f32.len() / F32_FRAME_BYTES) * F32_FRAME_BYTES;
            if take > 0 {
                f32_scratch.clear();
                f32_scratch.extend(raw_f32.drain(..take));
                s16_scratch.clear();
                for chunk in f32_scratch.chunks_exact(4) {
                    let s = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                    let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
                    s16_scratch.push(v);
                }
                let ts_ms = Local::now().timestamp_millis();
                ring.lock().push_s16_samples(ts_ms, &s16_scratch);
                frames_emitted += (take / F32_FRAME_BYTES) as u64;
            } else {
                let expected = (start.elapsed().as_secs_f64() * SAMPLE_RATE as f64) as u64;
                if expected > frames_emitted + (SAMPLE_RATE as u64 / 50) {
                    let ts_ms = Local::now().timestamp_millis();
                    ring.lock().push_s16_samples(ts_ms, &silence_10ms_s16);
                    frames_emitted += (SAMPLE_RATE / 100) as u64;
                    continue;
                }
                std::thread::sleep(Duration::from_millis(8));
            }
        }
        if let Some((client, _)) = state {
            let _ = client.stop_stream();
        }
    })
}

/// Runs one native zero-copy GPU capture session until `stop_flag` or `restart_flag` is set.
/// Returns `Err` if DXGI duplication or hardware MFT cannot be initialized so caller can fall back to ffmpeg.
#[cfg(windows)]
pub fn run_native_session(
    cfg: &AppConfig,
    monitor_index: u32,
    sdr_white_nits: u32,
    total_ram_mb: u64,
    native_state: &Arc<NativeState>,
    stop_flag: &Arc<AtomicBool>,
    restart_flag: &Arc<AtomicBool>,
    on_encoder_ready: impl FnOnce(String),
) -> Result<(), String> {
    use std::mem::ManuallyDrop;
    use windows::core::{s, Interface};
    use windows::Win32::Graphics::Direct3D::{
        ID3DBlob, D3D11_SRV_DIMENSION_TEXTURE2D, D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0,
        D3D_FEATURE_LEVEL_11_1, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
    };
    use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, ID3D11Buffer, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread,
        ID3D11PixelShader, ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView,
        ID3D11Texture2D, ID3D11VertexShader, D3D11_BIND_CONSTANT_BUFFER,
        D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BUFFER_DESC,
        D3D11_COMPARISON_NEVER, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_FILTER_MIN_MAG_MIP_LINEAR,
        D3D11_FILTER_MIN_MAG_MIP_POINT, D3D11_FORMAT_SUPPORT_RENDER_TARGET,
        D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_RTV_DIMENSION_TEXTURE2D,
        D3D11_SAMPLER_DESC, D3D11_SDK_VERSION, D3D11_SUBRESOURCE_DATA, D3D11_TEX2D_RTV,
        D3D11_TEX2D_SRV, D3D11_TEXTURE2D_DESC, D3D11_TEXTURE_ADDRESS_CLAMP,
        D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, D3D11_VIEWPORT,
        D3D11_RENDER_TARGET_VIEW_DESC, D3D11_RENDER_TARGET_VIEW_DESC_0,
        D3D11_SHADER_RESOURCE_VIEW_DESC, D3D11_SHADER_RESOURCE_VIEW_DESC_0,
    };
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput1, IDXGIOutput5,
        IDXGIOutputDuplication, IDXGIResource, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT,
        DXGI_OUTDUPL_FRAME_INFO, DXGI_OUTDUPL_POINTER_SHAPE_INFO,
        DXGI_OUTDUPL_POINTER_SHAPE_TYPE_COLOR, DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MASKED_COLOR,
        DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MONOCHROME,
    };
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_FORMAT_R10G10B10A2_UNORM,
        DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R8G8_UNORM, DXGI_FORMAT_R8_UNORM,
        DXGI_SAMPLE_DESC,
    };
    use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
    use windows::Win32::Media::MediaFoundation::{
        eAVEncCommonRateControlMode_Quality, eAVEncCommonRateControlMode_UnconstrainedVBR,
        ICodecAPI, IMFActivate, IMFDXGIDeviceManager, IMFMediaBuffer, IMFMediaEventGenerator,
        IMFMediaType, IMFTransform, MFCreateDXGIDeviceManager, MFCreateDXGISurfaceBuffer,
        MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample, MFMediaType_Video,
        MFNominalRange_16_235, MFSampleExtension_CleanPoint, MFShutdown, MFStartup,
        MFTEnumEx, MFVideoFormat_AV1, MFVideoFormat_H264, MFVideoFormat_HEVC, MFVideoFormat_NV12,
        MFVideoInterlace_Progressive, MFVideoPrimaries_BT709, MFVideoTransFunc_709,
        MFVideoTransferMatrix_BT709, MF_E_NO_EVENTS_AVAILABLE, MF_E_TRANSFORM_NEED_MORE_INPUT,
        MF_EVENT_FLAG_NO_WAIT, MF_MT_AVG_BITRATE, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE,
        MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE,
        MF_MT_TRANSFER_FUNCTION, MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_VIDEO_PRIMARIES,
        MF_MT_YUV_MATRIX, MF_SA_D3D11_AWARE, MF_TRANSFORM_ASYNC, MF_TRANSFORM_ASYNC_UNLOCK,
        MF_VERSION, METransformHaveOutput, METransformNeedInput, MFT_CATEGORY_VIDEO_ENCODER,
        MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_SORTANDFILTER, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
        MFT_MESSAGE_NOTIFY_END_OF_STREAM, MFT_MESSAGE_NOTIFY_START_OF_STREAM,
        MFT_MESSAGE_SET_D3D_MANAGER, MFT_OUTPUT_DATA_BUFFER, MFT_OUTPUT_STREAM_PROVIDES_SAMPLES,
        MFT_REGISTER_TYPE_INFO, MFSTARTUP_FULL, CODECAPI_AVEncCommonBufferSize,
        CODECAPI_AVEncCommonMaxBitRate, CODECAPI_AVEncCommonMeanBitRate,
        CODECAPI_AVEncCommonQuality, CODECAPI_AVEncCommonQualityVsSpeed,
        CODECAPI_AVEncCommonRateControlMode,
        CODECAPI_AVEncMPVDefaultBPictureCount, CODECAPI_AVEncMPVGOPSize,
        CODECAPI_AVLowLatencyMode,
    };
    use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_MULTITHREADED};
    use windows::core::VARIANT;

    struct TimerGuard;
    impl Drop for TimerGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = timeEndPeriod(1);
            }
        }
    }

    struct MfGuard;
    impl Drop for MfGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = MFShutdown();
            }
        }
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct ShaderParams {
        inv_sdr_white: f32,
        is_hdr: u32,
        tex_w: f32,
        tex_h: f32,
        cur_x: f32,
        cur_y: f32,
        cur_w: f32,
        cur_h: f32,
        cur_visible: u32,
        _pad0: u32,
        _pad1: u32,
        _pad2: u32,
    }

    const HLSL_VS: &str = r#"
struct VSOut { float4 pos : SV_POSITION; float2 uv : TEXCOORD0; };
VSOut main(uint id : SV_VertexID) {
    float2 uv = float2((id << 1) & 2, id & 2);
    VSOut o;
    o.pos = float4(uv * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
    o.uv = uv;
    return o;
}
"#;

    // Shared scRGB->sRGB tone-map + cursor composite helper -> BT.709 limited-range NV12 planes!
    const HLSL_COMMON: &str = r#"
cbuffer Params : register(b0) {
    float inv_sdr_white;
    uint is_hdr;
    float tex_w;
    float tex_h;
    float cur_x;
    float cur_y;
    float cur_w;
    float cur_h;
    uint cur_visible;
    uint3 _pad;
};
Texture2D<float4> srcTex : register(t0);
Texture2D<float4> curTex : register(t1);
SamplerState linSmp : register(s0);
SamplerState ptSmp  : register(s1);

float3 linear_to_srgb(float3 c) {
    c = saturate(c);
    float3 lo = c * 12.92;
    float3 hi = 1.055 * pow(max(c, 1e-6), 1.0 / 2.4) - 0.055;
    return saturate(lerp(hi, lo, step(c, 0.0031308)));
}

float3 sample_sdr(float2 uv) {
    float3 rgb = srcTex.SampleLevel(linSmp, uv, 0).rgb;
    if (is_hdr != 0) {
        float3 c = max(rgb, 0.0) * inv_sdr_white;
        float3 over = max(c - 1.0, 0.0);
        float3 soft = c / (1.0 + over * 0.25);
        c = saturate(lerp(c, soft, step(1.0, c)));
        rgb = linear_to_srgb(c);
    } else {
        rgb = saturate(rgb);
    }
    if (cur_visible != 0 && cur_w > 0.0 && cur_h > 0.0) {
        float2 px = uv * float2(tex_w, tex_h);
        float2 cuv = (px - float2(cur_x, cur_y)) / float2(cur_w, cur_h);
        if (all(cuv >= 0.0) && all(cuv <= 1.0)) {
            float4 cur = curTex.SampleLevel(ptSmp, cuv, 0);
            rgb = lerp(rgb, cur.rgb, cur.a);
        }
    }
    return rgb;
}
"#;

    let hlsl_ps_y = format!(
        "{HLSL_COMMON}\nfloat main(float4 pos : SV_POSITION, float2 uv : TEXCOORD0) : SV_TARGET {{\n\
         float3 r = sample_sdr(uv);\n\
         return (16.0 + 219.0 * dot(r, float3(0.2126, 0.7152, 0.0722))) / 255.0;\n}}"
    );
    let hlsl_ps_uv = format!(
        "{HLSL_COMMON}\nfloat2 main(float4 pos : SV_POSITION, float2 uv : TEXCOORD0) : SV_TARGET {{\n\
         float3 r = sample_sdr(uv);\n\
         float u = (128.0 + 224.0 * dot(r, float3(-0.114572, -0.385428, 0.500000))) / 255.0;\n\
         float v = (128.0 + 224.0 * dot(r, float3( 0.500000, -0.454153, -0.045847))) / 255.0;\n\
         return float2(u, v);\n}}"
    );

    fn pack_u64(hi: u32, lo: u32) -> u64 {
        ((hi as u64) << 32) | (lo as u64)
    }

    fn compile_hlsl(src: &str, entry: windows::core::PCSTR, target: windows::core::PCSTR) -> Result<Vec<u8>, String> {
        let mut blob: Option<ID3DBlob> = None;
        let mut err: Option<ID3DBlob> = None;
        let hr = unsafe {
            D3DCompile(
                src.as_ptr() as _,
                src.len(),
                None,
                None,
                None,
                entry,
                target,
                0,
                0,
                &mut blob,
                Some(&mut err),
            )
        };
        if hr.is_err() {
            let msg = err
                .map(|e| unsafe {
                    let slice = std::slice::from_raw_parts(e.GetBufferPointer() as *const u8, e.GetBufferSize());
                    String::from_utf8_lossy(slice).trim().to_string()
                })
                .unwrap_or_else(|| format!("{hr:?}"));
            return Err(format!("HLSL compile error: {msg}"));
        }
        let b = blob.ok_or_else(|| "Empty HLSL blob".to_string())?;
        let slice = unsafe { std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()) };
        Ok(slice.to_vec())
    }

    // Helper: pick DXGI adapter + output matching monitor_index.
    let find_output = || -> Result<(IDXGIAdapter1, IDXGIOutput1, u32, u32, String), String> {
        unsafe {
            let factory: IDXGIFactory1 =
                CreateDXGIFactory1().map_err(|e| format!("CreateDXGIFactory1: {e}"))?;
            let mut global_idx = 0u32;
            let mut first_valid: Option<(IDXGIAdapter1, IDXGIOutput1, u32, u32, String)> = None;
            let mut ai = 0u32;
            while let Ok(adapter) = factory.EnumAdapters1(ai) {
                ai += 1;
                let adesc = adapter.GetDesc1().ok();
                let vendor = adesc
                    .map(|d| match d.VendorId {
                        0x10DE => "nvenc",
                        0x1002 => "amf",
                        0x8086 => "qsv",
                        _ => "hw",
                    })
                    .unwrap_or("hw")
                    .to_string();
                let mut oi = 0u32;
                while let Ok(out) = adapter.EnumOutputs(oi) {
                    oi += 1;
                    let Ok(out1) = out.cast::<IDXGIOutput1>() else {
                        continue;
                    };
                    let Ok(desc) = out.GetDesc() else {
                        continue;
                    };
                    let w = (desc.DesktopCoordinates.right - desc.DesktopCoordinates.left).max(1) as u32;
                    let h = (desc.DesktopCoordinates.bottom - desc.DesktopCoordinates.top).max(1) as u32;
                    let entry = (adapter.clone(), out1, w, h, vendor.clone());
                    if global_idx == monitor_index {
                        return Ok(entry);
                    }
                    if first_valid.is_none() {
                        first_valid = Some(entry);
                    }
                    global_idx += 1;
                }
            }
            first_valid.ok_or_else(|| "Не найден DXGI-монитор".to_string())
        }
    };

    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_FULL).map_err(|e| format!("MFStartup: {e}"))?;
        let _mf_guard = MfGuard;
        let _ = timeBeginPeriod(1);
        let _timer_guard = TimerGuard;

        let (adapter, output1, mon_w, mon_h, vendor_tag) = find_output()?;
        let (out_w, out_h) = compute_output_dims(cfg, mon_w, mon_h);
        let fps = cfg.fps.clamp(15, 240);

        // Create D3D11.1 device bound to the monitor's exact GPU adapter.
        // Retry without VIDEO_SUPPORT flag for older AMD/Intel iGPU drivers.
        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
        let mut created = D3D11CreateDevice(
            &adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            None,
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        );
        if created.is_err() {
            device = None;
            context = None;
            created = D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                None,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            );
        }
        created.map_err(|e| format!("D3D11CreateDevice: {e}"))?;
        let device = device.ok_or_else(|| "D3D11 device is None".to_string())?;
        let context = context.ok_or_else(|| "D3D11 context is None".to_string())?;

        // Ensure this GPU supports direct NV12 render-target views (required for AMD/Intel iGPUs).
        let nv12_support = device
            .CheckFormatSupport(DXGI_FORMAT_NV12)
            .unwrap_or(0);
        if (nv12_support & (D3D11_FORMAT_SUPPORT_RENDER_TARGET.0 as u32)) == 0 {
            return Err("GPU does not support NV12 render target views".to_string());
        }

        if let Ok(mt) = device.cast::<ID3D11Multithread>() {
            let _ = mt.SetMultithreadProtected(true);
        }

        // Duplicate desktop output requesting scRGB fp16 (HDR) or BGRA8 (SDR).
        let create_dupl = |out1: &IDXGIOutput1| -> Result<IDXGIOutputDuplication, String> {
            if let Ok(out5) = out1.cast::<IDXGIOutput5>() {
                let fmts = [DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_B8G8R8A8_UNORM];
                if let Ok(d) = out5.DuplicateOutput1(&device, 0, &fmts) {
                    return Ok(d);
                }
            }
            out1.DuplicateOutput(&device).map_err(|e| format!("DuplicateOutput: {e}"))
        };
        let mut dupl = create_dupl(&output1)?;

        // Compile HLSL shaders once (~8 ms).
        let vs_bin = compile_hlsl(HLSL_VS, s!("main"), s!("vs_5_0"))?;
        let psy_bin = compile_hlsl(&hlsl_ps_y, s!("main"), s!("ps_5_0"))?;
        let psuv_bin = compile_hlsl(&hlsl_ps_uv, s!("main"), s!("ps_5_0"))?;

        let mut vs: Option<ID3D11VertexShader> = None;
        device.CreateVertexShader(&vs_bin, None, Some(&mut vs)).map_err(|e| format!("CreateVS: {e}"))?;
        let vs = vs.ok_or("VS None")?;
        let mut ps_y: Option<ID3D11PixelShader> = None;
        device.CreatePixelShader(&psy_bin, None, Some(&mut ps_y)).map_err(|e| format!("CreatePS_Y: {e}"))?;
        let ps_y = ps_y.ok_or("PS_Y None")?;
        let mut ps_uv: Option<ID3D11PixelShader> = None;
        device.CreatePixelShader(&psuv_bin, None, Some(&mut ps_uv)).map_err(|e| format!("CreatePS_UV: {e}"))?;
        let ps_uv = ps_uv.ok_or("PS_UV None")?;

        let mk_sampler = |filter| -> Result<ID3D11SamplerState, String> {
            let desc = D3D11_SAMPLER_DESC {
                Filter: filter,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                ComparisonFunc: D3D11_COMPARISON_NEVER,
                MaxLOD: f32::MAX,
                ..Default::default()
            };
            let mut s: Option<ID3D11SamplerState> = None;
            device.CreateSamplerState(&desc, Some(&mut s)).map_err(|e| format!("CreateSampler: {e}"))?;
            s.ok_or_else(|| "Sampler None".to_string())
        };
        let smp_lin = mk_sampler(D3D11_FILTER_MIN_MAG_MIP_LINEAR)?;
        let smp_pt = mk_sampler(D3D11_FILTER_MIN_MAG_MIP_POINT)?;

        let cb_desc = D3D11_BUFFER_DESC {
            ByteWidth: std::mem::size_of::<ShaderParams>() as u32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        let mut cbuf: Option<ID3D11Buffer> = None;
        device.CreateBuffer(&cb_desc, None, Some(&mut cbuf)).map_err(|e| format!("CreateCB: {e}"))?;
        let cbuf = cbuf.ok_or("CB None")?;

        // Create 4-slot NV12 texture pool with dual R8_UNORM (Y) and R8G8_UNORM (UV) RTVs.
        struct Nv12Slot {
            tex: ID3D11Texture2D,
            rtv_y: ID3D11RenderTargetView,
            rtv_uv: ID3D11RenderTargetView,
        }
        let mut nv12_pool = Vec::with_capacity(4);
        for _ in 0..4 {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: out_w,
                Height: out_h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                ..Default::default()
            };
            let mut tex: Option<ID3D11Texture2D> = None;
            device.CreateTexture2D(&desc, None, Some(&mut tex)).map_err(|e| format!("CreateNV12: {e}"))?;
            let tex = tex.ok_or("NV12 None")?;
            let rtv_y_desc = D3D11_RENDER_TARGET_VIEW_DESC {
                Format: DXGI_FORMAT_R8_UNORM,
                ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_RENDER_TARGET_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_RTV { MipSlice: 0 },
                },
            };
            let mut rtv_y: Option<ID3D11RenderTargetView> = None;
            device.CreateRenderTargetView(&tex, Some(&rtv_y_desc), Some(&mut rtv_y)).map_err(|e| format!("CreateRTV_Y: {e}"))?;
            let rtv_uv_desc = D3D11_RENDER_TARGET_VIEW_DESC {
                Format: DXGI_FORMAT_R8G8_UNORM,
                ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_RENDER_TARGET_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_RTV { MipSlice: 0 },
                },
            };
            let mut rtv_uv: Option<ID3D11RenderTargetView> = None;
            device.CreateRenderTargetView(&tex, Some(&rtv_uv_desc), Some(&mut rtv_uv)).map_err(|e| format!("CreateRTV_UV: {e}"))?;
            nv12_pool.push(Nv12Slot {
                tex,
                rtv_y: rtv_y.ok_or("RTV_Y None")?,
                rtv_uv: rtv_uv.ok_or("RTV_UV None")?,
            });
        }

        // Create DXGI device manager and find hardware encoder MFT.
        let mut reset_token = 0u32;
        let mut mgr: Option<IMFDXGIDeviceManager> = None;
        MFCreateDXGIDeviceManager(&mut reset_token, &mut mgr)
            .map_err(|e| format!("MFCreateDXGIDeviceManager: {e}"))?;
        let mgr = mgr.ok_or("DXGI manager None")?;
        mgr.ResetDevice(&device, reset_token)
            .map_err(|e| format!("ResetDevice: {e}"))?;

        let est = estimate_ram_usage(cfg, mon_w, mon_h, total_ram_mb);
        let avg_bps = if matches!(cfg.quality_preset, QualityPreset::Custom) {
            cfg.manual_bitrate_mbps.clamp(2, 200) * 1_000_000
        } else {
            ((est.effective_mbps * 1_000_000.0) as u32).clamp(4_000_000, 120_000_000)
        };

        let activate_encoder = |codec: NativeCodec| -> Result<(IMFTransform, bool, bool), String> {
            let out_subtype = match codec {
                NativeCodec::Av1 => MFVideoFormat_AV1,
                NativeCodec::Hevc => MFVideoFormat_HEVC,
                NativeCodec::H264 => MFVideoFormat_H264,
            };
            let in_info = MFT_REGISTER_TYPE_INFO {
                guidMajorType: MFMediaType_Video,
                guidSubtype: MFVideoFormat_NV12,
            };
            let out_info = MFT_REGISTER_TYPE_INFO {
                guidMajorType: MFMediaType_Video,
                guidSubtype: out_subtype,
            };
            let mut ptr: *mut Option<IMFActivate> = std::ptr::null_mut();
            let mut count = 0u32;
            let enum_flags = MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER;
            MFTEnumEx(
                MFT_CATEGORY_VIDEO_ENCODER,
                enum_flags,
                Some(&in_info),
                Some(&out_info),
                &mut ptr,
                &mut count,
            )
            .map_err(|e| format!("MFTEnumEx: {e}"))?;
            if count == 0 || ptr.is_null() {
                if !ptr.is_null() {
                    CoTaskMemFree(Some(ptr as _));
                }
                return Err(format!("No HW encoder MFT for {codec:?}"));
            }
            let mut activates = Vec::with_capacity(count as usize);
            for i in 0..count as usize {
                if let Some(a) = std::ptr::read(ptr.add(i)) {
                    activates.push(a);
                }
            }
            CoTaskMemFree(Some(ptr as _));

            let mut last_mft_err = format!("No usable HW MFT for {codec:?}");
            for act in activates {
                let mft: IMFTransform = match act.ActivateObject() {
                    Ok(m) => m,
                    Err(e) => {
                        last_mft_err = format!("ActivateObject: {e}");
                        continue;
                    }
                };
                let Ok(attrs) = mft.GetAttributes() else {
                    last_mft_err = "GetAttributes failed".to_string();
                    continue;
                };
                let is_async = attrs.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) != 0;
                if is_async && attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1).is_err() {
                    last_mft_err = "Unlock async failed".to_string();
                    continue;
                }
                // Try zero-copy D3D11 first; if AMD/Intel legacy MFT rejects D3D manager,
                // stay inside native_capture using CPU staging NV12 (still zero ffmpeg.exe!).
                let mgr_unk_res: Result<windows::core::IUnknown, _> = mgr.cast();
                let use_d3d = match mgr_unk_res {
                    Ok(mgr_unk) => mft
                        .ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, mgr_unk.as_raw() as usize)
                        .is_ok(),
                    Err(_) => false,
                };

                // Output media type MUST be set before input media type on HW encoder MFTs.
                let set_out = |with_color: bool| -> Result<(), String> {
                    let out_mt: IMFMediaType = MFCreateMediaType().map_err(|e| format!("CreateOutMT: {e}"))?;
                    out_mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(|e| e.to_string())?;
                    out_mt.SetGUID(&MF_MT_SUBTYPE, &out_subtype).map_err(|e| e.to_string())?;
                    out_mt.SetUINT32(&MF_MT_AVG_BITRATE, avg_bps).map_err(|e| e.to_string())?;
                    out_mt.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32).map_err(|e| e.to_string())?;
                    out_mt.SetUINT64(&MF_MT_FRAME_SIZE, pack_u64(out_w, out_h)).map_err(|e| e.to_string())?;
                    out_mt.SetUINT64(&MF_MT_FRAME_RATE, pack_u64(fps, 1)).map_err(|e| e.to_string())?;
                    out_mt.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u64(1, 1)).map_err(|e| e.to_string())?;
                    if with_color {
                        let _ = out_mt.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32);
                        let _ = out_mt.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32);
                        let _ = out_mt.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32);
                        let _ = out_mt.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32);
                    }
                    mft.SetOutputType(0, &out_mt, 0).map_err(|e| format!("SetOutputType: {e}"))
                };
                if let Err(e) = set_out(true).or_else(|_| set_out(false)) {
                    last_mft_err = e;
                    continue;
                }

                let set_in = |with_color: bool| -> Result<(), String> {
                    let in_mt: IMFMediaType = MFCreateMediaType().map_err(|e| format!("CreateInMT: {e}"))?;
                    in_mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(|e| e.to_string())?;
                    in_mt.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12).map_err(|e| e.to_string())?;
                    in_mt.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32).map_err(|e| e.to_string())?;
                    in_mt.SetUINT64(&MF_MT_FRAME_SIZE, pack_u64(out_w, out_h)).map_err(|e| e.to_string())?;
                    in_mt.SetUINT64(&MF_MT_FRAME_RATE, pack_u64(fps, 1)).map_err(|e| e.to_string())?;
                    in_mt.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u64(1, 1)).map_err(|e| e.to_string())?;
                    if !use_d3d {
                        let _ = in_mt.SetUINT32(&MF_MT_DEFAULT_STRIDE, out_w);
                    }
                    if with_color {
                        let _ = in_mt.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32);
                        let _ = in_mt.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32);
                        let _ = in_mt.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32);
                        let _ = in_mt.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32);
                    }
                    mft.SetInputType(0, &in_mt, 0).map_err(|e| format!("SetInputType: {e}"))
                };
                if let Err(e) = set_in(true).or_else(|_| set_in(false)) {
                    last_mft_err = e;
                    continue;
                }

                if let Ok(codec_api) = mft.cast::<ICodecAPI>() {
                    let _ = codec_api.SetValue(&CODECAPI_AVLowLatencyMode, &VARIANT::from(true));
                    let _ = codec_api.SetValue(&CODECAPI_AVEncMPVDefaultBPictureCount, &VARIANT::from(0u32));
                    // 2-second GOP cuts IDR keyframe RAM overhead ~20-30% and eases iGPU load.
                    let _ = codec_api.SetValue(&CODECAPI_AVEncMPVGOPSize, &VARIANT::from(fps.saturating_mul(2)));
                    // Microsoft ICodecAPI: 0 = fastest/lowest latency, 100 = slowest/highest quality.
                    let qvs = if vendor_tag == "nvenc" { 20u32 } else { 0u32 };
                    let _ = codec_api.SetValue(&CODECAPI_AVEncCommonQualityVsSpeed, &VARIANT::from(qvs));
                    let max_bps = (avg_bps.saturating_mul(3) / 2).min(150_000_000);
                    let _ = codec_api.SetValue(&CODECAPI_AVEncCommonMaxBitRate, &VARIANT::from(max_bps));
                    let _ = codec_api.SetValue(&CODECAPI_AVEncCommonBufferSize, &VARIANT::from((avg_bps / 2).max(1_000_000)));
                    let set_vbr = || {
                        let _ = codec_api.SetValue(
                            &CODECAPI_AVEncCommonRateControlMode,
                            &VARIANT::from(eAVEncCommonRateControlMode_UnconstrainedVBR.0 as u32),
                        );
                        let _ = codec_api.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &VARIANT::from(avg_bps));
                    };
                    if matches!(cfg.quality_preset, QualityPreset::Custom) {
                        set_vbr();
                    } else {
                        let q: u32 = match cfg.quality_preset {
                            QualityPreset::High => 66,
                            QualityPreset::Balanced => 58,
                            QualityPreset::Compact => 48,
                            QualityPreset::Custom => 58,
                        };
                        if codec_api
                            .SetValue(
                                &CODECAPI_AVEncCommonRateControlMode,
                                &VARIANT::from(eAVEncCommonRateControlMode_Quality.0 as u32),
                            )
                            .is_err()
                            || codec_api
                                .SetValue(&CODECAPI_AVEncCommonQuality, &VARIANT::from(q))
                                .is_err()
                        {
                            set_vbr();
                        }
                    }
                }

                if mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0).is_err() {
                    last_mft_err = "BEGIN_STREAMING failed".to_string();
                    continue;
                }
                if mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0).is_err() {
                    last_mft_err = "START_OF_STREAM failed".to_string();
                    continue;
                }
                return Ok((mft, is_async, use_d3d));
            }
            Err(last_mft_err)
        };

        let mut chosen = None;
        let mut last_err = String::new();
        for c in codec_preference_order(cfg) {
            match activate_encoder(c) {
                Ok((m, is_async, use_d3d)) => {
                    chosen = Some((c, m, is_async, use_d3d));
                    break;
                }
                Err(e) => last_err = e,
            }
        }
        let (codec, mft, is_async, use_d3d) = chosen.ok_or(last_err)?;

        // Allocate optional CPU-staging texture ONLY when legacy AMD/Intel MFT rejects D3D11 surfaces.
        let staging_nv12: Option<ID3D11Texture2D> = if !use_d3d {
            let sdesc = D3D11_TEXTURE2D_DESC {
                Width: out_w,
                Height: out_h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_STAGING,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..Default::default()
            };
            let mut stex: Option<ID3D11Texture2D> = None;
            device.CreateTexture2D(&sdesc, None, Some(&mut stex)).map_err(|e| format!("CreateStagingNV12: {e}"))?;
            stex
        } else {
            None
        };
        let mut staging_buf: Vec<u8> = if !use_d3d {
            vec![0u8; (out_w * out_h * 3 / 2) as usize]
        } else {
            Vec::new()
        };
        let mut reusable_in: Option<(windows::Win32::Media::MediaFoundation::IMFSample, IMFMediaBuffer)> = None;
        let event_gen: Option<IMFMediaEventGenerator> = if is_async {
            mft.cast().ok()
        } else {
            None
        };
        let out_info = mft.GetOutputStreamInfo(0).map_err(|e| format!("GetOutputStreamInfo: {e}"))?;
        let mft_provides_samples = (out_info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32) != 0;

        // Reset native rings for this clean session and notify CaptureEngine of active encoder.
        let spill_dir = if cfg.buffer_mode == BufferMode::LowRam {
            dirs::data_local_dir().map(|d| d.join("ouClip").join("cache").join("ring"))
        } else {
            None
        };
        native_state.video_ring.lock().set_disk_spill(spill_dir);
        native_state.video_ring.lock().reset_stream(codec, out_w, out_h, fps);
        native_state.sys_pcm.lock().clear();
        native_state.mic_pcm.lock().set_enabled(cfg.audio_mode == AudioMode::SystemAndMic);
        native_state.mic_pcm.lock().clear();
        native_state.active.store(true, Ordering::SeqCst);
        on_encoder_ready(codec.encoder_label(&vendor_tag));

        // Start in-process WASAPI PCM ring threads (ZERO named pipes, ZERO ffmpeg!).
        let audio_stop = Arc::new(AtomicBool::new(false));
        let mut audio_threads = Vec::new();
        audio_threads.push(start_wasapi_pcm_ring(
            native_state.sys_pcm.clone(),
            true,
            cfg.system_device_id.clone(),
            audio_stop.clone(),
        ));
        if cfg.audio_mode == AudioMode::SystemAndMic {
            audio_threads.push(start_wasapi_pcm_ring(
                native_state.mic_pcm.clone(),
                false,
                cfg.mic_device_id.clone(),
                audio_stop.clone(),
            ));
        }

        // Reusable source copy texture + SRV (recreated whenever DXGI resolution/format switches).
        let mut src_copy: Option<(ID3D11Texture2D, ID3D11ShaderResourceView, u32, u32, i32)> = None;
        let mut cursor_tex_srv: Option<(ID3D11Texture2D, ID3D11ShaderResourceView)> = None;
        let mut cur_x = 0i32;
        let mut cur_y = 0i32;
        let mut cur_w = 0u32;
        let mut cur_h = 0u32;
        let mut cur_visible = false;
        let mut shape_buf = Vec::<u8>::new();

        let vp_y = [D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: out_w as f32,
            Height: out_h as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        }];
        let vp_uv = [D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: (out_w / 2) as f32,
            Height: (out_h / 2) as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        }];

        let mut reusable_out: Option<(
            windows::Win32::Media::MediaFoundation::IMFSample,
            IMFMediaBuffer,
            u32,
        )> = None;

        let drain_output = |mft: &IMFTransform,
                            once: bool,
                            reusable: &mut Option<(
            windows::Win32::Media::MediaFoundation::IMFSample,
            IMFMediaBuffer,
            u32,
        )>| {
            loop {
                let sample_opt = if mft_provides_samples {
                    None
                } else {
                    let alloc = out_info.cbSize.max(512 * 1024);
                    if reusable.as_ref().map(|(_, _, cap)| *cap < alloc).unwrap_or(true) {
                        let Ok(s) = MFCreateSample() else { return };
                        let Ok(buf) = MFCreateMemoryBuffer(alloc) else { return };
                        let _ = s.AddBuffer(&buf);
                        *reusable = Some((s, buf, alloc));
                    }
                    if let Some((ref s, ref buf, _)) = reusable {
                        let _ = buf.SetCurrentLength(0);
                        Some(s.clone())
                    } else {
                        return;
                    }
                };
                let mut odb = [MFT_OUTPUT_DATA_BUFFER {
                    dwStreamID: 0,
                    pSample: ManuallyDrop::new(sample_opt),
                    dwStatus: 0,
                    pEvents: ManuallyDrop::new(None),
                }];
                let mut status = 0u32;
                let res = mft.ProcessOutput(0, &mut odb, &mut status);
                let out_sample = ManuallyDrop::take(&mut odb[0].pSample);
                let _ = ManuallyDrop::take(&mut odb[0].pEvents);
                match res {
                    Ok(()) => {
                        if let Some(sample) = out_sample {
                            if let Ok(buf) = sample.ConvertToContiguousBuffer() {
                                let mut p_data = std::ptr::null_mut();
                                let mut cur_len = 0u32;
                                if buf.Lock(&mut p_data, None, Some(&mut cur_len)).is_ok() {
                                    if cur_len > 0 && !p_data.is_null() {
                                        let slice = std::slice::from_raw_parts(p_data, cur_len as usize);
                                        let is_key = sample.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) != 0;
                                        let ts_ms = Local::now().timestamp_millis();
                                        if native_state.video_ring.lock().push_packet_raw(slice, is_key, ts_ms) {
                                            if let Some(m) = native_state.manual.lock().as_mut() {
                                                if !m.metas.is_empty() || is_key {
                                                    let offset = m.bytes.len() as u32;
                                                    m.bytes.extend_from_slice(slice);
                                                    m.metas.push(PacketMeta {
                                                        offset,
                                                        len: cur_len,
                                                        is_key,
                                                        ts_ms,
                                                    });
                                                }
                                            }
                                        }
                                    }
                                    let _ = buf.Unlock();
                                }
                            }
                        }
                        if once {
                            break;
                        }
                    }
                    Err(e) if e.code().0 as u32 == MF_E_TRANSFORM_NEED_MORE_INPUT.0 as u32 => break,
                    Err(_) => break,
                }
            }
        };

        let mut need_input: usize = if is_async { 0 } else { 1 };
        let frame_dur_ns = 1_000_000_000u64 / fps as u64;
        let frame_dur_hns = 10_000_000i64 / fps as i64;
        let mut frame_idx: u64 = 0;
        let mut slot_idx: usize = 0;
        let session_start = Instant::now();
        let mut next_deadline = session_start;

        let drain_events = |need_input: &mut usize,
                            reusable: &mut Option<(
            windows::Win32::Media::MediaFoundation::IMFSample,
            IMFMediaBuffer,
            u32,
        )>| {
            if let Some(eg) = &event_gen {
                loop {
                    match eg.GetEvent(MF_EVENT_FLAG_NO_WAIT) {
                        Ok(ev) => {
                            let ty = ev.GetType().unwrap_or(0);
                            if ty == METransformNeedInput.0 as u32 {
                                *need_input += 1;
                            } else if ty == METransformHaveOutput.0 as u32 {
                                drain_output(&mft, true, reusable);
                            }
                        }
                        Err(e) if e.code().0 as u32 == MF_E_NO_EVENTS_AVAILABLE.0 as u32 => break,
                        Err(_) => break,
                    }
                }
            }
        };

        let mut last_rendered_slot: Option<usize> = None;
        let mut frame_dirty = true;

        // Main constant-FPS zero-copy GPU capture loop!
        while !stop_flag.load(Ordering::Relaxed) && !restart_flag.load(Ordering::Relaxed) {
            // Drain async MFT events first (never block).
            drain_events(&mut need_input, &mut reusable_out);

            // Pace strictly to target FPS (sleep until ~1.5ms before deadline, tiny spin for <0.1ms precision).
            let now = Instant::now();
            if now < next_deadline {
                let rem = next_deadline - now;
                if rem > Duration::from_millis(2) {
                    std::thread::sleep(rem - Duration::from_millis(1));
                }
                while Instant::now() < next_deadline {
                    std::hint::spin_loop();
                }
            }
            next_deadline += Duration::from_nanos(frame_dur_ns);
            let now2 = Instant::now();
            if now2 > next_deadline + Duration::from_millis(50) {
                next_deadline = now2;
            }

            // Acquire latest desktop frame without blocking (timeout=0 -> reuse previous frame if screen unchanged!).
            let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut res_opt: Option<IDXGIResource> = None;
            match dupl.AcquireNextFrame(0, &mut frame_info, &mut res_opt) {
                Ok(()) => {
                    if frame_info.LastMouseUpdateTime != 0 {
                        cur_visible = frame_info.PointerPosition.Visible.as_bool();
                        cur_x = frame_info.PointerPosition.Position.x;
                        cur_y = frame_info.PointerPosition.Position.y;
                        frame_dirty = true;
                    }
                    if frame_info.PointerShapeBufferSize > 0 {
                        frame_dirty = true;
                        shape_buf.resize(frame_info.PointerShapeBufferSize as usize, 0);
                        let mut required = 0u32;
                        let mut sinfo = DXGI_OUTDUPL_POINTER_SHAPE_INFO::default();
                        if dupl
                            .GetFramePointerShape(
                                shape_buf.len() as u32,
                                shape_buf.as_mut_ptr() as _,
                                &mut required,
                                &mut sinfo,
                            )
                            .is_ok()
                        {
                            let sw = sinfo.Width.max(1);
                            let sh = if sinfo.Type == DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MONOCHROME.0 as u32 {
                                (sinfo.Height / 2).max(1)
                            } else {
                                sinfo.Height.max(1)
                            };
                            let mut rgba = vec![0u8; (sw * sh * 4) as usize];
                            if sinfo.Type == DXGI_OUTDUPL_POINTER_SHAPE_TYPE_COLOR.0 as u32 {
                                let pitch = sinfo.Pitch as usize;
                                for y in 0..sh as usize {
                                    let src_row = &shape_buf[y * pitch..];
                                    let dst_row = &mut rgba[y * sw as usize * 4..];
                                    let copy_len = (sw as usize * 4).min(src_row.len()).min(dst_row.len());
                                    dst_row[..copy_len].copy_from_slice(&src_row[..copy_len]);
                                }
                            } else if sinfo.Type == DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MASKED_COLOR.0 as u32 {
                                let pitch = sinfo.Pitch as usize;
                                for y in 0..sh as usize {
                                    for x in 0..sw as usize {
                                        let si = y * pitch + x * 4;
                                        let di = (y * sw as usize + x) * 4;
                                        if si + 3 < shape_buf.len() {
                                            rgba[di] = shape_buf[si];
                                            rgba[di + 1] = shape_buf[si + 1];
                                            rgba[di + 2] = shape_buf[si + 2];
                                            rgba[di + 3] = if shape_buf[si + 3] == 0 { 255 } else { 180 };
                                        }
                                    }
                                }
                            } else if sinfo.Type == DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MONOCHROME.0 as u32 {
                                let pitch = sinfo.Pitch as usize;
                                for y in 0..sh as usize {
                                    for x in 0..sw as usize {
                                        let byte_idx = x / 8;
                                        let bit = 7 - (x % 8);
                                        let and_i = y * pitch + byte_idx;
                                        let xor_i = (y + sh as usize) * pitch + byte_idx;
                                        let and_b = if and_i < shape_buf.len() { (shape_buf[and_i] >> bit) & 1 } else { 1 };
                                        let xor_b = if xor_i < shape_buf.len() { (shape_buf[xor_i] >> bit) & 1 } else { 0 };
                                        let di = (y * sw as usize + x) * 4;
                                        if and_b == 0 && xor_b == 0 {
                                            rgba[di..di + 4].copy_from_slice(&[0, 0, 0, 255]);
                                        } else if and_b == 0 && xor_b == 1 {
                                            rgba[di..di + 4].copy_from_slice(&[255, 255, 255, 255]);
                                        } else if and_b == 1 && xor_b == 1 {
                                            rgba[di..di + 4].copy_from_slice(&[240, 240, 240, 220]);
                                        }
                                    }
                                }
                            }
                            let cdesc = D3D11_TEXTURE2D_DESC {
                                Width: sw,
                                Height: sh,
                                MipLevels: 1,
                                ArraySize: 1,
                                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                                Usage: D3D11_USAGE_DEFAULT,
                                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                                ..Default::default()
                            };
                            let init_data = D3D11_SUBRESOURCE_DATA {
                                pSysMem: rgba.as_ptr() as _,
                                SysMemPitch: sw * 4,
                                SysMemSlicePitch: 0,
                            };
                            let mut ct: Option<ID3D11Texture2D> = None;
                            if device.CreateTexture2D(&cdesc, Some(&init_data), Some(&mut ct)).is_ok() {
                                if let Some(ct_tex) = ct {
                                    let mut csrv: Option<ID3D11ShaderResourceView> = None;
                                    if device.CreateShaderResourceView(&ct_tex, None, Some(&mut csrv)).is_ok() {
                                        if let Some(s) = csrv {
                                            cursor_tex_srv = Some((ct_tex, s));
                                            cur_w = sw;
                                            cur_h = sh;
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if let Some(res) = res_opt {
                        if let Ok(tex) = res.cast::<ID3D11Texture2D>() {
                            let mut d = D3D11_TEXTURE2D_DESC::default();
                            tex.GetDesc(&mut d);
                            let recreate = match &src_copy {
                                Some((_, _, cw, ch, cf)) => *cw != d.Width || *ch != d.Height || *cf != d.Format.0,
                                None => true,
                            };
                            if recreate {
                                let cdesc = D3D11_TEXTURE2D_DESC {
                                    Width: d.Width,
                                    Height: d.Height,
                                    MipLevels: 1,
                                    ArraySize: 1,
                                    Format: d.Format,
                                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                                    Usage: D3D11_USAGE_DEFAULT,
                                    BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                                    ..Default::default()
                                };
                                let mut ctex: Option<ID3D11Texture2D> = None;
                                if device.CreateTexture2D(&cdesc, None, Some(&mut ctex)).is_ok() {
                                    if let Some(ctex) = ctex {
                                        let sdesc = D3D11_SHADER_RESOURCE_VIEW_DESC {
                                            Format: d.Format,
                                            ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
                                            Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                                                Texture2D: D3D11_TEX2D_SRV {
                                                    MostDetailedMip: 0,
                                                    MipLevels: 1,
                                                },
                                            },
                                        };
                                        let mut ssrv: Option<ID3D11ShaderResourceView> = None;
                                        if device.CreateShaderResourceView(&ctex, Some(&sdesc), Some(&mut ssrv)).is_ok() {
                                            if let Some(ssrv) = ssrv {
                                                src_copy = Some((ctex, ssrv, d.Width, d.Height, d.Format.0));
                                            }
                                        }
                                    }
                                }
                            }
                            if let Some((ref ctex, _, _, _, _)) = src_copy {
                                context.CopyResource(ctex, &tex);
                                frame_dirty = true;
                            }
                        }
                    }
                    let _ = dupl.ReleaseFrame();
                }
                Err(e) if e.code().0 as u32 == DXGI_ERROR_WAIT_TIMEOUT.0 as u32 => {}
                Err(e) if e.code().0 as u32 == DXGI_ERROR_ACCESS_LOST.0 as u32 => {
                    std::thread::sleep(Duration::from_millis(120));
                    match create_dupl(&output1) {
                        Ok(d) => dupl = d,
                        Err(_) => break,
                    }
                    continue;
                }
                Err(_) => break,
            }

            let Some((_, ref src_srv, sw, sh, sfmt)) = src_copy else {
                continue;
            };
            if is_async && need_input == 0 {
                // Re-drain events that arrived during the frame-pacing sleep before skipping this slot.
                drain_events(&mut need_input, &mut reusable_out);
                if need_input == 0 {
                    let max_wait = Duration::from_nanos((frame_dur_ns / 3).min(2_000_000));
                    let wait_deadline = Instant::now() + max_wait;
                    while need_input == 0 && Instant::now() < wait_deadline {
                        std::thread::sleep(Duration::from_micros(250));
                        drain_events(&mut need_input, &mut reusable_out);
                    }
                }
                if need_input == 0 {
                    continue;
                }
            }

            // Skip both HLSL passes completely on static frames (huge win for AMD/Intel iGPUs!).
            let rendered_idx = if frame_dirty || last_rendered_slot.is_none() {
                let is_hdr = sfmt == DXGI_FORMAT_R16G16B16A16_FLOAT.0;
                let sdr_scale = (sdr_white_nits as f32 / 80.0).clamp(1.0, 12.5);
                let params = ShaderParams {
                    inv_sdr_white: if is_hdr { 1.0 / sdr_scale } else { 1.0 },
                    is_hdr: if is_hdr { 1 } else { 0 },
                    tex_w: sw as f32,
                    tex_h: sh as f32,
                    cur_x: cur_x as f32,
                    cur_y: cur_y as f32,
                    cur_w: cur_w as f32,
                    cur_h: cur_h as f32,
                    cur_visible: if cur_visible && cursor_tex_srv.is_some() { 1 } else { 0 },
                    _pad0: 0,
                    _pad1: 0,
                    _pad2: 0,
                };
                context.UpdateSubresource(&cbuf, 0, None, &params as *const _ as _, 0, 0);

                let idx = slot_idx;
                let slot = &nv12_pool[idx];
                slot_idx = (slot_idx + 1) % nv12_pool.len();

                context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                context.IASetInputLayout(None);
                context.VSSetShader(&vs, None);
                context.PSSetConstantBuffers(0, Some(&[Some(cbuf.clone())]));
                let srvs = [
                    Some(src_srv.clone()),
                    cursor_tex_srv.as_ref().map(|(_, s)| s.clone()),
                ];
                context.PSSetShaderResources(0, Some(&srvs));
                context.PSSetSamplers(0, Some(&[Some(smp_lin.clone()), Some(smp_pt.clone())]));

                // Pass 1: Y plane
                context.RSSetViewports(Some(&vp_y));
                context.OMSetRenderTargets(Some(&[Some(slot.rtv_y.clone())]), None);
                context.PSSetShader(&ps_y, None);
                context.Draw(3, 0);

                // Pass 2: UV plane
                context.RSSetViewports(Some(&vp_uv));
                context.OMSetRenderTargets(Some(&[Some(slot.rtv_uv.clone())]), None);
                context.PSSetShader(&ps_uv, None);
                context.Draw(3, 0);

                // Unbind RTVs/SRVs before handing NV12 surface to MFT or staging copy.
                context.OMSetRenderTargets(None, None);
                context.PSSetShaderResources(0, Some(&[None, None]));

                if let Some(ref stex) = staging_nv12 {
                    context.CopyResource(stex, &slot.tex);
                    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                    if context.Map(stex, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).is_ok() {
                        let pitch = mapped.RowPitch as usize;
                        let src = mapped.pData as *const u8;
                        let y_len = (out_w * out_h) as usize;
                        let w_us = out_w as usize;
                        for row in 0..out_h as usize {
                            let srow = std::slice::from_raw_parts(src.add(row * pitch), w_us);
                            staging_buf[row * w_us..(row + 1) * w_us].copy_from_slice(srow);
                        }
                        let uv_src = src.add((out_h as usize) * pitch);
                        for row in 0..(out_h / 2) as usize {
                            let srow = std::slice::from_raw_parts(uv_src.add(row * pitch), w_us);
                            staging_buf[y_len + row * w_us..y_len + (row + 1) * w_us].copy_from_slice(srow);
                        }
                        context.Unmap(stex, 0);
                    }
                }

                last_rendered_slot = Some(idx);
                frame_dirty = false;
                idx
            } else {
                last_rendered_slot.unwrap()
            };

            let slot = &nv12_pool[rendered_idx];
            let pts_hns = (frame_idx as i64) * frame_dur_hns;

            let sample = if use_d3d {
                let Ok(media_buf): Result<IMFMediaBuffer, _> =
                    MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, &slot.tex, 0, false)
                else {
                    continue;
                };
                let _ = media_buf.SetCurrentLength(out_w * out_h * 3 / 2);
                let Ok(s) = MFCreateSample() else { continue };
                let _ = s.AddBuffer(&media_buf);
                s
            } else {
                if reusable_in.is_none() {
                    let Ok(s) = MFCreateSample() else { continue };
                    let Ok(b) = MFCreateMemoryBuffer(staging_buf.len() as u32) else { continue };
                    let _ = s.AddBuffer(&b);
                    reusable_in = Some((s, b));
                }
                let Some((ref s, ref b)) = reusable_in else { continue };
                let mut dst_ptr = std::ptr::null_mut();
                if b.Lock(&mut dst_ptr, None, None).is_ok() && !dst_ptr.is_null() {
                    std::ptr::copy_nonoverlapping(staging_buf.as_ptr(), dst_ptr, staging_buf.len());
                    let _ = b.Unlock();
                    let _ = b.SetCurrentLength(staging_buf.len() as u32);
                }
                s.clone()
            };
            let _ = sample.SetSampleTime(pts_hns);
            let _ = sample.SetSampleDuration(frame_dur_hns);

            if mft.ProcessInput(0, &sample, 0).is_ok() {
                frame_idx += 1;
                if is_async {
                    need_input = need_input.saturating_sub(1);
                } else {
                    drain_output(&mft, false, &mut reusable_out);
                }
            }
        }

        // Clean shutdown: drain & stop audio threads and release D3D manager from MFT.
        audio_stop.store(true, Ordering::SeqCst);
        for t in audio_threads {
            let _ = t.join();
        }
        let _ = mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
        let _ = mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, 0);
        native_state.active.store(false, Ordering::SeqCst);
        Ok(())
    }
}

#[cfg(not(windows))]
pub fn run_native_session(
    _cfg: &AppConfig,
    _monitor_index: u32,
    _sdr_white_nits: u32,
    _total_ram_mb: u64,
    _native_state: &Arc<NativeState>,
    _stop_flag: &Arc<AtomicBool>,
    _restart_flag: &Arc<AtomicBool>,
    _on_encoder_ready: impl FnOnce(String),
) -> Result<(), String> {
    Err("Native DXGI capture is Windows-only".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ima_adpcm_ring_roundtrip_and_compression() {
        let mut ring = PcmRingBuffer::new(10);
        // Verify ~4x memory reduction vs raw s16le (16s * 48kHz * 4B = 3.07 MB raw).
        assert!(ring.ram_bytes() < 1_000_000);

        let mut samples = Vec::with_capacity(4800 * 2);
        for i in 0..4800 {
            let t = i as f32 / 48_000.0;
            let s = ((t * 440.0 * std::f32::consts::TAU).sin() * 12_000.0) as i16;
            samples.push(s);
            samples.push(s);
        }
        for chunk in 0..10 {
            let start = chunk * 480 * 2;
            ring.push_s16_samples(1000 + (chunk as i64) * 10, &samples[start..start + 480 * 2]);
        }
        let decoded = ring.snapshot_range(1000, 1100);
        assert_eq!(decoded.len(), 4800 * 4);

        let mut err_sq = 0.0f64;
        let mut sig_sq = 0.0f64;
        for (i, &orig) in samples.iter().enumerate() {
            let rec = i16::from_le_bytes([decoded[i * 2], decoded[i * 2 + 1]]) as f64;
            let o = orig as f64;
            err_sq += (o - rec) * (o - rec);
            sig_sq += o * o;
        }
        let snr = 10.0 * (sig_sq / err_sq.max(1.0)).log10();
        assert!(snr > 30.0, "IMA-ADPCM SNR too low: {snr:.1} dB");
    }

    #[test]
    fn video_ring_low_ram_disk_spill_and_cleanup() {
        let dir = std::env::temp_dir().join(format!("ouclip_test_ring_{}", std::process::id()));
        let mut ring = NativeVideoRing::new(10, 64 * 1024 * 1024, Some(dir.clone()));
        let key_frame = vec![0xAAu8; 4096];
        let p_frame = vec![0xBBu8; 1024];

        assert!(ring.push_packet_raw(&key_frame, true, 1000));
        assert!(ring.push_packet_raw(&p_frame, false, 1050));
        assert!(ring.push_packet_raw(&key_frame, true, 2000)); // spills GOP 1 to disk!
        assert!(ring.push_packet_raw(&p_frame, false, 2050));

        let (_dur, ram_bytes) = ring.stats();
        // Only pending GOP 2 (~5120 bytes) stays in RAM; GOP 1 is on disk!
        assert_eq!(ram_bytes, 5120);

        let snap = ring.snapshot_replay(2050, 10, false).unwrap();
        assert_eq!(snap.metas.len(), 4);
        assert_eq!(snap.bytes.len(), 10240);

        drop(ring);
        let remaining = std::fs::read_dir(&dir)
            .map(|it| it.count())
            .unwrap_or(0);
        assert_eq!(remaining, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
