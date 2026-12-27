use crate::models::{AudioDeviceInfo, MicDenoise};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

/// Embedded RNNoise GRU neural speech model (`std.rnnn`, ~296 KB) — works 100% offline.
static RNNOISE_STD_MODEL: &[u8] = include_bytes!("../models/std.rnnn");

/// Extracts `std.rnnn` into `%LOCALAPPDATA%\ouClip\models\std.rnnn` once and returns an ffmpeg-escaped path.
fn ensure_rnnoise_model() -> Option<String> {
    let dir = dirs::data_local_dir()?.join("ouClip").join("models");
    let path = dir.join("std.rnnn");
    let up_to_date = std::fs::metadata(&path)
        .map(|m| m.len() == RNNOISE_STD_MODEL.len() as u64)
        .unwrap_or(false);
    if !up_to_date {
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(&path, RNNOISE_STD_MODEL).ok()?;
    }
    Some(
        path.to_string_lossy()
            .replace('\\', "/")
            .replace(':', "\\:")
            .replace('\'', "\\'"),
    )
}

/// Returns the ffmpeg audio filter chain for microphone noise suppression.
/// `Krisp` / `Strong` / `Medium` use the embedded RNNoise neural network (`arnndn`).
pub fn mic_denoise_filter(level: &MicDenoise) -> Option<String> {
    match level {
        MicDenoise::Off => None,
        MicDenoise::Light => Some("highpass=f=80,lowpass=f=13500,afftdn=nf=-28:nr=8".to_string()),
        MicDenoise::Medium => {
            if let Some(m) = ensure_rnnoise_model() {
                Some(format!("highpass=f=80,arnndn=m='{m}':mix=0.72"))
            } else {
                Some("highpass=f=90,lowpass=f=12000,anlmdn=s=7:p=0.002:r=0.002:m=15,afftdn=nf=-22".to_string())
            }
        }
        MicDenoise::Strong => {
            if let Some(m) = ensure_rnnoise_model() {
                // No aggressive agate here so quiet microphones stay fully audible.
                Some(format!(
                    "highpass=f=80,lowpass=f=14500,arnndn=m='{m}':mix=0.92,alimiter=limit=0.95"
                ))
            } else {
                Some("highpass=f=100,lowpass=f=11000,afftdn=nr=14:nf=-30:tn=1,alimiter=limit=0.95".to_string())
            }
        }
        MicDenoise::Krisp => {
            if let Some(m) = ensure_rnnoise_model() {
                // Measured +23.3 dB SNR improvement (noise -59.4 -> -83.2 dB, speech -17.7 -> -18.2 dB).
                Some(format!(
                    "highpass=f=85,lowpass=f=13500,arnndn=m='{m}':mix=1.0,afftdn=nf=-36:nr=10,alimiter=limit=0.95"
                ))
            } else {
                Some("highpass=f=95,lowpass=f=12500,afftdn=nr=18:nf=-34:tn=1,alimiter=limit=0.95".to_string())
            }
        }
    }
}

/// Records `duration_secs` of raw 48kHz stereo f32le IEEE-float WAV from the selected WASAPI mic.
#[cfg(windows)]
pub fn record_mic_wav(
    device_id: Option<String>,
    out_wav: &Path,
    duration_secs: f32,
) -> Result<(), String> {
    use std::collections::VecDeque;
    use std::io::Write;
    use std::time::{Duration, Instant};
    use wasapi::{initialize_mta, Direction, SampleType, StreamMode, WaveFormat};

    const SAMPLE_RATE: usize = 48_000;
    const CHANNELS: usize = 2;
    const BYTES_PER_FRAME: usize = CHANNELS * 4;

    let _ = initialize_mta();
    let device = find_device_by_id(&Direction::Capture, device_id.as_deref())
        .ok_or_else(|| "Микрофон не найден".to_string())?;
    let mut client = device
        .get_iaudioclient()
        .map_err(|e| format!("WASAPI client error: {e}"))?;
    let format = WaveFormat::new(32, 32, &SampleType::Float, SAMPLE_RATE, CHANNELS, None);
    let mode = StreamMode::PollingShared {
        autoconvert: true,
        buffer_duration_hns: 1_000_000,
    };
    client
        .initialize_client(&format, &Direction::Capture, &mode)
        .map_err(|e| format!("WASAPI init error: {e}"))?;
    let capture = client
        .get_audiocaptureclient()
        .map_err(|e| format!("WASAPI capture error: {e}"))?;
    client
        .start_stream()
        .map_err(|e| format!("WASAPI start error: {e}"))?;

    let target_ms = (duration_secs.clamp(1.0, 15.0) * 1000.0) as u64;
    let mut raw_deque: VecDeque<u8> = VecDeque::with_capacity(SAMPLE_RATE * BYTES_PER_FRAME * 2);
    let mut pcm = Vec::<u8>::with_capacity(SAMPLE_RATE * BYTES_PER_FRAME * 6);
    let start = Instant::now();
    let silence_10ms = vec![0u8; SAMPLE_RATE / 100 * BYTES_PER_FRAME];

    while start.elapsed() < Duration::from_millis(target_ms) {
        loop {
            match capture.get_next_packet_size() {
                Ok(Some(frames)) if frames > 0 => {
                    if capture.read_from_device_to_deque(&mut raw_deque).is_err() {
                        break;
                    }
                }
                _ => break,
            }
        }
        let take = (raw_deque.len() / BYTES_PER_FRAME) * BYTES_PER_FRAME;
        if take > 0 {
            pcm.extend(raw_deque.drain(..take));
        } else {
            let expected_bytes = (start.elapsed().as_secs_f64() * SAMPLE_RATE as f64) as usize * BYTES_PER_FRAME;
            if expected_bytes > pcm.len() + silence_10ms.len() {
                pcm.extend_from_slice(&silence_10ms);
            } else {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }

    let _ = client.stop_stream();

    if let Some(parent) = out_wav.parent() {
        let _ = std::fs::create_dir_all(parent);
    }

    // Write IEEE-float (audio format = 3) stereo 48kHz WAV header.
    let data_len = pcm.len() as u32;
    let byte_rate = (SAMPLE_RATE * BYTES_PER_FRAME) as u32;
    let block_align = BYTES_PER_FRAME as u16;
    let mut file = std::fs::File::create(out_wav).map_err(|e| format!("WAV create error: {e}"))?;
    let mut hdr = Vec::with_capacity(44);
    hdr.extend_from_slice(b"RIFF");
    hdr.extend_from_slice(&(36u32.saturating_add(data_len)).to_le_bytes());
    hdr.extend_from_slice(b"WAVE");
    hdr.extend_from_slice(b"fmt ");
    hdr.extend_from_slice(&16u32.to_le_bytes()); // PCM fmt chunk size
    hdr.extend_from_slice(&3u16.to_le_bytes()); // WAVE_FORMAT_IEEE_FLOAT
    hdr.extend_from_slice(&(CHANNELS as u16).to_le_bytes());
    hdr.extend_from_slice(&(SAMPLE_RATE as u32).to_le_bytes());
    hdr.extend_from_slice(&byte_rate.to_le_bytes());
    hdr.extend_from_slice(&block_align.to_le_bytes());
    hdr.extend_from_slice(&32u16.to_le_bytes()); // bits per sample
    hdr.extend_from_slice(b"data");
    hdr.extend_from_slice(&data_len.to_le_bytes());
    file.write_all(&hdr).map_err(|e| format!("WAV header error: {e}"))?;
    file.write_all(&pcm).map_err(|e| format!("WAV write error: {e}"))?;
    Ok(())
}

#[cfg(not(windows))]
pub fn record_mic_wav(
    _device_id: Option<String>,
    _out_wav: &Path,
    _duration_secs: f32,
) -> Result<(), String> {
    Err("Тест микрофона поддерживается только на Windows".to_string())
}

pub struct PipeAudioSession {
    stop_flag: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl PipeAudioSession {
    pub fn stop(mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[cfg(windows)]
pub fn list_audio_devices() -> (Vec<AudioDeviceInfo>, Vec<AudioDeviceInfo>) {
    use wasapi::{initialize_mta, Direction};

    let _ = initialize_mta();
    let outputs = collect_devices(Direction::Render);
    let inputs = collect_devices(Direction::Capture);
    (outputs, inputs)
}

#[cfg(windows)]
fn collect_devices(dir: wasapi::Direction) -> Vec<AudioDeviceInfo> {
    let default_id = wasapi::get_default_device(&dir)
        .ok()
        .and_then(|d| d.get_id().ok());
    let Ok(coll) = wasapi::DeviceCollection::new(&dir) else {
        return Vec::new();
    };
    let Ok(count) = coll.get_nbr_devices() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for i in 0..count {
        let Ok(dev) = coll.get_device_at_index(i) else {
            continue;
        };
        let Ok(id) = dev.get_id() else {
            continue;
        };
        let name = dev
            .get_friendlyname()
            .unwrap_or_else(|_| "Audio Device".to_string());
        let is_default = default_id.as_deref() == Some(id.as_str());
        out.push(AudioDeviceInfo {
            id,
            name,
            is_default,
        });
    }
    out.sort_by_key(|d| (!d.is_default, d.name.clone()));
    out
}

#[cfg(windows)]
fn find_device_by_id(dir: &wasapi::Direction, target_id: Option<&str>) -> Option<wasapi::Device> {
    if let Some(want) = target_id.filter(|s| !s.is_empty()) {
        if let Ok(coll) = wasapi::DeviceCollection::new(dir) {
            if let Ok(count) = coll.get_nbr_devices() {
                for i in 0..count {
                    if let Ok(dev) = coll.get_device_at_index(i) {
                        if dev.get_id().ok().as_deref() == Some(want) {
                            return Some(dev);
                        }
                    }
                }
            }
        }
    }
    wasapi::get_default_device(dir).ok()
}

#[cfg(not(windows))]
pub fn list_audio_devices() -> (Vec<AudioDeviceInfo>, Vec<AudioDeviceInfo>) {
    (Vec::new(), Vec::new())
}

/// Captures WASAPI Loopback (system output) or Microphone into a Windows Named Pipe as
/// raw `f32le` 48kHz stereo PCM. Pads silence continuously so ffmpeg never stalls.
#[cfg(windows)]
pub fn start_wasapi_pipe_writer(
    pipe_name: String,
    is_loopback: bool,
    device_id: Option<String>,
) -> PipeAudioSession {
    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_clone = stop_flag.clone();

    let handle = std::thread::spawn(move || {
        use std::collections::VecDeque;
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use std::time::{Duration, Instant};
        use wasapi::{initialize_mta, Direction, SampleType, StreamMode, WaveFormat};
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
        use windows::Win32::Storage::FileSystem::{WriteFile, PIPE_ACCESS_OUTBOUND};
        use windows::Win32::System::Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_NOWAIT,
            PIPE_READMODE_BYTE, PIPE_TYPE_BYTE,
        };

        let _ = initialize_mta();

        let wide_name: Vec<u16> = OsStr::new(&pipe_name)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();

        let pipe_handle: HANDLE = unsafe {
            CreateNamedPipeW(
                PCWSTR(wide_name.as_ptr()),
                PIPE_ACCESS_OUTBOUND,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_NOWAIT,
                1,
                2 * 1024 * 1024, // 2 MB buffer prevents audio starvation during encoder bursts
                0,
                1000,
                None,
            )
        };
        if pipe_handle == INVALID_HANDLE_VALUE || pipe_handle.0.is_null() {
            return;
        }

        // Non-blocking poll for ffmpeg connecting so stop() never hangs.
        let mut connected = false;
        let wait_start = Instant::now();
        while !stop_clone.load(Ordering::SeqCst) && wait_start.elapsed() < Duration::from_secs(15) {
            match unsafe { ConnectNamedPipe(pipe_handle, None) } {
                Ok(()) => {
                    connected = true;
                    break;
                }
                Err(e) => {
                    let code = e.code().0 as u32;
                    if code == 0x8007_0217 {
                        connected = true;
                        break;
                    }
                    if code != 0x8007_0218 {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        }
        if !connected {
            unsafe {
                let _ = CloseHandle(pipe_handle);
            }
            return;
        }

        let write_all = |bytes: &[u8]| -> bool {
            let mut offset = 0usize;
            while offset < bytes.len() && !stop_clone.load(Ordering::SeqCst) {
                let mut written = 0u32;
                let res = unsafe {
                    WriteFile(pipe_handle, Some(&bytes[offset..]), Some(&mut written), None)
                };
                match res {
                    Ok(()) => {
                        if written == 0 {
                            // Pipe buffer is momentarily full while ffmpeg is encoding a heavy burst — keep waiting.
                            std::thread::sleep(Duration::from_millis(2));
                        } else {
                            offset += written as usize;
                        }
                    }
                    Err(e) => {
                        let code = e.code().0 as u32;
                        // ERROR_NO_DATA (0x800700E8) / ERROR_PIPE_BUSY (0x800700E7) / ERROR_IO_PENDING (0x800703E5):
                        // ffmpeg is alive, just temporarily backpressured — never kill the audio track early!
                        if code == 0x8007_00E8 || code == 0x8007_00E7 || code == 0x8007_03E5 {
                            std::thread::sleep(Duration::from_millis(2));
                        } else {
                            // ERROR_BROKEN_PIPE (0x8007006D) or fatal error: ffmpeg closed pipe.
                            return false;
                        }
                    }
                }
            }
            offset == bytes.len()
        };

        // 48 kHz stereo f32le = 8 bytes per frame.
        const SAMPLE_RATE: usize = 48_000;
        const CHANNELS: usize = 2;
        const BYTES_PER_FRAME: usize = CHANNELS * 4;
        let silence_10ms = vec![0u8; SAMPLE_RATE / 100 * BYTES_PER_FRAME];

        let init_wasapi = || {
            let endpoint_dir = if is_loopback {
                Direction::Render
            } else {
                Direction::Capture
            };
            let device = find_device_by_id(&endpoint_dir, device_id.as_deref())?;
            let mut client = device.get_iaudioclient().ok()?;
            let format = WaveFormat::new(32, 32, &SampleType::Float, SAMPLE_RATE, CHANNELS, None);
            let mode = StreamMode::PollingShared {
                autoconvert: true,
                buffer_duration_hns: 1_000_000,
            };
            // Critical: loopback reads from Render device initialized with Direction::Capture.
            client
                .initialize_client(&format, &Direction::Capture, &mode)
                .ok()?;
            let capture = client.get_audiocaptureclient().ok()?;
            client.start_stream().ok()?;
            Some((client, capture))
        };

        let mut wasapi_state = init_wasapi();
        let mut raw_deque: VecDeque<u8> = VecDeque::with_capacity(64 * 1024);
        let mut scratch: Vec<u8> = Vec::with_capacity(64 * 1024);
        let start = Instant::now();
        let mut frames_emitted: u64 = 0;

        while !stop_clone.load(Ordering::SeqCst) {
            if let Some((_, ref capture)) = wasapi_state {
                loop {
                    match capture.get_next_packet_size() {
                        Ok(Some(frames)) if frames > 0 => {
                            if capture.read_from_device_to_deque(&mut raw_deque).is_err() {
                                wasapi_state = None;
                                break;
                            }
                        }
                        Ok(_) => break,
                        Err(_) => {
                            wasapi_state = None;
                            break;
                        }
                    }
                }
            } else if frames_emitted % (SAMPLE_RATE as u64 * 2) == 0 {
                wasapi_state = init_wasapi();
            }

            if !raw_deque.is_empty() {
                let take_len = (raw_deque.len() / BYTES_PER_FRAME) * BYTES_PER_FRAME;
                if take_len > 0 {
                    scratch.clear();
                    scratch.extend(raw_deque.drain(..take_len));
                    if !write_all(&scratch) {
                        break;
                    }
                    frames_emitted += (take_len / BYTES_PER_FRAME) as u64;
                }
            } else {
                // Keep emitting monotonic silence when no audio plays so ffmpeg muxer never stalls.
                let expected_frames = (start.elapsed().as_secs_f64() * SAMPLE_RATE as f64) as u64;
                if expected_frames > frames_emitted + (SAMPLE_RATE as u64 / 50) {
                    if !write_all(&silence_10ms) {
                        break;
                    }
                    frames_emitted += (silence_10ms.len() / BYTES_PER_FRAME) as u64;
                    continue;
                }
                std::thread::sleep(Duration::from_millis(8));
            }
        }

        if let Some((client, _)) = wasapi_state {
            let _ = client.stop_stream();
        }
        unsafe {
            let _ = DisconnectNamedPipe(pipe_handle);
            let _ = CloseHandle(pipe_handle);
        }
    });

    PipeAudioSession {
        stop_flag,
        handle: Some(handle),
    }
}

#[cfg(not(windows))]
pub fn start_wasapi_pipe_writer(
    _pipe_name: String,
    _is_loopback: bool,
    _device_id: Option<String>,
) -> PipeAudioSession {
    PipeAudioSession {
        stop_flag: Arc::new(AtomicBool::new(false)),
        handle: None,
    }
}
