use std::path::Path;
use tauri::{PhysicalPosition, WebviewWindow};

#[cfg(windows)]
pub fn apply_overlay_win32_flags(window: &WebviewWindow) -> Result<(), String> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use tauri::window::Color;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowDisplayAffinity, SetWindowLongPtrW, GWL_EXSTYLE,
        WDA_EXCLUDEFROMCAPTURE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
    };

    // Keep WebView2 backing surface fully transparent (eliminates black rectangle behind overlay pill).
    let _ = window.set_background_color(Some(Color(0, 0, 0, 0)));
    let _ = window.set_ignore_cursor_events(true);

    let handle = window
        .window_handle()
        .map_err(|e| format!("Failed to get window handle: {e}"))?;
    let RawWindowHandle::Win32(win32_handle) = handle.as_raw() else {
        return Err("Not a Win32 window handle".to_string());
    };
    let hwnd = HWND(win32_handle.hwnd.get() as *mut std::ffi::c_void);

    unsafe {
        // 1. Completely exclude overlay from replays, recordings, screenshots, OBS & Discord share.
        let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);

        // 2. Never steal focus, hide from Alt+Tab, click-through without forcing WS_EX_LAYERED
        // (WS_EX_LAYERED can break WebView2 DirectComposition per-pixel alpha on Windows 11).
        let current = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let flags = (WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) as isize;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, current | flags);
    }

    Ok(())
}

#[cfg(not(windows))]
pub fn apply_overlay_win32_flags(_window: &WebviewWindow) -> Result<(), String> {
    Ok(())
}

pub fn position_overlay_bottom_right(window: &WebviewWindow) {
    if let Ok(Some(monitor)) = window.primary_monitor() {
        let scale = monitor.scale_factor();
        let size = monitor.size();
        let pos = monitor.position();
        let win_w = (310.0 * scale) as i32;
        let win_h = (74.0 * scale) as i32;
        let margin_x = (24.0 * scale) as i32;
        let margin_y = (56.0 * scale) as i32; // above Windows taskbar
        let x = pos.x + size.width as i32 - win_w - margin_x;
        let y = pos.y + size.height as i32 - win_h - margin_y;
        let _ = window.set_position(PhysicalPosition::new(x, y));
    }
}

/// Copies a file path to the Windows clipboard as `CF_HDROP` so Ctrl+V works in Discord, Telegram & Explorer.
#[cfg(windows)]
pub fn copy_file_to_clipboard(path: &Path) -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Foundation::{HANDLE, HWND};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

    const CF_HDROP: u32 = 15;

    if !path.exists() {
        return Err(format!("Файл не найден: {}", path.display()));
    }

    // DROPFILES header: 20 bytes (pFiles=20, pt.x=0, pt.y=0, fNC=0, fWide=1).
    let mut wide: Vec<u16> = OsStr::new(path).encode_wide().collect();
    wide.push(0); // null terminator for path
    wide.push(0); // double null terminator for file list

    let header_size = 20usize;
    let total_bytes = header_size + wide.len() * 2;

    unsafe {
        let mut opened = false;
        for _ in 0..8 {
            if OpenClipboard(HWND::default()).is_ok() {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        if !opened {
            return Err("Не удалось открыть буфер обмена Windows".to_string());
        }

        let res = (|| -> Result<(), String> {
            EmptyClipboard().map_err(|e| format!("EmptyClipboard failed: {e}"))?;
            let hmem = GlobalAlloc(GMEM_MOVEABLE, total_bytes)
                .map_err(|e| format!("GlobalAlloc failed: {e}"))?;
            let ptr = GlobalLock(hmem) as *mut u8;
            if ptr.is_null() {
                return Err("GlobalLock returned null".to_string());
            }

            std::ptr::write_bytes(ptr, 0, total_bytes);
            // pFiles = 20u32 LE
            std::ptr::copy_nonoverlapping(20u32.to_le_bytes().as_ptr(), ptr, 4);
            // fWide = 1u32 LE at offset 16
            std::ptr::copy_nonoverlapping(1u32.to_le_bytes().as_ptr(), ptr.add(16), 4);
            // UTF-16LE path bytes
            std::ptr::copy_nonoverlapping(
                wide.as_ptr() as *const u8,
                ptr.add(header_size),
                wide.len() * 2,
            );
            let _ = GlobalUnlock(hmem);

            SetClipboardData(CF_HDROP, HANDLE(hmem.0))
                .map_err(|e| format!("SetClipboardData(CF_HDROP) failed: {e}"))?;
            Ok(())
        })();

        let _ = CloseClipboard();
        res
    }
}

#[cfg(not(windows))]
pub fn copy_file_to_clipboard(_path: &Path) -> Result<(), String> {
    Err("CF_HDROP поддерживается только на Windows".to_string())
}

/// Copies PNG bytes (plus BMP DIB fallback) to Windows clipboard so Ctrl+V works in Discord/Telegram/Paint.
#[cfg(windows)]
pub fn copy_png_to_clipboard(png_bytes: &[u8]) -> Result<(), String> {
    use windows::Win32::Foundation::{HANDLE, HWND};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    use windows::core::w;

    if png_bytes.is_empty() {
        return Err("Пустые данные PNG".to_string());
    }

    unsafe {
        let png_fmt = RegisterClipboardFormatW(w!("PNG"));
        if png_fmt == 0 {
            return Err("Не удалось зарегистрировать формат PNG".to_string());
        }

        let mut opened = false;
        for _ in 0..8 {
            if OpenClipboard(HWND::default()).is_ok() {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        if !opened {
            return Err("Не удалось открыть буфер обмена Windows".to_string());
        }

        let res = (|| -> Result<(), String> {
            EmptyClipboard().map_err(|e| format!("EmptyClipboard failed: {e}"))?;
            let hmem = GlobalAlloc(GMEM_MOVEABLE, png_bytes.len())
                .map_err(|e| format!("GlobalAlloc failed: {e}"))?;
            let ptr = GlobalLock(hmem) as *mut u8;
            if ptr.is_null() {
                return Err("GlobalLock returned null".to_string());
            }
            std::ptr::copy_nonoverlapping(png_bytes.as_ptr(), ptr, png_bytes.len());
            let _ = GlobalUnlock(hmem);
            SetClipboardData(png_fmt, HANDLE(hmem.0))
                .map_err(|e| format!("SetClipboardData(PNG) failed: {e}"))?;
            Ok(())
        })();

        let _ = CloseClipboard();
        res
    }
}

#[cfg(not(windows))]
pub fn copy_png_to_clipboard(_png_bytes: &[u8]) -> Result<(), String> {
    Err("Буфер обмена изображений поддерживается только на Windows".to_string())
}

#[cfg(windows)]
pub fn set_autostart(enabled: bool, start_minimized: bool) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

    if enabled {
        let exe = std::env::current_exe()
            .map_err(|e| format!("Не удалось определить путь exe: {e}"))?;
        let val = if start_minimized {
            format!("\"{}\" --minimized", exe.display())
        } else {
            format!("\"{}\"", exe.display())
        };
        let status = std::process::Command::new("reg.exe")
            .args(["add", RUN_KEY, "/v", "ouClip", "/t", "REG_SZ", "/d", &val, "/f"])
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .map_err(|e| format!("reg add error: {e}"))?;
        if !status.success() {
            return Err("Не удалось обновить реестр автозапуска".to_string());
        }
    } else {
        let _ = std::process::Command::new("reg.exe")
            .args(["delete", RUN_KEY, "/v", "ouClip", "/f"])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn set_autostart(_enabled: bool, _start_minimized: bool) -> Result<(), String> {
    Ok(())
}

#[cfg(windows)]
pub fn reveal_in_explorer(path: &Path) -> Result<(), String> {
    if path.is_dir() {
        std::process::Command::new("explorer.exe")
            .arg(path)
            .spawn()
            .map_err(|e| format!("Не удалось открыть папку: {e}"))?;
    } else {
        std::process::Command::new("explorer.exe")
            .arg(format!("/select,{}", path.display()))
            .spawn()
            .map_err(|e| format!("Не удалось открыть проводник: {e}"))?;
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn reveal_in_explorer(_path: &Path) -> Result<(), String> {
    Ok(())
}
