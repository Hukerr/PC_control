use std::path::Path;

use chrono::{Duration, Utc};
use serde_json::{json, Value};

use crate::core::actions::{ActionHandler, ExecutionContext};
use crate::core::error::{AppError, AppResult};
use crate::core::power;
use crate::core::types::{
    ActionPreview, ActionSpec, DefenderInfo, ElevatedCommand, KeepAwakeMode, LoginSecurityInfo,
    PrivacyTweaks, RegHive, RiskLevel, SecurityPolicyTweaks, SecuritySnapshot, UacInfo,
    WindowsUpdateInfo,
};
use crate::core::win_util::{ps_quote, run_powershell_utf8};

const UAC_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System";
const WU_UX_KEY: &str = r"SOFTWARE\Microsoft\WindowsUpdate\UX\Settings";
const WU_AU_POLICY_KEY: &str = r"SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate\AU";
const DESKTOP_KEY: &str = r"Control Panel\Desktop";
const CDM_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager";
const EXPLORER_ADV_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const EXPLORER_POLICY_KEY: &str = r"Software\Policies\Microsoft\Windows\Explorer";
const SEARCH_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Search";
const COPILOT_POLICY_KEY: &str = r"Software\Policies\Microsoft\Windows\WindowsCopilot";
const WINDOWS_AI_POLICY_KEY: &str = r"Software\Policies\Microsoft\Windows\WindowsAI";
const PRIVACY_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Privacy";
const TELEMETRY_POLICY_KEY: &str = r"SOFTWARE\Policies\Microsoft\Windows\DataCollection";
const DEVICE_METADATA_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Device Metadata";

fn uac_level_from_pair(consent: u32, secure_desktop: u32) -> u8 {
    match (consent, secure_desktop) {
        (0, _) => 0,
        (2, _) => 3,
        (_, 0) => 1,
        _ => 2,
    }
}

pub fn uac_pair_from_level(level: u8) -> (u32, u32) {
    match level {
        0 => (0, 0),
        1 => (5, 0),
        3 => (2, 1),
        _ => (5, 1),
    }
}

fn uac_level_label(level: u8) -> &'static str {
    match level {
        0 => "从不通知（风险高，不推荐）",
        1 => "仅提示不暗屏",
        2 => "默认推荐（应用改系统时暗屏确认）",
        3 => "始终通知（最严格）",
        _ => "默认推荐",
    }
}

fn read_uac_info() -> UacInfo {
    #[cfg(windows)]
    {
        use crate::core::win_util::reg;
        let consent = reg::read_dword(RegHive::Hklm, UAC_KEY, "ConsentPromptBehaviorAdmin", false).unwrap_or(5);
        let sd = reg::read_dword(RegHive::Hklm, UAC_KEY, "PromptOnSecureDesktop", false).unwrap_or(1);
        UacInfo {
            level: uac_level_from_pair(consent, sd),
            consent_prompt_admin: consent,
            prompt_on_secure_desktop: sd,
        }
    }
    #[cfg(not(windows))]
    {
        UacInfo {
            level: 2,
            consent_prompt_admin: 5,
            prompt_on_secure_desktop: 1,
        }
    }
}

fn read_wu_info() -> WindowsUpdateInfo {
    #[cfg(windows)]
    {
        use crate::core::win_util::reg;
        let paused_raw = reg::read_string(RegHive::Hklm, WU_UX_KEY, "PauseUpdatesExpiryTime", false)
            .map(|(s, _)| s)
            .filter(|s| !s.trim().is_empty());
        // Only show active future pause expiry dates.
        let paused_until = paused_raw.and_then(|s| {
            chrono::DateTime::parse_from_rfc3339(&s)
                .ok()
                .filter(|dt| dt.with_timezone(&Utc) > Utc::now())
                .map(|dt| dt.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
        });
        let start = reg::read_dword(RegHive::Hklm, WU_UX_KEY, "ActiveHoursStart", false).unwrap_or(8).min(23);
        let end = reg::read_dword(RegHive::Hklm, WU_UX_KEY, "ActiveHoursEnd", false).unwrap_or(23).min(23);
        let no_reboot = reg::read_dword(RegHive::Hklm, WU_AU_POLICY_KEY, "NoAutoRebootWithLoggedOnUsers", false)
            .unwrap_or(0)
            != 0;
        WindowsUpdateInfo {
            paused_until,
            active_hours_start: start,
            active_hours_end: end,
            no_auto_reboot_with_users: no_reboot,
        }
    }
    #[cfg(not(windows))]
    {
        WindowsUpdateInfo {
            paused_until: None,
            active_hours_start: 8,
            active_hours_end: 23,
            no_auto_reboot_with_users: false,
        }
    }
}

fn read_login_info() -> LoginSecurityInfo {
    let wake_pw = power::get_power_state(KeepAwakeMode::Off)
        .map(|s| s.ac.console_lock_on_wake != 0)
        .unwrap_or(true);
    #[cfg(windows)]
    {
        use crate::core::win_util::reg;
        let timeout = reg::read_string(RegHive::Hkcu, DESKTOP_KEY, "ScreenSaveTimeOut", false)
            .and_then(|(s, _)| s.trim().parse::<u32>().ok())
            .unwrap_or(0);
        let secure = reg::read_string(RegHive::Hkcu, DESKTOP_KEY, "ScreenSaverIsSecure", false)
            .map(|(s, _)| s.trim() == "1")
            .unwrap_or(true);
        LoginSecurityInfo {
            require_password_on_wake: wake_pw,
            screen_lock_timeout_secs: timeout,
            screen_saver_secure: secure,
        }
    }
    #[cfg(not(windows))]
    {
        LoginSecurityInfo {
            require_password_on_wake: wake_pw,
            screen_lock_timeout_secs: 0,
            screen_saver_secure: true,
        }
    }
}

fn read_defender_info() -> DefenderInfo {
    let ps = r#"
$res = [pscustomobject]@{ ok = $false; rt = $null; paths = @(); note = '' }
try {
  $st = Get-MpComputerStatus -ErrorAction Stop
  $res.ok = $true
  $res.rt = [bool]$st.RealTimeProtectionEnabled
} catch {
  $res.note = '读取实时防护状态受限（可能使用了第三方杀毒软件或需管理员权限）'
}
try {
  $pref = Get-MpPreference -ErrorAction Stop
  if ($pref -and $pref.ExclusionPath) {
    $res.paths = @($pref.ExclusionPath | ForEach-Object { [string]$_ })
  }
  $res.ok = $true
} catch {
  if (-not $res.note) { $res.note = 'Windows 11 默认保护排除项列表，需管理员权限查看完整清单' }
}
$res | ConvertTo-Json -Compress -Depth 3
"#;
    if let Ok(out) = run_powershell_utf8(ps) {
        if let Ok(v) = serde_json::from_str::<Value>(out.stdout.trim()) {
            let paths = match &v["paths"] {
                Value::Array(a) => a
                    .iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .filter(|s| !s.is_empty())
                    .collect(),
                Value::String(s) if !s.is_empty() => vec![s.clone()],
                _ => vec![],
            };
            let note = v["note"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string);
            return DefenderInfo {
                available: v["ok"].as_bool().unwrap_or(false),
                real_time_enabled: v["rt"].as_bool(),
                exclusion_paths: paths,
                note,
            };
        }
    }
    DefenderInfo {
        available: false,
        real_time_enabled: None,
        exclusion_paths: vec![],
        note: Some("暂无法读取 Microsoft Defender 状态".into()),
    }
}

pub fn read_privacy_tweaks() -> PrivacyTweaks {
    #[cfg(windows)]
    {
        use crate::core::win_util::reg;
        let clip = reg::read_dword(RegHive::Hkcu, r"Software\Microsoft\Clipboard", "EnableClipboardHistory", false)
            .unwrap_or(0)
            != 0;
        let ad = reg::read_dword(
            RegHive::Hkcu,
            r"Software\Microsoft\Windows\CurrentVersion\AdvertisingInfo",
            "Enabled",
            false,
        )
        .unwrap_or(1)
            != 0;
        let start_rec = reg::read_dword(RegHive::Hkcu, EXPLORER_ADV_KEY, "Start_IrisRecommendations", false)
            .unwrap_or(1)
            != 0;
        let lock_tips = reg::read_dword(RegHive::Hkcu, CDM_KEY, "RotatingLockScreenOverlayEnabled", false)
            .unwrap_or(1)
            != 0;
        let win_tips = reg::read_dword(RegHive::Hkcu, CDM_KEY, "SoftLandingEnabled", false).unwrap_or(1) != 0;
        let game_bar = reg::read_dword(
            RegHive::Hkcu,
            r"Software\Microsoft\Windows\CurrentVersion\GameDVR",
            "AppCaptureEnabled",
            false,
        )
        .unwrap_or(1)
            != 0;
        let toast_on = reg::read_dword(
            RegHive::Hkcu,
            r"Software\Microsoft\Windows\CurrentVersion\PushNotifications",
            "ToastEnabled",
            false,
        )
        .unwrap_or(1)
            != 0;
        let disable_bing_pol = reg::read_dword(
            RegHive::Hkcu,
            EXPLORER_POLICY_KEY,
            "DisableSearchBoxSuggestions",
            false,
        )
        .unwrap_or(0);
        let bing_val = reg::read_dword(RegHive::Hkcu, SEARCH_KEY, "BingSearchEnabled", false)
            .unwrap_or(1);
        let copilot_off = reg::read_dword(
            RegHive::Hkcu,
            COPILOT_POLICY_KEY,
            "TurnOffWindowsCopilot",
            false,
        )
        .unwrap_or(0)
            != 0;
        let recall_off = reg::read_dword(
            RegHive::Hkcu,
            WINDOWS_AI_POLICY_KEY,
            "DisableAIDataAnalysis",
            false,
        )
        .unwrap_or(0)
            != 0;
        let sync_ads = reg::read_dword(
            RegHive::Hkcu,
            EXPLORER_ADV_KEY,
            "ShowSyncProviderNotifications",
            false,
        )
        .unwrap_or(1)
            != 0;
        let settings_ads = reg::read_dword(
            RegHive::Hkcu,
            CDM_KEY,
            "SubscribedContent-338393Enabled",
            false,
        )
        .unwrap_or(1)
            != 0;
        let tailored = reg::read_dword(
            RegHive::Hkcu,
            PRIVACY_KEY,
            "TailoredExperiencesWithDiagnosticDataEnabled",
            false,
        )
        .unwrap_or(1)
            != 0;
        PrivacyTweaks {
            clipboard_history: clip,
            advertising_id: ad,
            start_recommendations: start_rec,
            lock_screen_tips: lock_tips,
            windows_tips: win_tips,
            game_bar_enabled: game_bar,
            quiet_notifications: !toast_on,
            bing_search_enabled: disable_bing_pol == 0 && bing_val != 0,
            copilot_enabled: !copilot_off,
            recall_enabled: !recall_off,
            explorer_sync_ads: sync_ads,
            settings_ads,
            tailored_experiences: tailored,
        }
    }
    #[cfg(not(windows))]
    {
        PrivacyTweaks {
            clipboard_history: false,
            advertising_id: false,
            start_recommendations: false,
            lock_screen_tips: false,
            windows_tips: false,
            game_bar_enabled: true,
            quiet_notifications: false,
            bing_search_enabled: true,
            copilot_enabled: true,
            recall_enabled: true,
            explorer_sync_ads: true,
            settings_ads: true,
            tailored_experiences: true,
        }
    }
}

pub fn read_security_policy_tweaks() -> SecurityPolicyTweaks {
    #[cfg(windows)]
    {
        use crate::core::win_util::reg;
        let telem = reg::read_dword(RegHive::Hklm, TELEMETRY_POLICY_KEY, "AllowTelemetry", false)
            .map(|v| v == 0)
            .unwrap_or(false);
        let dev_meta = reg::read_dword(
            RegHive::Hklm,
            DEVICE_METADATA_KEY,
            "PreventDeviceMetadataFromNetwork",
            false,
        )
        .unwrap_or(0)
            != 0;
        SecurityPolicyTweaks {
            telemetry_minimal: telem,
            device_metadata_blocked: dev_meta,
        }
    }
    #[cfg(not(windows))]
    {
        SecurityPolicyTweaks {
            telemetry_minimal: false,
            device_metadata_blocked: false,
        }
    }
}

fn write_privacy_tweak(key: &str, enabled: bool) -> AppResult<&'static str> {
    #[cfg(windows)]
    {
        use crate::core::win_util::reg;
        let v = if enabled { 1 } else { 0 };
        let label = match key {
            "clipboardHistory" => {
                reg::write_dword(RegHive::Hkcu, r"Software\Microsoft\Clipboard", "EnableClipboardHistory", v, false)?;
                "剪贴板历史记录 (Win+V)"
            }
            "advertisingId" => {
                reg::write_dword(
                    RegHive::Hkcu,
                    r"Software\Microsoft\Windows\CurrentVersion\AdvertisingInfo",
                    "Enabled",
                    v,
                    false,
                )?;
                "个性化广告 ID"
            }
            "startRecommendations" => {
                reg::write_dword(RegHive::Hkcu, EXPLORER_ADV_KEY, "Start_IrisRecommendations", v, false)?;
                "开始菜单推荐与提示"
            }
            "lockScreenTips" => {
                reg::write_dword(RegHive::Hkcu, CDM_KEY, "RotatingLockScreenOverlayEnabled", v, false)?;
                reg::write_dword(RegHive::Hkcu, CDM_KEY, "SubscribedContent-338387Enabled", v, false)?;
                "锁屏界面趣闻与提示"
            }
            "windowsTips" => {
                reg::write_dword(RegHive::Hkcu, CDM_KEY, "SoftLandingEnabled", v, false)?;
                reg::write_dword(RegHive::Hkcu, CDM_KEY, "SubscribedContent-338389Enabled", v, false)?;
                "Windows 使用技巧与弹窗建议"
            }
            "gameBarEnabled" => {
                reg::write_dword(
                    RegHive::Hkcu,
                    r"Software\Microsoft\Windows\CurrentVersion\GameDVR",
                    "AppCaptureEnabled",
                    v,
                    false,
                )?;
                "Xbox Game Bar 后台录制"
            }
            "quietNotifications" => {
                reg::write_dword(
                    RegHive::Hkcu,
                    r"Software\Microsoft\Windows\CurrentVersion\PushNotifications",
                    "ToastEnabled",
                    if enabled { 0 } else { 1 },
                    false,
                )?;
                "系统横幅通知静音（勿扰）"
            }
            "bingSearchEnabled" => {
                reg::write_dword(
                    RegHive::Hkcu,
                    EXPLORER_POLICY_KEY,
                    "DisableSearchBoxSuggestions",
                    if enabled { 0 } else { 1 },
                    false,
                )?;
                reg::write_dword(RegHive::Hkcu, SEARCH_KEY, "BingSearchEnabled", v, false)?;
                "开始菜单 Bing 网页搜索建议（重启资源管理器生效）"
            }
            "copilotEnabled" => {
                reg::write_dword(
                    RegHive::Hkcu,
                    COPILOT_POLICY_KEY,
                    "TurnOffWindowsCopilot",
                    if enabled { 0 } else { 1 },
                    false,
                )?;
                "Windows Copilot 侧边栏入口"
            }
            "recallEnabled" => {
                reg::write_dword(
                    RegHive::Hkcu,
                    WINDOWS_AI_POLICY_KEY,
                    "DisableAIDataAnalysis",
                    if enabled { 0 } else { 1 },
                    false,
                )?;
                "Windows Recall AI 屏幕快照"
            }
            "explorerSyncAds" => {
                reg::write_dword(
                    RegHive::Hkcu,
                    EXPLORER_ADV_KEY,
                    "ShowSyncProviderNotifications",
                    v,
                    false,
                )?;
                "资源管理器 OneDrive 推广横幅"
            }
            "settingsAds" => {
                for name in [
                    "SubscribedContent-338393Enabled",
                    "SubscribedContent-353694Enabled",
                    "SubscribedContent-353696Enabled",
                ] {
                    reg::write_dword(RegHive::Hkcu, CDM_KEY, name, v, false)?;
                }
                "Windows 设置页推荐与广告"
            }
            "tailoredExperiences" => {
                reg::write_dword(
                    RegHive::Hkcu,
                    PRIVACY_KEY,
                    "TailoredExperiencesWithDiagnosticDataEnabled",
                    v,
                    false,
                )?;
                "基于诊断数据的个性化推荐"
            }
            _ => return Err(AppError::InvalidInput(format!("不支持的隐私开关: {key}"))),
        };
        Ok(label)
    }
    #[cfg(not(windows))]
    {
        let _ = (key, enabled);
        Err(AppError::System("仅支持 Windows".into()))
    }
}

pub fn validate_defender_exclusion_path(raw: &str, require_exists: bool) -> AppResult<String> {
    let clean = raw.trim().trim_matches('"').trim();
    if clean.is_empty() || clean.len() > 260 || clean.chars().any(char::is_control) {
        return Err(AppError::InvalidInput("排除目录路径长度或字符不合法".into()));
    }
    let p = Path::new(clean);
    if !p.is_absolute() {
        return Err(AppError::InvalidInput("请填写完整的绝对路径（例如 D:\\Projects）".into()));
    }
    let norm = clean.trim_end_matches(['\\', '/']).to_lowercase();
    // Never allow excluding an entire drive root (e.g. `c:`) or core Windows system folders.
    if norm.len() <= 2 && norm.ends_with(':') {
        return Err(AppError::InvalidInput("安全保护：禁止将整个磁盘根目录加入杀毒排除项".into()));
    }
    if norm == r"c:\windows"
        || norm == r"c:\windows\system32"
        || norm == r"c:\program files"
        || norm == r"c:\program files (x86)"
        || norm == r"c:\users"
    {
        return Err(AppError::InvalidInput("安全保护：禁止将核心系统目录加入排除项".into()));
    }
    if require_exists && !p.is_dir() {
        return Err(AppError::NotFound(format!("目录不存在: {clean}")));
    }
    Ok(clean.to_string())
}

/// Discovers existing local developer/build cache directories suitable as optional Microsoft Defender
/// exclusions to reduce real-time scan contention during builds. Pure local `Path::is_dir` checks.
pub fn list_recommended_defender_exclusions(
    existing_exclusions: &[String],
) -> Vec<crate::core::types::RecommendedDefenderExclusion> {
    use std::collections::HashSet;
    use std::path::PathBuf;

    let norm_set: HashSet<String> = existing_exclusions
        .iter()
        .map(|s| s.trim().trim_end_matches(['\\', '/']).to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();

    let env_dir = |key: &str| -> Option<PathBuf> {
        std::env::var(key)
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let user = env_dir("USERPROFILE");
    let local = env_dir("LOCALAPPDATA");
    let roaming = env_dir("APPDATA");

    let mut candidates: Vec<(&str, &str, &str, Option<PathBuf>)> = vec![
        (
            "cargo",
            "Rust Cargo 缓存与工具",
            "大幅降低 rustc / cargo 编译时 MsMpEng.exe 逐个扫描 .rlib/.exe 的 CPU 与磁盘抢占",
            env_dir("CARGO_HOME").or_else(|| user.as_ref().map(|u| u.join(".cargo"))),
        ),
        (
            "rustup",
            "Rustup 工具链目录",
            "包含 rustc / std / llvm 二进制文件，避免每次构建反复校验工具链",
            env_dir("RUSTUP_HOME").or_else(|| user.as_ref().map(|u| u.join(".rustup"))),
        ),
        (
            "pnpm_store",
            "pnpm 全局包存储",
            "前端安装/打包会产生海量硬链接小文件，排除后可明显减轻杀毒 I/O 占用",
            local.as_ref().map(|l| l.join("pnpm").join("store")),
        ),
        (
            "npm_cache",
            "npm 本地缓存",
            "Node.js 包下载与解压缓存目录",
            local
                .as_ref()
                .map(|l| l.join("npm-cache"))
                .filter(|p| p.is_dir())
                .or_else(|| roaming.as_ref().map(|r| r.join("npm-cache"))),
        ),
        (
            "pip_cache",
            "Python pip 缓存",
            "Python wheel/源码包缓存，减少安装依赖时的扫描耗时",
            local.as_ref().map(|l| l.join("pip").join("cache")),
        ),
        (
            "uv_cache",
            "Python uv 缓存",
            "uv 高速包管理器全局缓存目录",
            local.as_ref().map(|l| l.join("uv").join("cache")),
        ),
        (
            "gradle",
            "Gradle 构建缓存",
            "Java / Android / Kotlin 依赖与构建缓存",
            user.as_ref().map(|u| u.join(".gradle").join("caches")),
        ),
        (
            "maven",
            "Maven 本地仓库",
            "Java Maven 依赖 JAR 包仓库",
            user.as_ref().map(|u| u.join(".m2").join("repository")),
        ),
        (
            "nuget",
            ".NET NuGet 包缓存",
            "C# / .NET / MSBuild 还原包缓存",
            user.as_ref().map(|u| u.join(".nuget").join("packages")),
        ),
        (
            "go_pkg",
            "Go 模块与构建缓存",
            "Go 语言模块依赖与编译缓存",
            env_dir("GOPATH")
                .map(|g| g.join("pkg"))
                .or_else(|| user.as_ref().map(|u| u.join("go").join("pkg"))),
        ),
        (
            "vcpkg",
            "vcpkg C/C++ 缓存",
            "C/C++ 原生库编译缓存",
            local.as_ref().map(|l| l.join("vcpkg")),
        ),
    ];

    let mut seen_paths: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for (id, label, desc, maybe_path) in candidates.drain(..) {
        let Some(p) = maybe_path else { continue };
        let raw = p.to_string_lossy().into_owned();
        let Ok(clean) = validate_defender_exclusion_path(&raw, true) else {
            continue;
        };
        let norm = clean.trim_end_matches(['\\', '/']).to_ascii_lowercase();
        if !seen_paths.insert(norm.clone()) {
            continue;
        }
        let already_excluded = norm_set.iter().any(|ex| {
            norm == *ex
                || norm
                    .strip_prefix(ex.as_str())
                    .is_some_and(|rest| rest.starts_with('\\') || rest.starts_with('/'))
        });
        out.push(crate::core::types::RecommendedDefenderExclusion {
            id: id.into(),
            label: label.into(),
            desc: desc.into(),
            path: clean,
            already_excluded,
        });
    }
    out
}

pub fn get_security_snapshot() -> AppResult<SecuritySnapshot> {
    Ok(SecuritySnapshot {
        login: read_login_info(),
        uac: read_uac_info(),
        windows_update: read_wu_info(),
        defender: read_defender_info(),
        privacy: read_privacy_tweaks(),
        policy_tweaks: read_security_policy_tweaks(),
    })
}

/// Direct elevated policy writer strictly validated inside `elevation/mod.rs`.
pub fn set_security_policy_direct(key: &str, value: &Value) -> AppResult<Value> {
    #[cfg(windows)]
    {
        use crate::core::win_util::reg;
        match key {
            "uac_level" => {
                let level = value["level"]
                    .as_u64()
                    .ok_or_else(|| AppError::InvalidInput("缺少 level".into()))? as u8;
                if level > 3 {
                    return Err(AppError::InvalidInput("UAC 等级仅支持 0–3".into()));
                }
                let (consent, sd) = uac_pair_from_level(level);
                reg::write_dword(RegHive::Hklm, UAC_KEY, "ConsentPromptBehaviorAdmin", consent, false)?;
                reg::write_dword(RegHive::Hklm, UAC_KEY, "PromptOnSecureDesktop", sd, false)?;
                Ok(json!({ "level": level, "consent": consent, "secureDesktop": sd }))
            }
            "wu_pause_days" => {
                let days = value["days"].as_u64().unwrap_or(0).min(35) as i64;
                if days == 0 {
                    for name in [
                        "PauseUpdatesExpiryTime",
                        "PauseUpdatesStartTime",
                        "PauseFeatureUpdatesStartTime",
                        "PauseFeatureUpdatesEndTime",
                        "PauseQualityUpdatesStartTime",
                        "PauseQualityUpdatesEndTime",
                    ] {
                        let _ = reg::delete_value(RegHive::Hklm, WU_UX_KEY, name, false);
                    }
                    Ok(json!({ "pausedUntil": null }))
                } else {
                    let now = Utc::now();
                    let until = now + Duration::days(days);
                    let start_s = now.format("%Y-%m-%dT%H:%M:%SZ").to_string();
                    let end_s = until.format("%Y-%m-%dT%H:%M:%SZ").to_string();
                    reg::write_string(RegHive::Hklm, WU_UX_KEY, "PauseUpdatesStartTime", &start_s, false, false)?;
                    reg::write_string(RegHive::Hklm, WU_UX_KEY, "PauseUpdatesExpiryTime", &end_s, false, false)?;
                    reg::write_string(RegHive::Hklm, WU_UX_KEY, "PauseFeatureUpdatesStartTime", &start_s, false, false)?;
                    reg::write_string(RegHive::Hklm, WU_UX_KEY, "PauseFeatureUpdatesEndTime", &end_s, false, false)?;
                    reg::write_string(RegHive::Hklm, WU_UX_KEY, "PauseQualityUpdatesStartTime", &start_s, false, false)?;
                    reg::write_string(RegHive::Hklm, WU_UX_KEY, "PauseQualityUpdatesEndTime", &end_s, false, false)?;
                    Ok(json!({ "pausedUntil": end_s, "days": days }))
                }
            }
            "wu_policy" => {
                let start = value["activeHoursStart"].as_u64().unwrap_or(8).min(23) as u32;
                let end = value["activeHoursEnd"].as_u64().unwrap_or(23).min(23) as u32;
                let no_reboot = value["noAutoRebootWithUsers"].as_bool().unwrap_or(false);
                reg::write_dword(RegHive::Hklm, WU_UX_KEY, "ActiveHoursStart", start, false)?;
                reg::write_dword(RegHive::Hklm, WU_UX_KEY, "ActiveHoursEnd", end, false)?;
                reg::write_dword(RegHive::Hklm, WU_UX_KEY, "IsActiveHoursEnabled", 1, false)?;
                reg::write_dword(
                    RegHive::Hklm,
                    WU_AU_POLICY_KEY,
                    "NoAutoRebootWithLoggedOnUsers",
                    if no_reboot { 1 } else { 0 },
                    false,
                )?;
                Ok(json!({ "activeHoursStart": start, "activeHoursEnd": end, "noAutoRebootWithUsers": no_reboot }))
            }
            "defender_list" => {
                let info = read_defender_info();
                Ok(serde_json::to_value(info)?)
            }
            "defender_add_excl" => {
                let raw = value["path"].as_str().unwrap_or("");
                let clean = validate_defender_exclusion_path(raw, true)?;
                let q = ps_quote(&clean)?;
                let out = run_powershell_utf8(&format!("Add-MpPreference -ExclusionPath {q}"))?;
                if out.code != 0 {
                    return Err(AppError::System(format!(
                        "添加 Defender 排除目录失败: {}",
                        out.stderr.trim()
                    )));
                }
                Ok(json!({ "added": clean }))
            }
            "defender_remove_excl" => {
                let raw = value["path"].as_str().unwrap_or("");
                let clean = validate_defender_exclusion_path(raw, false)?;
                let q = ps_quote(&clean)?;
                let out = run_powershell_utf8(&format!("Remove-MpPreference -ExclusionPath {q}"))?;
                if out.code != 0 {
                    return Err(AppError::System(format!(
                        "移除 Defender 排除目录失败: {}",
                        out.stderr.trim()
                    )));
                }
                Ok(json!({ "removed": clean }))
            }
            "telemetry_minimal" => {
                let enabled = value["enabled"].as_bool().unwrap_or(false);
                if enabled {
                    reg::write_dword(RegHive::Hklm, TELEMETRY_POLICY_KEY, "AllowTelemetry", 0, false)?;
                } else {
                    let _ = reg::delete_value(RegHive::Hklm, TELEMETRY_POLICY_KEY, "AllowTelemetry", false);
                }
                Ok(json!({ "telemetryMinimal": enabled }))
            }
            "device_metadata_blocked" => {
                let enabled = value["enabled"].as_bool().unwrap_or(false);
                reg::write_dword(
                    RegHive::Hklm,
                    DEVICE_METADATA_KEY,
                    "PreventDeviceMetadataFromNetwork",
                    if enabled { 1 } else { 0 },
                    false,
                )?;
                Ok(json!({ "deviceMetadataBlocked": enabled }))
            }
            _ => Err(AppError::InvalidInput(format!("不允许的安全策略键: {key}"))),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (key, value);
        Err(AppError::System("仅支持 Windows".into()))
    }
}

// ==================== Action Handlers ====================

pub struct SecurityUacSetAction;
impl ActionHandler for SecurityUacSetAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "security.uac.set".into(),
            module: "security".into(),
            title: "调整 UAC 管理员确认弹窗等级".into(),
            description: "设置 Windows 用户账户控制 (UAC) 通知严格程度（支持一键回滚）".into(),
            risk: RiskLevel::High,
            requires_elevation: true,
            reversible: true,
        }
    }
    fn read_state(&self, _ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        Ok(serde_json::to_value(read_uac_info())?)
    }
    fn preview(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let cur = read_uac_info();
        let level = input["level"]
            .as_u64()
            .ok_or_else(|| AppError::InvalidInput("缺少 level".into()))? as u8;
        if level > 3 {
            return Err(AppError::InvalidInput("UAC 等级必须在 0–3 之间".into()));
        }
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: self.spec().title,
            summary: format!("UAC 等级：{} → {}", uac_level_label(cur.level), uac_level_label(level)),
            risk: RiskLevel::High,
            requires_elevation: true,
            changed: cur.level != level,
            before: json!({ "level": cur.level }),
            after: json!({ "level": level }),
        })
    }
    fn apply(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let level = input["level"].as_u64().unwrap_or(2) as u8;
        ctx.elevated.execute(ElevatedCommand::SetSecurityPolicy {
            key: "uac_level".into(),
            value: json!({ "level": level }),
        })?;
        Ok((
            format!("已将管理员确认等级调整为「{}」", uac_level_label(level)),
            json!({ "level": level }),
            true,
        ))
    }
    fn rollback(&self, snap: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let prev = snap["level"].as_u64().unwrap_or(2) as u8;
        ctx.elevated.execute(ElevatedCommand::SetSecurityPolicy {
            key: "uac_level".into(),
            value: json!({ "level": prev }),
        })?;
        Ok((
            format!("已还原 UAC 等级为「{}」", uac_level_label(prev)),
            json!({ "level": prev }),
            true,
        ))
    }
}

pub struct SecurityUpdatePauseAction;
impl ActionHandler for SecurityUpdatePauseAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "security.update.pause".into(),
            module: "security".into(),
            title: "暂停 / 恢复 Windows 更新".into(),
            description: "安全暂停系统自动更新 7 / 14 / 35 天，或随时恢复更新".into(),
            risk: RiskLevel::High,
            requires_elevation: true,
            reversible: true,
        }
    }
    fn read_state(&self, _ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        Ok(serde_json::to_value(read_wu_info())?)
    }
    fn preview(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let days = input["days"].as_u64().unwrap_or(0).min(35);
        let cur = read_wu_info();
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: self.spec().title,
            summary: if days == 0 {
                "恢复 Windows 自动更新".into()
            } else {
                format!("暂停 Windows 更新 {days} 天")
            },
            risk: RiskLevel::High,
            requires_elevation: true,
            changed: true,
            before: json!({ "wasPaused": cur.paused_until.is_some(), "pausedUntil": cur.paused_until }),
            after: json!({ "days": days }),
        })
    }
    fn apply(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let days = input["days"].as_u64().unwrap_or(0).min(35);
        let res = ctx.elevated.execute(ElevatedCommand::SetSecurityPolicy {
            key: "wu_pause_days".into(),
            value: json!({ "days": days }),
        })?;
        let msg = if days == 0 {
            "已恢复 Windows 自动更新".into()
        } else {
            format!("已暂停 Windows 更新 {days} 天")
        };
        Ok((msg, res, true))
    }
    fn rollback(&self, _snap: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        ctx.elevated.execute(ElevatedCommand::SetSecurityPolicy {
            key: "wu_pause_days".into(),
            value: json!({ "days": 0 }),
        })?;
        Ok(("已恢复 Windows 更新状态".into(), json!({ "days": 0 }), true))
    }
}

pub struct SecurityUpdatePolicyAction;
impl ActionHandler for SecurityUpdatePolicyAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "security.update.policy".into(),
            module: "security".into(),
            title: "保存更新活跃时间与防重启策略".into(),
            description: "设置日常使用时段，禁止更新后在已登录时擅自自动重启电脑".into(),
            risk: RiskLevel::High,
            requires_elevation: true,
            reversible: true,
        }
    }
    fn read_state(&self, _ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        Ok(serde_json::to_value(read_wu_info())?)
    }
    fn preview(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let cur = read_wu_info();
        let start = input["activeHoursStart"].as_u64().unwrap_or(cur.active_hours_start as u64).min(23) as u32;
        let end = input["activeHoursEnd"].as_u64().unwrap_or(cur.active_hours_end as u64).min(23) as u32;
        let no_reboot = input["noAutoRebootWithUsers"]
            .as_bool()
            .unwrap_or(cur.no_auto_reboot_with_users);
        let changed = start != cur.active_hours_start
            || end != cur.active_hours_end
            || no_reboot != cur.no_auto_reboot_with_users;
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: self.spec().title,
            summary: format!(
                "活跃时间 {start:02}:00–{end:02}:00，防自动重启：{}",
                if no_reboot { "开启" } else { "关闭" }
            ),
            risk: RiskLevel::High,
            requires_elevation: true,
            changed,
            before: json!({
                "activeHoursStart": cur.active_hours_start,
                "activeHoursEnd": cur.active_hours_end,
                "noAutoRebootWithUsers": cur.no_auto_reboot_with_users,
            }),
            after: json!({
                "activeHoursStart": start,
                "activeHoursEnd": end,
                "noAutoRebootWithUsers": no_reboot,
            }),
        })
    }
    fn apply(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let cur = read_wu_info();
        let payload = json!({
            "activeHoursStart": input["activeHoursStart"].as_u64().unwrap_or(cur.active_hours_start as u64).min(23),
            "activeHoursEnd": input["activeHoursEnd"].as_u64().unwrap_or(cur.active_hours_end as u64).min(23),
            "noAutoRebootWithUsers": input["noAutoRebootWithUsers"].as_bool().unwrap_or(cur.no_auto_reboot_with_users),
        });
        ctx.elevated.execute(ElevatedCommand::SetSecurityPolicy {
            key: "wu_policy".into(),
            value: payload.clone(),
        })?;
        Ok(("已保存 Windows 更新时段与防自动重启策略".into(), payload, true))
    }
    fn rollback(&self, snap: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        ctx.elevated.execute(ElevatedCommand::SetSecurityPolicy {
            key: "wu_policy".into(),
            value: snap.clone(),
        })?;
        Ok(("已还原 Windows 更新策略".into(), snap.clone(), true))
    }
}

pub struct SecurityDefenderExclAction;
impl ActionHandler for SecurityDefenderExclAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "security.defender.exclusion".into(),
            module: "security".into(),
            title: "管理 Defender 杀毒排除目录".into(),
            description: "添加或移除代码仓库/编译缓存白名单目录，减少编译卡顿（禁止排除整个盘符）".into(),
            risk: RiskLevel::High,
            requires_elevation: true,
            reversible: true,
        }
    }
    fn read_state(&self, _ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        Ok(json!({}))
    }
    fn preview(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let op = input["op"].as_str().unwrap_or("add");
        let raw = input["path"].as_str().unwrap_or("");
        let clean = validate_defender_exclusion_path(raw, op == "add")?;
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: self.spec().title,
            summary: format!("{} Defender 排除目录：{clean}", if op == "add" { "添加" } else { "移除" }),
            risk: RiskLevel::High,
            requires_elevation: true,
            changed: true,
            before: json!({ "op": op, "path": clean }),
            after: json!({ "op": op, "path": clean }),
        })
    }
    fn apply(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let op = input["op"].as_str().unwrap_or("add");
        let clean = validate_defender_exclusion_path(input["path"].as_str().unwrap_or(""), op == "add")?;
        let key = if op == "remove" { "defender_remove_excl" } else { "defender_add_excl" };
        ctx.elevated.execute(ElevatedCommand::SetSecurityPolicy {
            key: key.into(),
            value: json!({ "path": clean }),
        })?;
        Ok((
            format!("已{}排除目录「{clean}」", if op == "remove" { "移除" } else { "添加" }),
            json!({ "op": op, "path": clean }),
            true,
        ))
    }
    fn rollback(&self, snap: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let orig_op = snap["op"].as_str().unwrap_or("add");
        let path = snap["path"].as_str().unwrap_or("");
        let inv_key = if orig_op == "add" { "defender_remove_excl" } else { "defender_add_excl" };
        ctx.elevated.execute(ElevatedCommand::SetSecurityPolicy {
            key: inv_key.into(),
            value: json!({ "path": path }),
        })?;
        Ok((format!("已回滚 Defender 排除目录「{path}」"), snap.clone(), true))
    }
}

pub struct SecurityPrivacySetAction;
impl ActionHandler for SecurityPrivacySetAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "security.privacy.set".into(),
            module: "security".into(),
            title: "调整隐私与通知勿扰开关".into(),
            description: "开关剪贴板历史、广告 ID、开始菜单/锁屏推荐、提示弹窗、Game Bar 与通知静音".into(),
            risk: RiskLevel::Safe,
            requires_elevation: false,
            reversible: true,
        }
    }
    fn read_state(&self, _ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        Ok(serde_json::to_value(read_privacy_tweaks())?)
    }
    fn preview(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let key = input["key"]
            .as_str()
            .ok_or_else(|| AppError::InvalidInput("缺少 key".into()))?;
        let enabled = input["enabled"]
            .as_bool()
            .ok_or_else(|| AppError::InvalidInput("缺少 enabled".into()))?;
        let cur = read_privacy_tweaks();
        let prev = match key {
            "clipboardHistory" => cur.clipboard_history,
            "advertisingId" => cur.advertising_id,
            "startRecommendations" => cur.start_recommendations,
            "lockScreenTips" => cur.lock_screen_tips,
            "windowsTips" => cur.windows_tips,
            "gameBarEnabled" => cur.game_bar_enabled,
            "quietNotifications" => cur.quiet_notifications,
            "bingSearchEnabled" => cur.bing_search_enabled,
            "copilotEnabled" => cur.copilot_enabled,
            "recallEnabled" => cur.recall_enabled,
            "explorerSyncAds" => cur.explorer_sync_ads,
            "settingsAds" => cur.settings_ads,
            "tailoredExperiences" => cur.tailored_experiences,
            _ => return Err(AppError::InvalidInput(format!("不支持的隐私项: {key}"))),
        };
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: self.spec().title,
            summary: format!("{} {key}", if enabled { "开启" } else { "关闭" }),
            risk: RiskLevel::Safe,
            requires_elevation: false,
            changed: prev != enabled,
            before: json!({ "key": key, "enabled": prev }),
            after: json!({ "key": key, "enabled": enabled }),
        })
    }
    fn apply(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let key = input["key"].as_str().unwrap_or("");
        let enabled = input["enabled"].as_bool().unwrap_or(false);
        let label = write_privacy_tweak(key, enabled)?;
        Ok((
            format!("已{}「{label}」", if enabled { "开启" } else { "关闭" }),
            json!({ "key": key, "enabled": enabled }),
            false,
        ))
    }
    fn rollback(&self, snap: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let key = snap["key"].as_str().unwrap_or("");
        let prev = snap["enabled"].as_bool().unwrap_or(false);
        let label = write_privacy_tweak(key, prev)?;
        Ok((format!("已还原「{label}」"), json!({ "key": key, "enabled": prev }), false))
    }
}

pub struct SecurityPolicyTweakAction;
impl ActionHandler for SecurityPolicyTweakAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "security.policy_tweak.set".into(),
            module: "security".into(),
            title: "调整系统级遥测与设备安装策略".into(),
            description: "最小化 Windows 诊断遥测上报或禁止接入硬件时自动下载厂商推广应用（支持一键回滚）".into(),
            risk: RiskLevel::Elevated,
            requires_elevation: true,
            reversible: true,
        }
    }
    fn read_state(&self, _ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        Ok(serde_json::to_value(read_security_policy_tweaks())?)
    }
    fn preview(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let key = input["key"]
            .as_str()
            .ok_or_else(|| AppError::InvalidInput("缺少 key".into()))?;
        let enabled = input["enabled"]
            .as_bool()
            .ok_or_else(|| AppError::InvalidInput("缺少 enabled".into()))?;
        let cur = read_security_policy_tweaks();
        let (prev, label) = match key {
            "telemetryMinimal" => (cur.telemetry_minimal, "将诊断数据遥测降至最低"),
            "deviceMetadataBlocked" => (cur.device_metadata_blocked, "禁止插硬件时自动安装厂商应用"),
            _ => return Err(AppError::InvalidInput(format!("不支持的策略项: {key}"))),
        };
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: self.spec().title,
            summary: format!("{}「{label}」", if enabled { "开启" } else { "关闭" }),
            risk: RiskLevel::Elevated,
            requires_elevation: true,
            changed: prev != enabled,
            before: json!({ "key": key, "enabled": prev }),
            after: json!({ "key": key, "enabled": enabled }),
        })
    }
    fn apply(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let key = input["key"].as_str().unwrap_or("");
        let enabled = input["enabled"].as_bool().unwrap_or(false);
        let (policy_key, label) = match key {
            "telemetryMinimal" => ("telemetry_minimal", "将诊断数据遥测降至最低"),
            "deviceMetadataBlocked" => ("device_metadata_blocked", "禁止插硬件时自动安装厂商应用"),
            _ => return Err(AppError::InvalidInput(format!("不支持的策略项: {key}"))),
        };
        ctx.elevated.execute(ElevatedCommand::SetSecurityPolicy {
            key: policy_key.into(),
            value: json!({ "enabled": enabled }),
        })?;
        Ok((
            format!("已{}「{label}」", if enabled { "开启" } else { "关闭" }),
            json!({ "key": key, "enabled": enabled }),
            true,
        ))
    }
    fn rollback(&self, snap: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let key = snap["key"].as_str().unwrap_or("");
        let prev = snap["enabled"].as_bool().unwrap_or(false);
        let policy_key = match key {
            "telemetryMinimal" => "telemetry_minimal",
            "deviceMetadataBlocked" => "device_metadata_blocked",
            _ => return Err(AppError::InvalidInput(format!("不支持的策略项: {key}"))),
        };
        ctx.elevated.execute(ElevatedCommand::SetSecurityPolicy {
            key: policy_key.into(),
            value: json!({ "enabled": prev }),
        })?;
        Ok((format!("已还原策略项 {key}"), json!({ "key": key, "enabled": prev }), true))
    }
}

pub struct SecurityScreenLockSetAction;
impl ActionHandler for SecurityScreenLockSetAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "security.screen_lock.set".into(),
            module: "security".into(),
            title: "设置离开自动锁屏超时".into(),
            description: "调整空闲后自动锁屏等待时间及唤醒保护设置".into(),
            risk: RiskLevel::Safe,
            requires_elevation: false,
            reversible: true,
        }
    }
    fn read_state(&self, _ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        Ok(serde_json::to_value(read_login_info())?)
    }
    fn preview(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let cur = read_login_info();
        let timeout = input["timeoutSecs"].as_u64().unwrap_or(cur.screen_lock_timeout_secs as u64).min(86400) as u32;
        let secure = input["secure"].as_bool().unwrap_or(cur.screen_saver_secure);
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: self.spec().title,
            summary: if timeout == 0 {
                "关闭空闲自动屏保锁屏".into()
            } else {
                format!("空闲 {} 分钟后自动锁屏", timeout / 60)
            },
            risk: RiskLevel::Safe,
            requires_elevation: false,
            changed: timeout != cur.screen_lock_timeout_secs || secure != cur.screen_saver_secure,
            before: json!({ "timeoutSecs": cur.screen_lock_timeout_secs, "secure": cur.screen_saver_secure }),
            after: json!({ "timeoutSecs": timeout, "secure": secure }),
        })
    }
    fn apply(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let timeout = input["timeoutSecs"].as_u64().unwrap_or(0).min(86400) as u32;
        let secure = input["secure"].as_bool().unwrap_or(true);
        #[cfg(windows)]
        {
            use crate::core::win_util::reg;
            reg::write_string(RegHive::Hkcu, DESKTOP_KEY, "ScreenSaveTimeOut", &timeout.to_string(), false, false)?;
            reg::write_string(RegHive::Hkcu, DESKTOP_KEY, "ScreenSaverIsSecure", if secure { "1" } else { "0" }, false, false)?;
            reg::write_string(RegHive::Hkcu, DESKTOP_KEY, "ScreenSaveActive", if timeout > 0 { "1" } else { "0" }, false, false)?;
        }
        let msg = if timeout == 0 {
            "已关闭空闲屏保锁屏".into()
        } else {
            format!("已设置空闲 {} 分钟后自动锁屏", (timeout / 60).max(1))
        };
        Ok((msg, json!({ "timeoutSecs": timeout, "secure": secure }), false))
    }
    fn rollback(&self, snap: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let timeout = snap["timeoutSecs"].as_u64().unwrap_or(0) as u32;
        let secure = snap["secure"].as_bool().unwrap_or(true);
        #[cfg(windows)]
        {
            use crate::core::win_util::reg;
            reg::write_string(RegHive::Hkcu, DESKTOP_KEY, "ScreenSaveTimeOut", &timeout.to_string(), false, false)?;
            reg::write_string(RegHive::Hkcu, DESKTOP_KEY, "ScreenSaverIsSecure", if secure { "1" } else { "0" }, false, false)?;
            reg::write_string(RegHive::Hkcu, DESKTOP_KEY, "ScreenSaveActive", if timeout > 0 { "1" } else { "0" }, false, false)?;
        }
        Ok(("已还原自动锁屏设置".into(), snap.clone(), false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defender_exclusion_blocks_roots_and_system_dirs() {
        assert!(validate_defender_exclusion_path(r"C:\", false).is_err());
        assert!(validate_defender_exclusion_path(r"D:", false).is_err());
        assert!(validate_defender_exclusion_path(r"C:\Windows", false).is_err());
        assert!(validate_defender_exclusion_path(r"C:\Windows\System32", false).is_err());
        assert!(validate_defender_exclusion_path(r"relative\dir", false).is_err());
        assert!(validate_defender_exclusion_path(r"D:\Code\MyRepo", false).is_ok());
    }

    #[test]
    fn uac_level_mapping_roundtrip() {
        for lvl in 0..=3u8 {
            let (c, s) = uac_pair_from_level(lvl);
            assert_eq!(uac_level_from_pair(c, s), lvl);
        }
    }
}
