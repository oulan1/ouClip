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
            let pos = unsafe { dm.Anonymous1.Anonymous2.dmPosition };
            let end = dd
                .DeviceName
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(dd.DeviceName.len());
            let raw_name = String::from_utf16_lossy(&dd.DeviceName[..end]);
            let is_primary = (dd.StateFlags & DISPLAY_DEVICE_PRIMARY_DEVICE) != 0;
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
