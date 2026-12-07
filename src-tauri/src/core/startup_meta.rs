use std::path::Path;

use crate::core::win_util::read_exe_version_info;

pub struct FriendlyMeta {
    pub display_name: String,
    pub friendly_desc: String,
    /// "app" | "updater" | "hardware" | "system"
    pub category: String,
    /// "safe_to_disable" | "recommend_disable" | "recommend_keep" | "neutral"
    pub advice: String,
    pub advice_label: String,
    pub publisher: Option<String>,
}

struct KnownRule {
    needle: &'static str,
    display_name: &'static str,
    desc: &'static str,
    category: &'static str,
    advice: &'static str,
}

const KNOWN_RULES: &[KnownRule] = &[
    // System core
    KnownRule { needle: "ctfmon", display_name: "Windows 输入法服务", desc: "系统文字输入核心组件，关闭后可能无法切换中文输入法", category: "system", advice: "recommend_keep" },
    KnownRule { needle: "securityhealth", display_name: "Windows 安全中心", desc: "系统自带病毒防护与状态栏图标", category: "system", advice: "recommend_keep" },
    // Drivers & Hardware
    KnownRule { needle: "rtkauduservice", display_name: "Realtek 声卡服务", desc: "板载声卡与音频接口检测后台服务", category: "hardware", advice: "recommend_keep" },
    KnownRule { needle: "nvbackend", display_name: "NVIDIA 驱动后台", desc: "显卡驱动配套辅助服务", category: "hardware", advice: "neutral" },
    KnownRule { needle: "igfx", display_name: "Intel 核显控制组件", desc: "英特尔集成显卡托盘与显示配置服务", category: "hardware", advice: "neutral" },
    KnownRule { needle: "intelgraphicssoftware", display_name: "Intel® Graphics Software", desc: "英特尔显卡控制面板与驱动托盘程序（商店/MSIX 应用）", category: "hardware", advice: "neutral" },
    KnownRule { needle: "intelarcsoftware", display_name: "Intel® Graphics Software", desc: "英特尔显卡控制面板与驱动托盘程序（商店/MSIX 应用）", category: "hardware", advice: "neutral" },
    KnownRule { needle: "acpowernotification", display_name: "华硕电源状态提示", desc: "ASUS 奥创中心电源通知组件", category: "hardware", advice: "safe_to_disable" },
    KnownRule { needle: "armourysocketserver", display_name: "华硕奥创后台服务", desc: "ASUS Armoury Crate 硬件灯效与外设通信组件", category: "hardware", advice: "neutral" },
    KnownRule { needle: "noisecancelingengine", display_name: "华硕 AI 降噪引擎", desc: "ASUS 麦克风/扬声器双向降噪后台", category: "hardware", advice: "safe_to_disable" },
    KnownRule { needle: "p508poweragent", display_name: "ROG 鼠标电量助手", desc: "华硕 ROG 无线鼠标电量与连接监控", category: "hardware", advice: "neutral" },
    KnownRule { needle: "ace-tray", display_name: "腾讯游戏反作弊 (ACE)", desc: "部分腾讯游戏的反作弊托盘组件，不开游戏可关闭（进游戏时会自动拉起）", category: "hardware", advice: "safe_to_disable" },
    // Common updaters & background helpers
    KnownRule { needle: "quarkclouddriveupdater", display_name: "夸克网盘自动更新", desc: "后台检查夸克网盘版本更新，关闭不影响手动打开网盘", category: "updater", advice: "recommend_disable" },
    KnownRule { needle: "quarkupdater", display_name: "夸克自动更新", desc: "后台检查夸克浏览器版本更新，关闭不影响正常使用", category: "updater", advice: "recommend_disable" },
    KnownRule { needle: "wpsupdate", display_name: "WPS 自动更新", desc: "WPS Office 登录后台更新与加速进程，关闭不影响打开文档", category: "updater", advice: "recommend_disable" },
    KnownRule { needle: "baiduyundetect", display_name: "百度网盘后台检测", desc: "百度网盘常驻更新与网页唤起检测，关闭不影响手动使用网盘", category: "updater", advice: "recommend_disable" },
    KnownRule { needle: "ituneshelper", display_name: "iTunes 设备连接助手", desc: "检测 iPhone/iPad 插入自动打开 iTunes，不常用可关闭", category: "updater", advice: "recommend_disable" },
    KnownRule { needle: "applemobiledevicelauncher", display_name: "Apple 设备", desc: "检测 iPhone/iPad 连接的后台启动器（商店/MSIX 应用），不常连线可关闭", category: "updater", advice: "safe_to_disable" },
    KnownRule { needle: "appleinc.appledevices", display_name: "Apple 设备", desc: "检测 iPhone/iPad 连接的后台启动器（商店/MSIX 应用），不常连线可关闭", category: "updater", advice: "safe_to_disable" },
    KnownRule { needle: "edgeupdate", display_name: "Edge 自动更新", desc: "微软 Edge 浏览器后台更新检查", category: "updater", advice: "safe_to_disable" },
    KnownRule { needle: "googleupdate", display_name: "Google 自动更新", desc: "Chrome 浏览器后台更新检查", category: "updater", advice: "safe_to_disable" },
    KnownRule { needle: "apifoxappagent", display_name: "Apifox 本地代理", desc: "Apifox 网页版调试本地接口的常驻代理，用桌面端时可关闭", category: "updater", advice: "safe_to_disable" },
    KnownRule { needle: "sideloadly", display_name: "Sideloadly 后台服务", desc: "用于定时自动续签 iOS 侧载应用，不用时可关闭", category: "updater", advice: "safe_to_disable" },
    // Common user apps
    KnownRule { needle: "googlechromeautolaunch", display_name: "Google Chrome 浏览器", desc: "开机自动后台启动 Chrome，关闭后需要时再手动打开即可", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "microsoftedgeautolaunch", display_name: "Microsoft Edge 浏览器", desc: "开机自动后台预加载 Edge，关闭可减少开机内存占用", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "weixin", display_name: "微信", desc: "聊天软件，若无需开机立刻收消息可关闭", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "wechat", display_name: "微信", desc: "聊天软件，若无需开机立刻收消息可关闭", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "wxwork", display_name: "企业微信", desc: "办公沟通软件，不需开机自动登录可关闭", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "dingtalk", display_name: "钉钉", desc: "办公沟通软件，不需开机自动登录可关闭", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "feishu", display_name: "飞书", desc: "办公协作软件，可按需开启或关闭", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "steam", display_name: "Steam 游戏平台", desc: "开机静默启动会占用较多内存与网络，玩游戏时再开即可", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "epicgameslauncher", display_name: "Epic 游戏商城", desc: "开机静默启动游戏平台，玩游戏时再手动打开即可", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "heyboxdesktop", display_name: "小黑盒", desc: "游戏社区与辅助工具，可按需关闭自启", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "leigod", display_name: "雷神加速器", desc: "游戏网络加速器，玩游戏时再打开即可", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "openai.codex", display_name: "ChatGPT", desc: "OpenAI ChatGPT 桌面端 AI 助手（商店/MSIX 应用），不需开机常驻可关闭", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "chatgpt", display_name: "ChatGPT", desc: "OpenAI ChatGPT 桌面端 AI 助手，不需开机常驻可关闭", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "claude", display_name: "Claude", desc: "Anthropic Claude 桌面端 AI 助手（商店/MSIX 应用），可按需关闭自启", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "copilotapp_proxy", display_name: "Microsoft Copilot", desc: "微软 Copilot / Microsoft 365 伴侣后台组件，不用可关闭", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "microsoftofficehub", display_name: "Microsoft Copilot", desc: "微软 Copilot / Microsoft 365 伴侣后台组件，不用可关闭", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "kdeconnect", display_name: "KDE Connect", desc: "手机与电脑跨设备互联工具（商店/MSIX 应用），常用传文件/同步通知可保留", category: "app", advice: "neutral" },
    KnownRule { needle: "windowsterminal", display_name: "Windows 终端", desc: "开机自动打开 Windows Terminal，一般按需手动打开即可", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "xboxpctray", display_name: "Xbox", desc: "Xbox 游戏应用后台托盘组件，不常玩 PC Game Pass 可关闭", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "microsoft.gamingapp", display_name: "Xbox", desc: "Xbox 游戏应用后台托盘组件，不常玩 PC Game Pass 可关闭", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "doubao", display_name: "豆包", desc: "AI 桌面助手，不常用快捷键呼出可关闭自启", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "doudouai", display_name: "逗逗 AI", desc: "AI 桌宠/游戏陪伴助手，可按需关闭自启", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "qwen.work", display_name: "通义 / Qwen Work", desc: "AI 办公桌面端，可按需关闭自启", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "thunder", display_name: "迅雷", desc: "下载工具，开机后台常驻可能占带宽，下载时再开即可", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "quark_cloud_drive", display_name: "夸克网盘", desc: "网盘客户端，不需开机自动同步可关闭", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "quark", display_name: "夸克", desc: "夸克桌面端/浏览器，可按需关闭自启", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "onedrive", display_name: "Microsoft OneDrive", desc: "微软云盘同步工具，若不使用 OneDrive 可关闭", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "nutstore", display_name: "坚果云", desc: "云盘自动同步软件，若需实时同步文件建议保留", category: "app", advice: "neutral" },
    KnownRule { needle: "docker desktop", display_name: "Docker Desktop", desc: "容器开发环境，开机自启会占用大量内存与 CPU，开发时再开即可", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "gameviewer", display_name: "网易 GameViewer 远程", desc: "远程控制桌面软件；若经常远程连这台电脑，请保持开启！", category: "app", advice: "neutral" },
    KnownRule { needle: "sunlogin", display_name: "向日葵远程控制", desc: "远程控制软件；若经常远程连这台电脑，请保持开启！", category: "app", advice: "neutral" },
    KnownRule { needle: "everything", display_name: "Everything 文件搜索", desc: "极速本地文件搜索工具，内存占用极小，常用可保留", category: "app", advice: "neutral" },
    KnownRule { needle: "pixpin", display_name: "PixPin 截图贴图", desc: "快捷键截图与 OCR 工具，常用截图可保留", category: "app", advice: "neutral" },
    KnownRule { needle: "v2rayn", display_name: "v2rayN 网络代理", desc: "代理客户端，需要开机自动连代理可保留", category: "app", advice: "neutral" },
    KnownRule { needle: "clash", display_name: "Clash 网络代理", desc: "代理客户端，可按需保留", category: "app", advice: "neutral" },
    KnownRule { needle: "shadowbot", display_name: "影刀 RPA", desc: "自动化流程工具，不需开机跑自动化可关闭", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "yinlibizhi", display_name: "引力壁纸", desc: "动态桌面壁纸软件，关闭后不再开机启动动态壁纸", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "dashkitty", display_name: "DashKitty 性能监控", desc: "桌面 CPU / AI 状态监控工具，可按需关闭", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "shandianshuo", display_name: "闪电说", desc: "语音输入/效率工具，常用可保留", category: "app", advice: "neutral" },
    KnownRule { needle: "闪电说", display_name: "闪电说", desc: "语音输入/效率工具，常用可保留", category: "app", advice: "neutral" },
    KnownRule { needle: "clawdbot", display_name: "Clawdbot 网关", desc: "本地 AI 机器人后台网关脚本，不需常驻可关闭", category: "app", advice: "neutral" },
    KnownRule { needle: "qq.exe", display_name: "QQ", desc: "聊天软件，可按需开启或关闭", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "telegram", display_name: "Telegram", desc: "聊天软件，可按需开启或关闭", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "discord", display_name: "Discord", desc: "语音与社区软件，可按需关闭自启", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "spotify", display_name: "Spotify 音乐", desc: "音乐播放器，听歌时再打开即可", category: "app", advice: "safe_to_disable" },
    KnownRule { needle: "cloudmusic", display_name: "网易云音乐", desc: "音乐播放器，听歌时再打开即可", category: "app", advice: "safe_to_disable" },
];

pub fn advice_label(advice: &str) -> &'static str {
    match advice {
        "recommend_keep" => "建议保留",
        "recommend_disable" => "建议关闭",
        "safe_to_disable" => "可按需关闭",
        _ => "按需保留",
    }
}

/// Cleans ugly Windows suffixes such as `_2F6DDDA540B52596...`, `{GUID}`, `-S-1-5-21-...`, `Autorun for xxx`.
pub fn clean_raw_name(raw: &str) -> String {
    let mut s = raw.trim().to_string();

    // Strip `{XXXXXXXX-...}` GUID blocks.
    while let Some(start) = s.find('{') {
        if let Some(rel_end) = s[start..].find('}') {
            s.replace_range(start..=start + rel_end, "");
        } else {
            break;
        }
    }

    // Strip `-S-1-5-21-...` Windows SID suffixes.
    if let Some(pos) = s.find("-S-1-5-") {
        s.truncate(pos);
    }

    // Strip `electron.app.` / `com.` prefixes gently when trailing part is meaningful.
    if let Some(rest) = s.strip_prefix("electron.app.") {
        if !rest.is_empty() {
            s = rest.to_string();
        }
    }

    // Strip trailing `_<16+ hex chars>` auto-generated hashes (Chrome/Edge/v2rayN).
    if let Some(idx) = s.rfind('_') {
        let suffix = &s[idx + 1..];
        if suffix.len() >= 12 && suffix.bytes().all(|b| b.is_ascii_hexdigit()) {
            s.truncate(idx);
        }
    }

    for suffix in ["AutoLaunch", "AutoRun", " Startup Task", " Startup"] {
        if let Some(stripped) = s.strip_suffix(suffix) {
            if !stripped.trim().is_empty() {
                s = stripped.trim().to_string();
            }
        }
    }

    let cleaned = s.trim_matches(|c: char| c.is_whitespace() || c == '_' || c == '-').to_string();
    if cleaned.is_empty() {
        raw.trim().to_string()
    } else {
        cleaned
    }
}

fn is_generic_version_text(s: &str) -> bool {
    let l = s.trim().to_lowercase();
    l.is_empty()
        || l.len() > 48
        || matches!(
            l.as_str(),
            "launcher"
                | "updater"
                | "application"
                | "helper"
                | "daemon"
                | "agent"
                | "client"
                | "microsoft® windows® operating system"
                | "operating system"
                | "windows"
                | "electron"
        )
}

pub fn enrich_startup_item(
    raw_name: &str,
    location: &str,
    command: &str,
    target_path: Option<&str>,
    target_exists: bool,
    is_system_task: bool,
    existing_author: Option<&str>,
) -> FriendlyMeta {
    enrich_startup_item_with_name(
        raw_name,
        location,
        command,
        target_path,
        target_exists,
        is_system_task,
        existing_author,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn enrich_startup_item_with_name(
    raw_name: &str,
    location: &str,
    command: &str,
    target_path: Option<&str>,
    target_exists: bool,
    is_system_task: bool,
    existing_author: Option<&str>,
    preferred_name: Option<&str>,
) -> FriendlyMeta {
    let exe_info = target_path
        .filter(|_| target_exists)
        .map(read_exe_version_info)
        .unwrap_or_default();

    let publisher = existing_author
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| exe_info.company_name.clone());

    let preferred_clean = preferred_name
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.to_ascii_lowercase().starts_with("ms-resource:"));

    let hay = format!(
        "{} {} {} {}",
        raw_name.to_lowercase(),
        location.to_lowercase(),
        target_path.unwrap_or(command).to_lowercase(),
        preferred_clean.unwrap_or("").to_lowercase()
    );

    if is_system_task {
        let desc = exe_info
            .file_description
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| "Windows 系统内置启动任务，如无特殊需求请勿关闭".into());
        return FriendlyMeta {
            display_name: clean_raw_name(raw_name),
            friendly_desc: desc,
            category: "system".into(),
            advice: "recommend_keep".into(),
            advice_label: advice_label("recommend_keep").into(),
            publisher,
        };
    }

    // Match curated known rules (more specific rules come first in KNOWN_RULES).
    for rule in KNOWN_RULES {
        if hay.contains(rule.needle) {
            let (advice, desc) = if !target_exists {
                (
                    "recommend_disable",
                    "原程序文件已不存在，可能是卸载残留，建议关闭或删除".to_string(),
                )
            } else {
                (rule.advice, rule.desc.to_string())
            };
            return FriendlyMeta {
                display_name: rule.display_name.to_string(),
                friendly_desc: desc,
                category: rule.category.to_string(),
                advice: advice.to_string(),
                advice_label: advice_label(advice).to_string(),
                publisher,
            };
        }
    }

    // Generic heuristic fallback using preferred localized name (e.g. MSIX manifest), PE version info, or cleaned key name.
    let display_name = if let Some(pref) = preferred_clean.filter(|p| !is_generic_version_text(p)) {
        pref.to_string()
    } else if let Some(ref prod) = exe_info.product_name {
        if !is_generic_version_text(prod) {
            prod.clone()
        } else {
            fallback_name(raw_name, target_path, location)
        }
    } else if let Some(ref desc) = exe_info.file_description {
        if !is_generic_version_text(desc) {
            desc.clone()
        } else {
            fallback_name(raw_name, target_path, location)
        }
    } else {
        fallback_name(raw_name, target_path, location)
    };

    let lower_all = format!("{hay} {}", display_name.to_lowercase());
    let category = if lower_all.contains(r"\windows\system32") || lower_all.contains(r"\driverstore\") {
        if lower_all.contains("driverstore") || lower_all.contains("audio") || lower_all.contains("realtek") {
            "hardware"
        } else {
            "system"
        }
    } else if lower_all.contains("update")
        || lower_all.contains("updater")
        || lower_all.contains("helper")
        || lower_all.contains("daemon")
        || lower_all.contains("detect")
    {
        "updater"
    } else if lower_all.contains(r"\asus\")
        || lower_all.contains("logitech")
        || lower_all.contains("razer")
        || lower_all.contains("corsair")
        || lower_all.contains("armoury")
    {
        "hardware"
    } else {
        "app"
    };

    let (advice, friendly_desc) = if !target_exists {
        (
            "recommend_disable",
            "找不到对应程序文件，可能是已卸载软件的残留项，建议关闭".to_string(),
        )
    } else if category == "system" {
        (
            "recommend_keep",
            exe_info
                .file_description
                .unwrap_or_else(|| "系统相关启动组件，一般建议保留".into()),
        )
    } else if category == "updater" {
        (
            "recommend_disable",
            exe_info
                .file_description
                .map(|d| format!("{d}（后台更新/辅助组件，关闭一般不影响使用）"))
                .unwrap_or_else(|| "后台更新或辅助检测程序，关闭通常不影响手动打开软件".into()),
        )
    } else if category == "hardware" {
        (
            "neutral",
            exe_info
                .file_description
                .map(|d| format!("{d}（硬件/驱动配套程序）"))
                .unwrap_or_else(|| "主板或外设硬件配套程序，按需保留".into()),
        )
    } else {
        let base = exe_info
            .file_description
            .filter(|d| !d.eq_ignore_ascii_case(&display_name))
            .or_else(|| publisher.as_ref().map(|c| format!("来自 {c}")));
        (
            "safe_to_disable",
            match base {
                Some(b) => format!("{b} · 关闭后不影响手动打开"),
                None => "第三方应用程序开机自启，关闭后仍可手动打开".into(),
            },
        )
    };

    FriendlyMeta {
        display_name,
        friendly_desc,
        category: category.into(),
        advice: advice.into(),
        advice_label: advice_label(advice).into(),
        publisher,
    }
}

fn fallback_name(raw_name: &str, target_path: Option<&str>, location: &str) -> String {
    let cleaned = clean_raw_name(raw_name);
    // e.g. task `\PixPin\Autorun for a1` -> use folder `PixPin` or exe stem.
    if cleaned.to_lowercase().starts_with("autorun") {
        if let Some(tp) = target_path {
            if let Some(stem) = Path::new(tp).file_stem().and_then(|s| s.to_str()) {
                if !stem.trim().is_empty() {
                    return stem.trim().to_string();
                }
            }
        }
        let trimmed_loc = location.trim_matches('\\');
        if !trimmed_loc.is_empty() && !trimmed_loc.contains('\\') {
            return trimmed_loc.to_string();
        }
    }
    cleaned
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_raw_name_strips_hashes_guids_and_sids() {
        assert_eq!(
            clean_raw_name("GoogleChromeAutoLaunch_2F6DDDA540B52596B9BDAA5B94ADA151"),
            "GoogleChrome"
        );
        assert_eq!(
            clean_raw_name("OneDrive Startup Task-S-1-5-21-1694838721-4272810015-1001"),
            "OneDrive"
        );
        assert_eq!(
            clean_raw_name("QuarkUpdater{CBA3FD15-58C6-46C1-B665-ADD921C529C7}"),
            "QuarkUpdater"
        );
        assert_eq!(clean_raw_name("electron.app.leigod"), "leigod");
    }

    #[test]
    fn enrich_identifies_chrome_ctfmon_and_updaters() {
        let chrome = enrich_startup_item(
            "GoogleChromeAutoLaunch_2F6DDDA540B52596B9BDAA5B94ADA151",
            "HKCU\\...\\Run",
            "",
            None,
            true,
            false,
            None,
        );
        assert_eq!(chrome.display_name, "Google Chrome 浏览器");
        assert_eq!(chrome.category, "app");
        assert_eq!(chrome.advice, "safe_to_disable");

        let ctf = enrich_startup_item("ctfmon", "HKCU\\...\\Run", "", None, true, false, None);
        assert_eq!(ctf.category, "system");
        assert_eq!(ctf.advice, "recommend_keep");

        let upd = enrich_startup_item(
            "QuarkUpdaterTaskUser1.0.0.23",
            "HKCU\\...\\Run",
            "",
            None,
            true,
            false,
            None,
        );
        assert_eq!(upd.category, "updater");
        assert_eq!(upd.advice, "recommend_disable");

        let gpt = enrich_startup_item_with_name(
            "OpenAI.Codex (App)",
            "UWP\\OpenAI.Codex",
            r"C:\Program Files\WindowsApps\OpenAI.Codex_26.1201.5006.0_x64__2p2nqsd0c76g0\app\ChatGPT.exe",
            None,
            true,
            false,
            Some("OpenAI"),
            Some("ChatGPT"),
        );
        assert_eq!(gpt.display_name, "ChatGPT");
        assert_eq!(gpt.category, "app");
        assert_eq!(gpt.advice, "safe_to_disable");
        assert_eq!(gpt.publisher.as_deref(), Some("OpenAI"));

        let custom_msix = enrich_startup_item_with_name(
            "12345.ExampleStoreApp (AutoStart)",
            "UWP\\12345.ExampleStoreApp",
            "12345.ExampleStoreApp_abc123",
            None,
            true,
            false,
            Some("Example Studio"),
            Some("示例商店应用"),
        );
        assert_eq!(custom_msix.display_name, "示例商店应用");
        assert_eq!(custom_msix.category, "app");
    }
}
