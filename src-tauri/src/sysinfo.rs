use crate::models::{HardwareInfo, MonitorInfo};
use crate::ram_calc::build_recommendations;

pub fn map_friendly_game_name(exe_name: &str, window_title: &str) -> String {
    let lower = exe_name.trim().to_lowercase();
    let mapped = match lower.as_str() {
        "cs2.exe" => Some("Counter-Strike 2"),
        "csgo.exe" => Some("Counter-Strike: GO"),
        "dota2.exe" => Some("Dota 2"),
        "rdr2.exe" => Some("Red Dead Redemption 2"),
        "gta5.exe" | "gta5_enhanced.exe" => Some("Grand Theft Auto V"),
        "valorant-win64-shipping.exe" | "valorant.exe" => Some("VALORANT"),
        "overwatch.exe" => Some("Overwatch 2"),
        "r5apex.exe" => Some("Apex Legends"),
        "fortniteclient-win64-shipping.exe" => Some("Fortnite"),
        "tslgame.exe" => Some("PUBG: BATTLEGROUNDS"),
        "escapefromtarkov.exe" => Some("Escape from Tarkov"),
        "cyberpunk2077.exe" => Some("Cyberpunk 2077"),
        "eldenring.exe" => Some("ELDEN RING"),
        "eurotrucks2.exe" => Some("Euro Truck Simulator 2"),
        "rocketleague.exe" => Some("Rocket League"),
        "rustclient.exe" => Some("Rust"),
        "rainbow6.exe" | "rainbowsix.exe" | "rainbowsix_vulkan.exe" => {
            Some("Rainbow Six Siege")
        }
        "witcher3.exe" => Some("The Witcher 3"),
        "baldur.exe" | "bg3.exe" | "bg3_dx11.exe" => Some("Baldur's Gate 3"),
        "destiny2.exe" => Some("Destiny 2"),
        "warframe.x64.exe" => Some("Warframe"),
        "helldivers2.exe" => Some("HELLDIVERS 2"),
        "deadlock.exe" | "project8.exe" => Some("Deadlock"),
        "marvelrivals-win64-shipping.exe" => Some("Marvel Rivals"),
        "league of legends.exe" => Some("League of Legends"),
        "javaw.exe" | "minecraft.windows.exe" => Some("Minecraft"),
        "terraria.exe" => Some("Terraria"),
        "dayz_x64.exe" => Some("DayZ"),
        "squadgame.exe" => Some("Squad"),
        "bf2042.exe" => Some("Battlefield 2042"),
        "cod.exe" | "modernwarfare.exe" => Some("Call of Duty"),
        "starfield.exe" => Some("Starfield"),
        "hogwartslegacy.exe" => Some("Hogwarts Legacy"),
        "stalker2-win64-shipping.exe" => Some("S.T.A.L.K.E.R. 2"),
        "explorer.exe" | "progman" | "workerw" | "ouclip.exe" | "searchhost.exe"
        | "shellexperiencehost.exe" | "startmenuexperiencehost.exe" | "applicationframehost.exe" => {
            return "Рабочий стол".to_string();
        }
        _ => None,
    };

    if let Some(name) = mapped {
        return name.to_string();
    }

    let clean_title = window_title.trim();
    if !clean_title.is_empty() && clean_title.len() <= 48 {
        return clean_title.to_string();
    }

    let stem = exe_name
        .strip_suffix(".exe")
        .or_else(|| exe_name.strip_suffix(".EXE"))
        .unwrap_or(exe_name)
        .trim();

    if stem.is_empty() {
        "Рабочий стол".to_string()
    } else {
        stem.to_string()
    }
}

#[cfg(windows)]
pub fn detect_active_game() -> (String, String) {
    use windows::Win32::Foundation::{CloseHandle, MAX_PATH};
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId,
    };
    use windows::core::PWSTR;

    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return ("Рабочий стол".to_string(), "explorer.exe".to_string());
        }

        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return ("Рабочий стол".to_string(), "explorer.exe".to_string());
        }

        let mut title_buf = [0u16; 256];
        let title_len = GetWindowTextW(hwnd, &mut title_buf);
        let title = if title_len > 0 {
            String::from_utf16_lossy(&title_buf[..title_len as usize])
        } else {
            String::new()
        };

        let mut exe_name = String::new();
        if let Ok(proc_handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            let mut path_buf = [0u16; MAX_PATH as usize];
            let mut len = path_buf.len() as u32;
            if QueryFullProcessImageNameW(
                proc_handle,
                PROCESS_NAME_WIN32,
                PWSTR(path_buf.as_mut_ptr()),
                &mut len,
            )
            .is_ok()
            {
                let full_path = String::from_utf16_lossy(&path_buf[..len as usize]);
                if let Some(name) = std::path::Path::new(&full_path).file_name() {
                    exe_name = name.to_string_lossy().to_string();
                }
            }
            let _ = CloseHandle(proc_handle);
        }

        let friendly = map_friendly_game_name(&exe_name, &title);
        (friendly, if exe_name.is_empty() { "desktop".to_string() } else { exe_name })
    }
}

#[cfg(not(windows))]
pub fn detect_active_game() -> (String, String) {
    ("Рабочий стол".to_string(), "desktop".to_string())
}

#[cfg(windows)]
pub fn detect_total_ram_mb() -> u64 {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    unsafe {
        let mut status = MEMORYSTATUSEX::default();
        status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut status).is_ok() {
            status.ullTotalPhys / (1024 * 1024)
        } else {
            16384
        }
    }
}

#[cfg(not(windows))]
pub fn detect_total_ram_mb() -> u64 {
    16384
}

#[cfg(windows)]
pub fn detect_process_ram_bytes() -> u64 {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::GetCurrentProcess;
    unsafe {
        let mut pmc = PROCESS_MEMORY_COUNTERS::default();
        pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        if GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb).is_ok() {
            pmc.WorkingSetSize as u64
        } else {
            0
        }
    }
}

#[cfg(not(windows))]
pub fn detect_process_ram_bytes() -> u64 {
    0
}

#[cfg(windows)]
pub fn detect_gpu() -> (String, String, u64) {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
    };

    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return ("Unknown GPU".to_string(), "unknown".to_string(), 0);
        };

        let mut best: Option<(String, String, u64)> = None;
        for idx in 0..8u32 {
            let Ok(adapter) = factory.EnumAdapters1(idx) else {
                break;
            };
            let Ok(desc) = adapter.GetDesc1() else {
                continue;
            };
            // Skip software adapters (WARP / Basic Render Driver).
            if (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0 {
                continue;
            }
            let end = desc
                .Description
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(desc.Description.len());
            let name = String::from_utf16_lossy(&desc.Description[..end]).trim().to_string();
            let vram_mb = (desc.DedicatedVideoMemory / (1024 * 1024)) as u64;
            let vendor = match desc.VendorId {
                0x10DE => "nvidia",
                0x1002 => "amd",
                0x8086 => "intel",
                _ => "other",
            }
            .to_string();

            if best.as_ref().map(|b| vram_mb > b.2).unwrap_or(true) {
                best = Some((name, vendor, vram_mb));
            }
        }

        best.unwrap_or_else(|| ("Generic GPU".to_string(), "unknown".to_string(), 0))
    }
}

#[cfg(not(windows))]
pub fn detect_gpu() -> (String, String, u64) {
    ("Generic GPU".to_string(), "unknown".to_string(), 0)
}

#[cfg(windows)]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct LuidRaw {
    low_part: u32,
    high_part: i32,
}

#[cfg(windows)]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DisplayConfigPathSourceInfo {
    adapter_id: LuidRaw,
    id: u32,
    mode_info_idx: u32,
    status_flags: u32,
}

#[cfg(windows)]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DisplayConfigRational {
    numerator: u32,
    denominator: u32,
}

#[cfg(windows)]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DisplayConfigPathTargetInfo {
    adapter_id: LuidRaw,
    id: u32,
    mode_info_idx: u32,
    output_technology: u32,
    rotation: u32,
    scaling: u32,
    refresh_rate: DisplayConfigRational,
    scan_line_ordering: u32,
    target_available: i32,
    status_flags: u32,
}

#[cfg(windows)]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DisplayConfigPathInfo {
    source_info: DisplayConfigPathSourceInfo,
    target_info: DisplayConfigPathTargetInfo,
    flags: u32,
}

#[cfg(windows)]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DisplayConfigDeviceInfoHeader {
    info_type: u32,
    size: u32,
    adapter_id: LuidRaw,
    id: u32,
}

#[cfg(windows)]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DisplayConfigGetAdvancedColorInfo {
    header: DisplayConfigDeviceInfoHeader,
    value: u32,
    color_encoding: u32,
    bits_per_color_channel: u32,
}

#[cfg(windows)]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DisplayConfigSdrWhiteLevel {
    header: DisplayConfigDeviceInfoHeader,
    sdr_white_level: u32,
}

#[cfg(windows)]
#[repr(C)]
#[derive(Clone, Copy)]
struct DisplayConfigSourceDeviceName {
    header: DisplayConfigDeviceInfoHeader,
    view_gdi_device_name: [u16; 32],
}

#[cfg(windows)]
#[link(name = "user32")]
extern "system" {
    fn GetDisplayConfigBufferSizes(
        flags: u32,
        num_path_array_elements: *mut u32,
        num_mode_info_array_elements: *mut u32,
    ) -> i32;
    fn QueryDisplayConfig(
        flags: u32,
        num_path_array_elements: *mut u32,
        path_array: *mut DisplayConfigPathInfo,
        num_mode_info_array_elements: *mut u32,
        mode_info_array: *mut u8,
        current_topology_id: *mut u32,
    ) -> i32;
    fn DisplayConfigGetDeviceInfo(request_packet: *mut u8) -> i32;
}

/// Returns `(hdr_enabled, sdr_white_scale)` where `sdr_white_scale = nits / 80.0` (e.g. `4.5` for 360 nits).
#[cfg(windows)]
pub fn detect_hdr_for_device(gdi_name: &str) -> (bool, f32) {
    const QDC_ONLY_ACTIVE_PATHS: u32 = 2;
    const DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME: u32 = 1;
    const DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO: u32 = 9;
    const DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL: u32 = 11;

    unsafe {
        let mut num_paths = 0u32;
        let mut num_modes = 0u32;
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut num_paths, &mut num_modes) != 0
            || num_paths == 0
        {
            return (false, 1.0);
        }

        let mut paths = vec![DisplayConfigPathInfo::default(); num_paths as usize];
        // Each DISPLAYCONFIG_MODE_INFO is 64 bytes on Windows.
        let mut modes = vec![0u8; (num_modes as usize).max(1) * 64];
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut num_paths,
            paths.as_mut_ptr(),
            &mut num_modes,
            modes.as_mut_ptr(),
            std::ptr::null_mut(),
        ) != 0
        {
            return (false, 1.0);
        }

        let mut chosen = paths.first().copied();
        for p in paths.iter().take(num_paths as usize) {
            let mut src_name = DisplayConfigSourceDeviceName {
                header: DisplayConfigDeviceInfoHeader {
                    info_type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                    size: std::mem::size_of::<DisplayConfigSourceDeviceName>() as u32,
                    adapter_id: p.source_info.adapter_id,
                    id: p.source_info.id,
                },
                view_gdi_device_name: [0u16; 32],
            };
            if DisplayConfigGetDeviceInfo(&mut src_name as *mut _ as *mut u8) == 0 {
                let end = src_name
                    .view_gdi_device_name
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(src_name.view_gdi_device_name.len());
                let name = String::from_utf16_lossy(&src_name.view_gdi_device_name[..end]);
                if name.eq_ignore_ascii_case(gdi_name) {
                    chosen = Some(*p);
                    break;
                }
            }
        }

        let Some(path) = chosen else {
            return (false, 1.0);
        };

        let mut color_info = DisplayConfigGetAdvancedColorInfo {
            header: DisplayConfigDeviceInfoHeader {
                info_type: DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
                size: std::mem::size_of::<DisplayConfigGetAdvancedColorInfo>() as u32,
                adapter_id: path.target_info.adapter_id,
                id: path.target_info.id,
            },
            ..Default::default()
        };
        if DisplayConfigGetDeviceInfo(&mut color_info as *mut _ as *mut u8) != 0 {
            return (false, 1.0);
        }

        let hdr_enabled = (color_info.value & 0x2) != 0;
        if !hdr_enabled {
            return (false, 1.0);
        }

        let mut sdr = DisplayConfigSdrWhiteLevel {
            header: DisplayConfigDeviceInfoHeader {
                info_type: DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
                size: std::mem::size_of::<DisplayConfigSdrWhiteLevel>() as u32,
                adapter_id: path.target_info.adapter_id,
                id: path.target_info.id,
            },
            sdr_white_level: 1000,
        };
        let scale = if DisplayConfigGetDeviceInfo(&mut sdr as *mut _ as *mut u8) == 0
            && sdr.sdr_white_level >= 1000
        {
            (sdr.sdr_white_level as f32 / 1000.0).clamp(1.0, 12.5)
        } else {
            2.5
        };

        (true, scale)
    }
}

#[cfg(not(windows))]
pub fn detect_hdr_for_device(_gdi_name: &str) -> (bool, f32) {
    (false, 1.0)
}

#[cfg(windows)]
pub fn detect_monitors() -> Vec<MonitorInfo> {
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayDevicesW, EnumDisplaySettingsW, DEVMODEW, DISPLAY_DEVICEW,
        DISPLAY_DEVICE_ACTIVE, DISPLAY_DEVICE_PRIMARY_DEVICE, ENUM_CURRENT_SETTINGS,
    };
    use windows::core::PCWSTR;

    let mut monitors = Vec::new();
    unsafe {
        let mut dev_idx = 0u32;
        loop {
            let mut dd = DISPLAY_DEVICEW::default();
            dd.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
            if !EnumDisplayDevicesW(PCWSTR::null(), dev_idx, &mut dd, 0).as_bool() {
                break;
            }
            dev_idx += 1;
            if (dd.StateFlags & DISPLAY_DEVICE_ACTIVE) == 0 {
                continue;
            }
            let mut dm = DEVMODEW::default();
            dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
            if !EnumDisplaySettingsW(
                PCWSTR(dd.DeviceName.as_ptr()),
                ENUM_CURRENT_SETTINGS,
                &mut dm,
            )
            .as_bool()
            {
                continue;
            }
            let pos = dm.Anonymous1.Anonymous2.dmPosition;
            let end = dd
                .DeviceName
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(dd.DeviceName.len());
            let raw_name = String::from_utf16_lossy(&dd.DeviceName[..end]);
            let is_primary = (dd.StateFlags & DISPLAY_DEVICE_PRIMARY_DEVICE) != 0;
            let (hdr_enabled, sdr_scale) = detect_hdr_for_device(&raw_name);
            let idx = monitors.len() as u32;
            monitors.push(MonitorInfo {
                index: idx,
                name: if is_primary {
                    format!("Монитор {} (Основной, {})", idx + 1, raw_name.replace("\\\\.\\", ""))
                } else {
                    format!("Монитор {} ({})", idx + 1, raw_name.replace("\\\\.\\", ""))
                },
                width: dm.dmPelsWidth,
                height: dm.dmPelsHeight,
                refresh_hz: dm.dmDisplayFrequency.max(30),
                offset_x: pos.x,
                offset_y: pos.y,
                is_primary,
                hdr_enabled,
                sdr_white_nits: (sdr_scale * 80.0).round() as u32,
            });
        }
    }

    // Put primary monitor first if multiple exist so index 0 matches DXGI primary.
    monitors.sort_by_key(|m| (!m.is_primary, m.index));
    for (i, m) in monitors.iter_mut().enumerate() {
        m.index = i as u32;
    }

    if monitors.is_empty() {
        monitors.push(MonitorInfo {
            index: 0,
            name: "Основной монитор".to_string(),
            width: 1920,
            height: 1080,
            refresh_hz: 60,
            offset_x: 0,
            offset_y: 0,
            is_primary: true,
            hdr_enabled: false,
            sdr_white_nits: 80,
        });
    }

    monitors
}

#[cfg(not(windows))]
pub fn detect_monitors() -> Vec<MonitorInfo> {
    vec![MonitorInfo {
        index: 0,
        name: "Основной монитор".to_string(),
        width: 1920,
        height: 1080,
        refresh_hz: 60,
        offset_x: 0,
        offset_y: 0,
        is_primary: true,
        hdr_enabled: false,
        sdr_white_nits: 80,
    }]
}

pub fn build_hardware_info(
    ffmpeg_path: Option<String>,
    ffmpeg_version: Option<String>,
    supported_encoders: Vec<String>,
    active_encoder: String,
) -> HardwareInfo {
    let (gpu_name, gpu_vendor, vram_mb) = detect_gpu();
    let total_ram_mb = detect_total_ram_mb();
    let monitors = detect_monitors();
    let primary = monitors
        .iter()
        .find(|m| m.is_primary)
        .unwrap_or(&monitors[0]);
    let recommended = build_recommendations(
        &gpu_name,
        total_ram_mb,
        primary.width,
        primary.height,
        primary.refresh_hz,
        &supported_encoders,
    );

    HardwareInfo {
        gpu_name,
        gpu_vendor,
        vram_mb,
        total_ram_mb,
        monitors,
        supported_encoders,
        active_encoder,
        ffmpeg_path,
        ffmpeg_version,
        recommended,
    }
}
