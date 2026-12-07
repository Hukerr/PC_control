use chrono::{DateTime, Local};
use serde::Deserialize;

use crate::core::error::{AppError, AppResult};
use crate::core::types::{ReleaseAssetInfo, UpdateCheckResult};

pub const GITHUB_REPO_URL: &str = "https://github.com/Hukerr/windeck";
pub const GITHUB_RELEASES_URL: &str = "https://github.com/Hukerr/windeck/releases";
pub const GITHUB_LATEST_API_URL: &str =
    "https://api.github.com/repos/Hukerr/windeck/releases/latest";

#[cfg(windows)]
const GITHUB_API_HOST: &str = "api.github.com";
#[cfg(windows)]
const GITHUB_API_PATH: &str = "/repos/Hukerr/windeck/releases/latest";
#[cfg(windows)]
const MAX_RESPONSE_BYTES: usize = 256 * 1024;
const MAX_NOTES_CHARS: usize = 4000;

pub fn current_app_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Strictly allowlists official WinDeck GitHub repository and release download URLs.
pub fn is_allowed_release_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty()
        || trimmed.len() > 320
        || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
        || trimmed.contains(['\\', '"', '\'', '<', '>', '`', '@'])
        || trimmed.contains("..")
    {
        return false;
    }
    trimmed == GITHUB_REPO_URL
        || trimmed == GITHUB_RELEASES_URL
        || trimmed.starts_with("https://github.com/Hukerr/windeck/releases/")
}

/// Opens an allowlisted WinDeck GitHub URL in the user's default browser via `ShellExecuteW`.
pub fn open_allowed_release_url(url: &str) -> AppResult<()> {
    let trimmed = url.trim();
    if !is_allowed_release_url(trimmed) {
        return Err(AppError::InvalidInput(
            "仅允许打开 WinDeck 官方 GitHub 仓库或发行版页面链接".into(),
        ));
    }

    #[cfg(windows)]
    {
        use crate::core::win_util::to_wide;
        use windows::core::PCWSTR;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let verb_w = to_wide("open");
        let url_w = to_wide(trimmed);
        let hinst = unsafe {
            ShellExecuteW(
                None,
                PCWSTR(verb_w.as_ptr()),
                PCWSTR(url_w.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        let code = hinst.0 as isize;
        if code <= 32 {
            return Err(AppError::System(format!(
                "无法调用默认浏览器打开链接（ShellExecute 返回码 {code}）"
            )));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        Err(AppError::System("仅支持 Windows".into()))
    }
}

fn parse_semver(raw: &str) -> Option<(u64, u64, u64, Option<String>)> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let without_build = stripped.split('+').next()?.trim();
    if without_build.is_empty() {
        return None;
    }
    let (core, pre) = match without_build.split_once('-') {
        Some((c, p)) => (c, Some(p.trim().to_string()).filter(|s| !s.is_empty())),
        None => (without_build, None),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch, pre))
}

fn cmp_prerelease(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let mut ia = a.split('.');
    let mut ib = b.split('.');
    loop {
        match (ia.next(), ib.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(pa), Some(pb)) => {
                let ord = match (pa.parse::<u64>(), pb.parse::<u64>()) {
                    (Ok(na), Ok(nb)) => na.cmp(&nb),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => pa.to_ascii_lowercase().cmp(&pb.to_ascii_lowercase()),
                };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

/// Returns `1` when `latest > current`, `0` when equal, `-1` when `current > latest`.
pub fn compare_versions(current: &str, latest: &str) -> i8 {
    use std::cmp::Ordering;
    let Some((c_maj, c_min, c_pat, c_pre)) = parse_semver(current) else {
        return 0;
    };
    let Some((l_maj, l_min, l_pat, l_pre)) = parse_semver(latest) else {
        return 0;
    };
    let ord = (l_maj, l_min, l_pat).cmp(&(c_maj, c_min, c_pat));
    let final_ord = if ord != Ordering::Equal {
        ord
    } else {
        match (l_pre.as_deref(), c_pre.as_deref()) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (Some(lp), Some(cp)) => cmp_prerelease(lp, cp),
        }
    };
    match final_ord {
        Ordering::Greater => 1,
        Ordering::Equal => 0,
        Ordering::Less => -1,
    }
}

fn format_published_local(iso: Option<&str>) -> Option<String> {
    let raw = iso?.trim();
    if raw.is_empty() {
        return None;
    }
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string())
        .ok()
        .or_else(|| Some(raw.to_string()))
}

fn classify_asset_kind(name: &str) -> &'static str {
    let low = name.to_ascii_lowercase();
    if low.ends_with("-setup.exe") || low.ends_with("_setup.exe") || low.ends_with(".msi") {
        "installer"
    } else if low.ends_with(".exe") {
        "portable"
    } else if low.contains("sha256") || low.ends_with(".txt") {
        "checksum"
    } else {
        "other"
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let trimmed = s.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(max_chars).collect();
    out.push_str("\n…（完整更新日志请打开发行版页面查看）");
    out
}

#[derive(Debug, Deserialize)]
struct GitHubReleasePayload {
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    assets: Vec<GitHubAssetPayload>,
}

#[derive(Debug, Deserialize)]
struct GitHubAssetPayload {
    name: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    browser_download_url: String,
}

fn parse_github_release_json(
    body: &[u8],
    current_version: &str,
    checked_at: &str,
) -> AppResult<UpdateCheckResult> {
    let payload: GitHubReleasePayload = serde_json::from_slice(body)
        .map_err(|e| AppError::System(format!("解析 GitHub 发行版信息失败: {e}")))?;

    let latest_tag = payload.tag_name.trim().to_string();
    if latest_tag.is_empty() {
        return Err(AppError::System("GitHub 发行版缺少版本号标签".into()));
    }
    let latest_version = latest_tag
        .strip_prefix('v')
        .or_else(|| latest_tag.strip_prefix('V'))
        .unwrap_or(&latest_tag)
        .trim()
        .to_string();

    let cmp = compare_versions(current_version, &latest_version);
    let release_url = payload
        .html_url
        .as_deref()
        .map(str::trim)
        .filter(|u| is_allowed_release_url(u))
        .unwrap_or(GITHUB_RELEASES_URL)
        .to_string();

    let release_name = payload
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("WinDeck {latest_tag}"));

    let release_notes = payload
        .body
        .as_deref()
        .map(|b| truncate_chars(b, MAX_NOTES_CHARS))
        .unwrap_or_default();

    let assets = payload
        .assets
        .into_iter()
        .filter(|a| !a.name.trim().is_empty() && is_allowed_release_url(&a.browser_download_url))
        .map(|a| ReleaseAssetInfo {
            kind: classify_asset_kind(&a.name).to_string(),
            name: a.name,
            size_bytes: a.size,
            download_url: a.browser_download_url.trim().to_string(),
        })
        .collect();

    Ok(UpdateCheckResult {
        current_version: current_version.to_string(),
        latest_version,
        latest_tag,
        has_update: cmp > 0,
        is_ahead: cmp < 0,
        release_name,
        published_at: format_published_local(payload.published_at.as_deref()),
        release_notes,
        release_url,
        repo_url: GITHUB_REPO_URL.to_string(),
        assets,
        checked_at: checked_at.to_string(),
        source_url: GITHUB_LATEST_API_URL.to_string(),
    })
}

#[cfg(windows)]
fn fetch_github_latest_json() -> AppResult<(u16, Vec<u8>)> {
    use std::ffi::c_void;

    use crate::core::win_util::to_wide;
    use windows::core::PCWSTR;
    use windows::Win32::Networking::WinHttp::{
        WinHttpAddRequestHeaders, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen,
        WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData,
        WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
        INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_ADDREQ_FLAG_ADD, WINHTTP_FLAG_SECURE,
        WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    };

    struct HandleGuard(*mut c_void);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    let ua_w = to_wide(&format!("WinDeck/{}", current_app_version()));
    let h_session_raw = unsafe {
        let h = WinHttpOpen(
            PCWSTR(ua_w.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if h.is_null() {
            WinHttpOpen(
                PCWSTR(ua_w.as_ptr()),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            )
        } else {
            h
        }
    };
    if h_session_raw.is_null() {
        return Err(AppError::System("无法初始化 Windows 网络请求组件 (WinHTTP)".into()));
    }
    let h_session = HandleGuard(h_session_raw);

    unsafe {
        let _ = WinHttpSetTimeouts(h_session.0, 6_000, 6_000, 6_000, 8_000);
    }

    let host_w = to_wide(GITHUB_API_HOST);
    let h_connect_raw = unsafe {
        WinHttpConnect(
            h_session.0,
            PCWSTR(host_w.as_ptr()),
            INTERNET_DEFAULT_HTTPS_PORT,
            0,
        )
    };
    if h_connect_raw.is_null() {
        return Err(AppError::System(
            "无法连接 GitHub 服务器，请检查网络或代理设置".into(),
        ));
    }
    let h_connect = HandleGuard(h_connect_raw);

    let verb_w = to_wide("GET");
    let path_w = to_wide(GITHUB_API_PATH);
    let h_req_raw = unsafe {
        WinHttpOpenRequest(
            h_connect.0,
            PCWSTR(verb_w.as_ptr()),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    };
    if h_req_raw.is_null() {
        return Err(AppError::System("创建 HTTPS 更新检查请求失败".into()));
    }
    let h_req = HandleGuard(h_req_raw);

    let headers = "Accept: application/vnd.github+json\r\nX-GitHub-Api-Version: 2022-11-28\r\n";
    let headers_w: Vec<u16> = headers.encode_utf16().collect();
    unsafe {
        let _ = WinHttpAddRequestHeaders(h_req.0, &headers_w, WINHTTP_ADDREQ_FLAG_ADD);
    }

    unsafe {
        WinHttpSendRequest(h_req.0, None, None, 0, 0, 0).map_err(|e| {
            AppError::System(format!(
                "无法连接 GitHub（请检查网络或系统代理，code={}）",
                e.code().0 as u32 & 0xFFFF
            ))
        })?;
        WinHttpReceiveResponse(h_req.0, std::ptr::null_mut()).map_err(|e| {
            AppError::System(format!(
                "等待 GitHub 响应超时或失败（请检查网络或系统代理，code={}）",
                e.code().0 as u32 & 0xFFFF
            ))
        })?;
    }

    let mut status_code: u32 = 0;
    let mut status_len: u32 = std::mem::size_of::<u32>() as u32;
    unsafe {
        WinHttpQueryHeaders(
            h_req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status_code as *mut u32).cast()),
            &mut status_len,
            std::ptr::null_mut(),
        )
        .map_err(|e| AppError::System(format!("读取 HTTP 状态码失败: {e}")))?;
    }

    let mut body = Vec::new();
    loop {
        let mut avail: u32 = 0;
        unsafe {
            WinHttpQueryDataAvailable(h_req.0, &mut avail)
                .map_err(|e| AppError::System(format!("读取 GitHub 响应失败: {e}")))?;
        }
        if avail == 0 {
            break;
        }
        let remaining = MAX_RESPONSE_BYTES.saturating_sub(body.len());
        if remaining == 0 {
            return Err(AppError::System("GitHub 响应体积超出安全上限 (256 KB)".into()));
        }
        let to_read = (avail as usize).min(remaining).min(16 * 1024);
        let mut chunk = vec![0u8; to_read];
        let mut read_bytes: u32 = 0;
        unsafe {
            WinHttpReadData(
                h_req.0,
                chunk.as_mut_ptr().cast(),
                to_read as u32,
                &mut read_bytes,
            )
            .map_err(|e| AppError::System(format!("接收 GitHub 响应数据失败: {e}")))?;
        }
        if read_bytes == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..read_bytes as usize]);
    }

    Ok((status_code as u16, body))
}

/// Manually checks `https://api.github.com/repos/Hukerr/windeck/releases/latest` for a newer release.
/// Must ONLY be invoked on explicit user click (never automatically on startup).
pub fn check_latest_release() -> AppResult<UpdateCheckResult> {
    #[cfg(windows)]
    {
        let (status, body) = fetch_github_latest_json()?;
        match status {
            200 => {
                let checked_at = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
                parse_github_release_json(&body, current_app_version(), &checked_at)
            }
            404 => Err(AppError::NotFound(
                "GitHub 仓库暂未发布正式发行版，可点击下方按钮查看仓库页面".into(),
            )),
            403 | 429 => Err(AppError::System(
                "GitHub API 匿名请求频率受限，请稍后再试或直接打开浏览器查看发行版页面".into(),
            )),
            other => Err(AppError::System(format!(
                "GitHub 返回异常状态码 HTTP {other}，请稍后再试"
            ))),
        }
    }
    #[cfg(not(windows))]
    {
        Err(AppError::System("仅支持 Windows".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_handles_v_prefix_and_prerelease() {
        assert_eq!(compare_versions("0.1.0", "0.1.0"), 0);
        assert_eq!(compare_versions("v0.1.0", "0.1.0"), 0);
        assert_eq!(compare_versions("0.1.0", "v0.1.1"), 1);
        assert_eq!(compare_versions("0.1.0", "0.2.0"), 1);
        assert_eq!(compare_versions("0.1.0", "1.0.0"), 1);
        assert_eq!(compare_versions("0.2.0", "0.1.9"), -1);
        assert_eq!(compare_versions("0.2.0-beta.1", "0.2.0"), 1);
        assert_eq!(compare_versions("0.2.0", "0.2.0-beta.1"), -1);
        assert_eq!(compare_versions("0.2.0-beta.2", "0.2.0-beta.10"), 1);
        assert_eq!(compare_versions("0.2.0-beta.1", "0.2.0-rc.1"), 1);
        assert_eq!(compare_versions("0.1.0+build1", "v0.1.0+build2"), 0);
    }

    #[test]
    fn release_url_allowlist_blocks_ssrf_and_schemes() {
        assert!(is_allowed_release_url(GITHUB_REPO_URL));
        assert!(is_allowed_release_url(GITHUB_RELEASES_URL));
        assert!(is_allowed_release_url(
            "https://github.com/Hukerr/windeck/releases/tag/v0.1.0"
        ));
        assert!(is_allowed_release_url(
            "https://github.com/Hukerr/windeck/releases/download/v0.1.0/WinDeck-0.1.0-x64-setup.exe"
        ));
        assert!(!is_allowed_release_url("http://github.com/Hukerr/windeck/releases"));
        assert!(!is_allowed_release_url("https://evil.example.com/setup.exe"));
        assert!(!is_allowed_release_url(
            "https://github.com/Hukerr/windeck/releases/../../../other/repo"
        ));
        assert!(!is_allowed_release_url(
            "https://github.com/Hukerr/windeck/releases/tag/v1 \"calc.exe\""
        ));
        assert!(!is_allowed_release_url("file:///C:/Windows/system32/cmd.exe"));
    }

    #[test]
    fn parse_github_release_payload_detects_update_and_filters_assets() {
        let sample = br#"{
          "tag_name": "v0.2.0",
          "name": "WinDeck v0.2.0",
          "body": "- Fix MSIX startup detection\n- Add update check",
          "html_url": "https://github.com/Hukerr/windeck/releases/tag/v0.2.0",
          "published_at": "2026-12-07T10:30:00Z",
          "assets": [
            {
              "name": "WinDeck-0.2.0-x64-setup.exe",
              "size": 4300000,
              "browser_download_url": "https://github.com/Hukerr/windeck/releases/download/v0.2.0/WinDeck-0.2.0-x64-setup.exe"
            },
            {
              "name": "WinDeck-0.2.0-x64-portable.exe",
              "size": 9800000,
              "browser_download_url": "https://github.com/Hukerr/windeck/releases/download/v0.2.0/WinDeck-0.2.0-x64-portable.exe"
            },
            {
              "name": "SHA256SUMS.txt",
              "size": 192,
              "browser_download_url": "https://github.com/Hukerr/windeck/releases/download/v0.2.0/SHA256SUMS.txt"
            },
            {
              "name": "spoof.exe",
              "size": 123,
              "browser_download_url": "https://evil.example.com/spoof.exe"
            }
          ]
        }"#;

        let res = parse_github_release_json(sample, "0.1.0", "2026-12-07 19:25:00").unwrap();
        assert!(res.has_update);
        assert!(!res.is_ahead);
        assert_eq!(res.latest_version, "0.2.0");
        assert_eq!(res.latest_tag, "v0.2.0");
        assert_eq!(res.assets.len(), 3);
        assert_eq!(res.assets[0].kind, "installer");
        assert_eq!(res.assets[1].kind, "portable");
        assert_eq!(res.assets[2].kind, "checksum");

        let same = parse_github_release_json(sample, "0.2.0", "2026-12-07 19:25:00").unwrap();
        assert!(!same.has_update);
        assert!(!same.is_ahead);

        let ahead = parse_github_release_json(sample, "0.3.0", "2026-12-07 19:25:00").unwrap();
        assert!(!ahead.has_update);
        assert!(ahead.is_ahead);
    }
}
