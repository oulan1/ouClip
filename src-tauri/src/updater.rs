use crate::models::UpdateInfo;
use futures_util::StreamExt;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter};
use tokio::io::AsyncWriteExt;

pub const GITHUB_REPO: &str = "oulan1/ouClip";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Option<String>,
}

/// Parses SemVer strings like `v1.2.3`, `1.2.3`, or `v1.2.3-beta.1`.
pub fn parse_semver(raw: &str) -> Option<SemVer> {
    let cleaned = raw.trim().trim_start_matches(['v', 'V']);
    let without_build = cleaned.split('+').next()?;
    let mut parts = without_build.splitn(2, '-');
    let core = parts.next()?;
    let pre = parts.next().map(|s| s.to_string());
    let nums: Vec<&str> = core.split('.').collect();
    if nums.len() < 2 || nums.len() > 3 {
        return None;
    }
    let major = nums[0].parse().ok()?;
    let minor = nums[1].parse().ok()?;
    let patch = if nums.len() == 3 {
        nums[2].parse().ok()?
    } else {
        0
    };
    Some(SemVer { major, minor, patch, pre })
}

/// Returns true if `candidate` is strictly newer than `current`.
pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    let (Some(cur), Some(cand)) = (parse_semver(current), parse_semver(candidate)) else {
        return false;
    };
    if (cand.major, cand.minor, cand.patch) != (cur.major, cur.minor, cur.patch) {
        return (cand.major, cand.minor, cand.patch) > (cur.major, cur.minor, cur.patch);
    }
    match (&cur.pre, &cand.pre) {
        (Some(_), None) => true,  // stable beats pre-release of same version
        (None, Some(_)) => false, // pre-release does not beat stable
        (Some(a), Some(b)) => a < b,
        (None, None) => false,
    }
}

#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    size: u64,
}

#[derive(Debug, Deserialize)]
struct GhRelease {
    tag_name: String,
    body: Option<String>,
    html_url: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<GhAsset>,
}

pub async fn check_latest_release() -> Result<UpdateInfo, String> {
    let url = format!("https://api.github.com/repos/{GITHUB_REPO}/releases/latest");
    let client = reqwest::Client::builder()
        .user_agent(format!("ouClip/{CURRENT_VERSION}"))
        .timeout(std::time::Duration::from_secs(12))
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))?;

    let resp = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("Не удалось проверить обновления: {e}"))?;

    if resp.status().as_u16() == 404 {
        return Ok(UpdateInfo {
            current_version: CURRENT_VERSION.to_string(),
            latest_version: CURRENT_VERSION.to_string(),
            has_update: false,
            release_notes: String::new(),
            download_url: None,
            asset_name: None,
            asset_size: None,
            html_url: format!("https://github.com/{GITHUB_REPO}/releases"),
        });
    }

    if !resp.status().is_success() {
        return Err(format!("GitHub API вернул статус {}", resp.status()));
    }

    let rel: GhRelease = resp
        .json()
        .await
        .map_err(|e| format!("Некорректный ответ GitHub API: {e}"))?;

    if rel.draft || rel.prerelease {
        return Ok(UpdateInfo {
            current_version: CURRENT_VERSION.to_string(),
            latest_version: CURRENT_VERSION.to_string(),
            has_update: false,
            release_notes: String::new(),
            download_url: None,
            asset_name: None,
            asset_size: None,
            html_url: rel.html_url,
        });
    }

    let clean_latest = rel.tag_name.trim_start_matches(['v', 'V']).to_string();
    let has_update = is_newer_version(CURRENT_VERSION, &clean_latest);

    // Prefer portable ouClip.exe over setup installer.
    let asset = rel
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("ouClip.exe"))
        .or_else(|| {
            rel.assets
                .iter()
                .find(|a| a.name.to_lowercase().ends_with(".exe") && !a.name.to_lowercase().contains("setup"))
        })
        .or_else(|| rel.assets.iter().find(|a| a.name.to_lowercase().ends_with(".exe")));

    Ok(UpdateInfo {
        current_version: CURRENT_VERSION.to_string(),
        latest_version: clean_latest,
        has_update,
        release_notes: rel.body.unwrap_or_default(),
        download_url: asset.map(|a| a.browser_download_url.clone()),
        asset_name: asset.map(|a| a.name.clone()),
        asset_size: asset.map(|a| a.size),
        html_url: rel.html_url,
    })
}

pub async fn download_update_exe(
    app: &AppHandle,
    download_url: &str,
    expected_size: Option<u64>,
) -> Result<PathBuf, String> {
    let client = reqwest::Client::builder()
        .user_agent(format!("ouClip/{CURRENT_VERSION}"))
        .timeout(std::time::Duration::from_secs(300))
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))?;

    let resp = client
        .get(download_url)
        .send()
        .await
        .map_err(|e| format!("Ошибка скачивания обновления: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("Сервер вернул статус {}", resp.status()));
    }

    let total = resp.content_length().or(expected_size).unwrap_or(0);
    let tmp_path = std::env::temp_dir().join(format!("ouClip_update_{}.exe", std::process::id()));
    let mut file = tokio::fs::File::create(&tmp_path)
        .await
        .map_err(|e| format!("Не удалось создать временный файл: {e}"))?;

    let mut downloaded: u64 = 0;
    let mut last_pct: u32 = 0;
    let mut stream = resp.bytes_stream();

    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|e| format!("Обрыв загрузки: {e}"))?;
        file.write_all(&bytes)
            .await
            .map_err(|e| format!("Ошибка записи: {e}"))?;
        downloaded += bytes.len() as u64;
        if total > 0 {
            let pct = ((downloaded as f64 / total as f64) * 100.0).min(99.0) as u32;
            if pct != last_pct {
                last_pct = pct;
                let _ = app.emit("update-progress", pct);
            }
        }
    }

    file.flush()
        .await
        .map_err(|e| format!("Ошибка сохранения файла: {e}"))?;
    let _ = app.emit("update-progress", 100_u32);
    Ok(tmp_path)
}

#[cfg(windows)]
pub fn schedule_self_replace_and_restart(downloaded_exe: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let current_exe = std::env::current_exe()
        .map_err(|e| format!("Не удалось определить путь текущего .exe: {e}"))?;
    let pid = std::process::id();

    let script_path = std::env::temp_dir().join(format!("ouclip_updater_{pid}.cmd"));
    let src = downloaded_exe.to_string_lossy();
    let dst = current_exe.to_string_lossy();

    let cmd = format!(
        "@echo off\r\n\
         chcp 65001 >nul\r\n\
         :wait\r\n\
         tasklist /FI \"PID eq {pid}\" 2>nul | find \"{pid}\" >nul\r\n\
         if not errorlevel 1 (\r\n\
           timeout /t 1 /nobreak >nul\r\n\
           goto wait\r\n\
         )\r\n\
         set RETRY=0\r\n\
         :copy\r\n\
         copy /Y \"{src}\" \"{dst}\" >nul\r\n\
         if errorlevel 1 (\r\n\
           set /a RETRY+=1\r\n\
           if %RETRY% LSS 10 (\r\n\
             timeout /t 1 /nobreak >nul\r\n\
             goto copy\r\n\
           )\r\n\
         )\r\n\
         del /F /Q \"{src}\" >nul 2>&1\r\n\
         start \"\" \"{dst}\"\r\n\
         del /F /Q \"%~f0\" >nul 2>&1\r\n"
    );

    std::fs::write(&script_path, cmd)
        .map_err(|e| format!("Не удалось записать скрипт обновления: {e}"))?;

    std::process::Command::new("cmd.exe")
        .args(["/C", &script_path.to_string_lossy()])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("Не удалось запустить скрипт обновления: {e}"))?;

    Ok(())
}

#[cfg(not(windows))]
pub fn schedule_self_replace_and_restart(_downloaded_exe: &Path) -> Result<(), String> {
    Err("Самообновление поддерживается только на Windows".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_semver_comparison() {
        assert!(is_newer_version("1.0.0", "v1.0.1"));
        assert!(is_newer_version("1.0.0", "1.1.0"));
        assert!(is_newer_version("1.9.9", "2.0.0"));
        assert!(!is_newer_version("1.0.0", "v1.0.0"));
        assert!(!is_newer_version("1.2.0", "1.1.9"));
        assert!(is_newer_version("1.0.0-beta.1", "1.0.0"));
        assert!(!is_newer_version("1.0.0", "1.0.0-beta.1"));
        assert!(is_newer_version("1.0", "1.0.1"));
        assert!(!is_newer_version("invalid", "1.0.0"));
    }
}
