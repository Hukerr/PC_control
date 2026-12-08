use std::path::{Path, PathBuf};
use std::time::Instant;

use chrono::{DateTime, Local};
use serde_json::{json, Value};

use crate::core::actions::{ActionHandler, ExecutionContext};
use crate::core::error::{AppError, AppResult};
use crate::core::types::{
    ActionPreview, ActionSpec, CrashEventEntry, CrashLogSnapshot, ElevatedCommand,
    MinidumpFileInfo, RiskLevel, SystemRepairResult,
};
use crate::core::win_util;

// ==================== System Health & One-Click Repair ====================

struct RepairMeta {
    op: &'static str,
    label: &'static str,
    needs_elevation: bool,
    risk: RiskLevel,
    preview: &'static str,
}

const REPAIR_OPS: &[RepairMeta] = &[
    RepairMeta {
        op: "dism_check",
        label: "DISM 快速体检 (CheckHealth)",
        needs_elevation: true,
        risk: RiskLevel::Safe,
        preview: "只读检查 Windows 系统映像是否被标记为损坏（耗时通常 2–5 秒）",
    },
    RepairMeta {
        op: "dism_scan",
        label: "DISM 深度扫描 (ScanHealth)",
        needs_elevation: true,
        risk: RiskLevel::Safe,
        preview: "全面扫描系统组件存储完整性（只读，可能需要 1–5 分钟）",
    },
    RepairMeta {
        op: "dism_restore",
        label: "DISM 修复系统映像 (RestoreHealth)",
        needs_elevation: true,
        risk: RiskLevel::Elevated,
        preview: "联网从 Windows Update 拉取完好组件修复损坏的系统映像（可能需要 2–10 分钟）",
    },
    RepairMeta {
        op: "sfc_scan",
        label: "SFC 系统文件校验修复 (sfc /scannow)",
        needs_elevation: true,
        risk: RiskLevel::Elevated,
        preview: "扫描并自动替换被破坏或篡改的受保护 Windows 系统文件（可能需要 2–8 分钟）",
    },
    RepairMeta {
        op: "winsxs_analyze",
        label: "WinSxS 组件存储空间分析",
        needs_elevation: true,
        risk: RiskLevel::Safe,
        preview: "只读分析 Windows\\WinSxS 实际占用与是否建议清理旧更新备份",
    },
    RepairMeta {
        op: "winsxs_cleanup",
        label: "WinSxS 旧更新组件清理",
        needs_elevation: true,
        risk: RiskLevel::Elevated,
        preview: "执行 DISM /StartComponentCleanup 清理已被取代的旧版系统更新组件（通常释放 1–5 GB）",
    },
    RepairMeta {
        op: "icon_cache_rebuild",
        label: "重建图标与缩略图缓存",
        needs_elevation: false,
        risk: RiskLevel::Safe,
        preview: "临时重启资源管理器，清空损坏的桌面图标与缩略图缓存数据库（解决图标变白纸）",
    },
    RepairMeta {
        op: "wu_reset",
        label: "重置 Windows 更新组件缓存",
        needs_elevation: true,
        risk: RiskLevel::High,
        preview: "停止更新服务、清理 SoftwareDistribution\\Download 与 catroot2 缓存并重新启动服务（修复更新卡死/报错）",
    },
];

fn find_repair_meta(op: &str) -> AppResult<&'static RepairMeta> {
    REPAIR_OPS
        .iter()
        .find(|m| m.op == op)
        .ok_or_else(|| AppError::InvalidInput(format!("不支持的系统修复项: {op}")))
}

fn truncate_output(raw: &str, max_chars: usize) -> String {
    let cleaned: String = raw
        .replace('\0', "")
        .lines()
        .map(str::trim_end)
        .filter(|l| {
            // Collapse noisy DISM progress bars `[====   20.0%   ]` keeping only final lines.
            let t = l.trim();
            !(t.starts_with('[') && t.ends_with(']') && t.contains('%') && !t.contains("100.0%"))
        })
        .collect::<Vec<_>>()
        .join("\n");
    if cleaned.chars().count() <= max_chars {
        cleaned
    } else {
        let mut s: String = cleaned.chars().rev().take(max_chars).collect();
        s = s.chars().rev().collect();
        format!("…（已截断较早输出）\n{s}")
    }
}

/// `sfc.exe` writes UTF-16LE when stdout is piped on Windows (often CJK-heavy where high bytes are non-zero).
fn decode_sfc_bytes(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    let has_bom = bytes.starts_with(&[0xFF, 0xFE]);
    let looks_utf16le = has_bom
        || (bytes.len() >= 2
            && bytes.len() % 2 == 0
            && bytes.iter().skip(1).step_by(2).any(|&b| b == 0));
    if looks_utf16le && bytes.len() >= 2 {
        let start = if has_bom { 2 } else { 0 };
        let units: Vec<u16> = bytes[start..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&units).replace('\0', "");
    }
    String::from_utf8_lossy(bytes).into_owned()
}

fn run_sfc_scannow() -> AppResult<(i32, String)> {
    let mut cmd = std::process::Command::new("sfc.exe");
    cmd.arg("/scannow");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd
        .output()
        .map_err(|e| AppError::System(format!("启动 sfc.exe 失败: {e}")))?;
    let code = out.status.code().unwrap_or(-1);
    let mut text = decode_sfc_bytes(&out.stdout);
    let err = decode_sfc_bytes(&out.stderr);
    if !err.trim().is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(err.trim());
    }
    Ok((code, text))
}

fn clear_dir_best_effort(dir: &Path) -> (u64, u64) {
    let mut removed = 0u64;
    let mut skipped = 0u64;
    let Ok(rd) = std::fs::read_dir(dir) else {
        return (0, 0);
    };
    for ent in rd.flatten() {
        let p = ent.path();
        let Ok(meta) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if (meta.file_attributes() & 0x0400) != 0 {
                continue;
            }
        }
        if meta.is_dir() {
            let (r, s) = clear_dir_best_effort(&p);
            removed += r;
            skipped += s;
            let _ = std::fs::remove_dir(&p);
        } else if std::fs::remove_file(&p).is_ok() {
            removed += 1;
        } else {
            skipped += 1;
        }
    }
    (removed, skipped)
}

pub fn rebuild_icon_cache_local() -> AppResult<SystemRepairResult> {
    let started = Instant::now();
    let local = std::env::var("LOCALAPPDATA")
        .map_err(|_| AppError::System("无法读取 LOCALAPPDATA 环境变量".into()))?;
    let local_path = PathBuf::from(&local);
    let explorer_dir = local_path.join(r"Microsoft\Windows\Explorer");

    let _ = win_util::run_hidden_oem("taskkill.exe", &["/F", "/IM", "explorer.exe"]);
    std::thread::sleep(std::time::Duration::from_millis(600));

    let mut deleted = 0u64;
    let mut skipped = 0u64;

    let legacy = local_path.join("IconCache.db");
    if legacy.exists() {
        if std::fs::remove_file(&legacy).is_ok() {
            deleted += 1;
        } else {
            skipped += 1;
        }
    }

    if let Ok(rd) = std::fs::read_dir(&explorer_dir) {
        for ent in rd.flatten() {
            let name = ent.file_name().to_string_lossy().to_ascii_lowercase();
            if (name.starts_with("iconcache") || name.starts_with("thumbcache"))
                && name.ends_with(".db")
            {
                if std::fs::remove_file(ent.path()).is_ok() {
                    deleted += 1;
                } else {
                    skipped += 1;
                }
            }
        }
    }

    // Relaunch explorer.exe cleanly (never leave user without desktop shell).
    let _ = std::process::Command::new("explorer.exe").spawn();
    let elapsed = started.elapsed().as_secs();
    let summary = format!(
        "已重启桌面并清理 {deleted} 个图标/缩略图缓存文件{}",
        if skipped > 0 {
            format!("（跳过 {skipped} 个占用文件，桌面会自动重建图标）")
        } else {
            "（桌面正在自动重建图标）".into()
        }
    );
    Ok(SystemRepairResult {
        op: "icon_cache_rebuild".into(),
        label: "重建图标与缩略图缓存".into(),
        exit_code: 0,
        elapsed_secs: elapsed,
        summary: summary.clone(),
        output: format!(
            "清理目录: {}\n已删除缓存库: {deleted}\n已跳过占用文件: {skipped}\n已重新拉起 explorer.exe",
            explorer_dir.display()
        ),
        reboot_recommended: false,
    })
}

fn summarize_repair_output(op: &str, code: i32, output: &str) -> (String, bool) {
    let lower = output.to_ascii_lowercase();
    let reboot = code == 3010
        || output.contains("重新启动")
        || lower.contains("restart")
        || lower.contains("reboot");
    let summary = match op {
        "dism_check" => {
            if output.contains("未检测到组件存储损坏") || lower.contains("no component store corruption") {
                "系统映像健康，未检测到组件存储损坏。".into()
            } else if output.contains("可修复") || lower.contains("repairable") {
                "检测到组件存储可修复问题，建议继续执行「DISM 修复系统映像」。".into()
            } else if code == 0 {
                "DISM 快速体检已完成，请展开查看详情。".into()
            } else {
                format!("DISM 快速体检返回码 {code}，请查看输出详情。")
            }
        }
        "dism_scan" => {
            if output.contains("未检测到组件存储损坏") || lower.contains("no component store corruption") {
                "深度扫描完成：系统映像完好无损。".into()
            } else if output.contains("可修复") || lower.contains("repairable") {
                "深度扫描发现损坏（可修复），建议执行「DISM 修复系统映像」。".into()
            } else if code == 0 {
                "DISM 深度扫描已完成。".into()
            } else {
                format!("DISM 深度扫描返回码 {code}。")
            }
        }
        "dism_restore" => {
            if code == 0 || code == 3010 {
                "DISM 映像修复已完成，建议顺手再跑一次 SFC 校验或重启电脑。".into()
            } else {
                format!("DISM 修复返回码 {code}（可能是网络访问 Windows Update 受阻，请展开详情）。")
            }
        }
        "sfc_scan" => {
            if output.contains("未找到任何完整性冲突") || lower.contains("did not find any integrity violations") {
                "SFC 校验完成：所有系统文件完整，未发现损坏。".into()
            } else if output.contains("成功修复") || lower.contains("successfully repaired") {
                "SFC 已发现损坏的系统文件并成功修复，建议重启电脑生效。".into()
            } else if output.contains("无法修复") || lower.contains("unable to fix") {
                "SFC 发现部分文件无法直接修复，建议先执行「DISM 修复系统映像」再重试 SFC。".into()
            } else {
                format!("SFC 扫描结束（返回码 {code}），请查看详细输出。")
            }
        }
        "winsxs_analyze" => {
            if output.contains("组件存储清理建议: 是")
                || output.contains("组件存储清理建议 : 是")
                || lower.contains("cleanup recommended : yes")
            {
                "分析完成：系统建议清理 WinSxS 旧更新组件以回收空间。".into()
            } else if output.contains("组件存储清理建议: 否")
                || output.contains("组件存储清理建议 : 否")
                || lower.contains("cleanup recommended : no")
            {
                "分析完成：当前 WinSxS 组件存储较干净，暂无需清理。".into()
            } else {
                "WinSxS 分析已完成，请展开查看实际占用与可回收包数量。".into()
            }
        }
        "winsxs_cleanup" => {
            if code == 0 || code == 3010 {
                "WinSxS 旧更新组件清理已完成。".into()
            } else {
                format!("WinSxS 清理返回码 {code}，请查看输出详情。")
            }
        }
        _ => format!("操作完成（返回码 {code}）。"),
    };
    (summary, reboot)
}

/// Server-side validated elevated execution entry for `ElevatedCommand::SystemRepairOp`.
pub fn system_repair_direct(op: &str) -> AppResult<Value> {
    let meta = find_repair_meta(op)?;
    let started = Instant::now();

    let res = match op {
        "dism_check" => {
            let out = win_util::run_hidden_oem(
                "dism.exe",
                &["/Online", "/Cleanup-Image", "/CheckHealth"],
            )?;
            let text = truncate_output(&format!("{}\n{}", out.stdout, out.stderr), 6000);
            let (summary, reboot) = summarize_repair_output(op, out.code, &text);
            SystemRepairResult {
                op: op.into(),
                label: meta.label.into(),
                exit_code: out.code,
                elapsed_secs: started.elapsed().as_secs(),
                summary,
                output: text,
                reboot_recommended: reboot,
            }
        }
        "dism_scan" => {
            let out = win_util::run_hidden_oem(
                "dism.exe",
                &["/Online", "/Cleanup-Image", "/ScanHealth"],
            )?;
            let text = truncate_output(&format!("{}\n{}", out.stdout, out.stderr), 6000);
            let (summary, reboot) = summarize_repair_output(op, out.code, &text);
            SystemRepairResult {
                op: op.into(),
                label: meta.label.into(),
                exit_code: out.code,
                elapsed_secs: started.elapsed().as_secs(),
                summary,
                output: text,
                reboot_recommended: reboot,
            }
        }
        "dism_restore" => {
            let out = win_util::run_hidden_oem(
                "dism.exe",
                &["/Online", "/Cleanup-Image", "/RestoreHealth"],
            )?;
            let text = truncate_output(&format!("{}\n{}", out.stdout, out.stderr), 8000);
            let (summary, reboot) = summarize_repair_output(op, out.code, &text);
            SystemRepairResult {
                op: op.into(),
                label: meta.label.into(),
                exit_code: out.code,
                elapsed_secs: started.elapsed().as_secs(),
                summary,
                output: text,
                reboot_recommended: reboot,
            }
        }
        "sfc_scan" => {
            let (code, raw) = run_sfc_scannow()?;
            let text = truncate_output(&raw, 8000);
            let (summary, reboot) = summarize_repair_output(op, code, &text);
            let rec = reboot || text.contains("成功修复");
            SystemRepairResult {
                op: op.into(),
                label: meta.label.into(),
                exit_code: code,
                elapsed_secs: started.elapsed().as_secs(),
                summary,
                output: text,
                reboot_recommended: rec,
            }
        }
        "winsxs_analyze" => {
            let out = win_util::run_hidden_oem(
                "dism.exe",
                &["/Online", "/Cleanup-Image", "/AnalyzeComponentStore"],
            )?;
            let text = truncate_output(&format!("{}\n{}", out.stdout, out.stderr), 6000);
            let (summary, reboot) = summarize_repair_output(op, out.code, &text);
            SystemRepairResult {
                op: op.into(),
                label: meta.label.into(),
                exit_code: out.code,
                elapsed_secs: started.elapsed().as_secs(),
                summary,
                output: text,
                reboot_recommended: reboot,
            }
        }
        "winsxs_cleanup" => {
            let out = win_util::run_hidden_oem(
                "dism.exe",
                &["/Online", "/Cleanup-Image", "/StartComponentCleanup"],
            )?;
            let text = truncate_output(&format!("{}\n{}", out.stdout, out.stderr), 6000);
            let (summary, reboot) = summarize_repair_output(op, out.code, &text);
            SystemRepairResult {
                op: op.into(),
                label: meta.label.into(),
                exit_code: out.code,
                elapsed_secs: started.elapsed().as_secs(),
                summary,
                output: text,
                reboot_recommended: reboot,
            }
        }
        "wu_reset" => {
            let mut logs = Vec::new();
            for svc in ["wuauserv", "bits", "cryptsvc"] {
                let r = win_util::run_hidden_oem("net.exe", &["stop", svc]);
                logs.push(format!(
                    "stop {svc}: {}",
                    r.map(|o| format!("code {}", o.code)).unwrap_or_else(|e| e.to_string())
                ));
            }
            let sysroot = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
            let sd_dl = PathBuf::from(&sysroot).join(r"SoftwareDistribution\Download");
            let cat2 = PathBuf::from(&sysroot).join(r"System32\catroot2");
            let (r1, s1) = clear_dir_best_effort(&sd_dl);
            let (r2, s2) = clear_dir_best_effort(&cat2);
            logs.push(format!("清理 SoftwareDistribution\\Download: 删除 {r1}，跳过 {s1}"));
            logs.push(format!("清理 System32\\catroot2: 删除 {r2}，跳过 {s2}"));
            for svc in ["cryptsvc", "bits", "wuauserv"] {
                let r = win_util::run_hidden_oem("net.exe", &["start", svc]);
                logs.push(format!(
                    "start {svc}: {}",
                    r.map(|o| format!("code {}", o.code)).unwrap_or_else(|e| e.to_string())
                ));
            }
            let summary = format!(
                "已重置 Windows 更新缓存（共清理 {} 个文件）并重启更新服务，建议重启后重新检查更新。",
                r1 + r2
            );
            SystemRepairResult {
                op: op.into(),
                label: meta.label.into(),
                exit_code: 0,
                elapsed_secs: started.elapsed().as_secs(),
                summary,
                output: logs.join("\n"),
                reboot_recommended: true,
            }
        }
        "icon_cache_rebuild" => rebuild_icon_cache_local()?,
        _ => return Err(AppError::InvalidInput(format!("不支持的修复项: {op}"))),
    };

    Ok(serde_json::to_value(res)?)
}

pub struct SystemRepairAction;

impl ActionHandler for SystemRepairAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "system.repair.run".into(),
            module: "system".into(),
            title: "执行系统健康检测与修复".into(),
            description: "运行 DISM、SFC 系统文件校验、WinSxS 清理、图标缓存重建或 Windows 更新组件重置".into(),
            risk: RiskLevel::Elevated,
            requires_elevation: false,
            reversible: false,
        }
    }

    fn read_state(&self, _ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        Ok(json!({}))
    }

    fn preview(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let op = input["op"]
            .as_str()
            .ok_or_else(|| AppError::InvalidInput("缺少修复项 op".into()))?;
        let meta = find_repair_meta(op)?;
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: meta.label.into(),
            summary: meta.preview.into(),
            requires_elevation: meta.needs_elevation,
            risk: meta.risk,
            before: json!({ "op": op }),
            after: json!({ "executed": true }),
            changed: true,
        })
    }

    fn apply(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let op = input["op"]
            .as_str()
            .ok_or_else(|| AppError::InvalidInput("缺少修复项 op".into()))?;
        let meta = find_repair_meta(op)?;
        let (val, used_elev) = if meta.needs_elevation {
            (
                ctx.elevated
                    .execute(ElevatedCommand::SystemRepairOp { op: op.into() })?,
                true,
            )
        } else {
            (serde_json::to_value(rebuild_icon_cache_local()?)?, false)
        };
        let summary = val["summary"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| format!("已完成「{}」", meta.label));
        Ok((summary, val, used_elev))
    }
}

// ==================== BSOD & System Crash Log Reader (Read-Only) ====================

pub fn lookup_bsod_stop_code(code: &str) -> (&'static str, &'static str) {
    let norm = normalize_hex_code(code);
    match norm.as_str() {
        "0x0000000A" => (
            "IRQL_NOT_LESS_OR_EQUAL",
            "驱动或内核程序访问了非法内存地址。优先排查最近更新的显卡/网卡/声卡驱动，或内存 XMP 超频是否稳定。",
        ),
        "0x0000001A" => (
            "MEMORY_MANAGEMENT",
            "内存管理严重错误。常见原因：内存条 XMP/手动超频不稳、金手指接触不良或硬盘坏道，建议跑一次 Windows 内存诊断。",
        ),
        "0x0000001E" => (
            "KMODE_EXCEPTION_NOT_HANDLED",
            "内核模式未处理异常，多由第三方驱动或安全软件/反作弊驱动冲突引起。",
        ),
        "0x0000003B" => (
            "SYSTEM_SERVICE_EXCEPTION",
            "系统服务异常，常见于显卡驱动、录屏/虚拟屏驱动或游戏反作弊程序冲突，建议更新或回退显卡驱动。",
        ),
        "0x00000050" => (
            "PAGE_FAULT_IN_NONPAGED_AREA",
            "请求的内存页不存在。常见于内存不稳定、驱动缺陷、杀毒软件冲突或 NTFS 分区错误。",
        ),
        "0x0000007A" => (
            "KERNEL_DATA_INPAGE_ERROR",
            "无法从硬盘页面文件读回内核数据，重点检查 SSD 健康度（SMART）与主板插槽。",
        ),
        "0x0000007E" => (
            "SYSTEM_THREAD_EXCEPTION_NOT_HANDLED",
            "系统线程异常，通常与显卡/音频/芯片组驱动或 BIOS 兼容性有关。",
        ),
        "0x0000009F" => (
            "DRIVER_POWER_STATE_FAILURE",
            "驱动电源状态切换超时（常在睡眠/唤醒/关机时触发）。优先排查网卡、USB 设备或显卡驱动的省电设置。",
        ),
        "0x000000D1" => (
            "DRIVER_IRQL_NOT_LESS_OR_EQUAL",
            "明确指向某个驱动在高优先级访问了错误内存，常见于网卡、Wi-Fi、VPN 或虚拟声卡驱动。",
        ),
        "0x000000EF" => (
            "CRITICAL_PROCESS_DIED",
            "Windows 核心关键进程意外终止。建议先运行 SFC / DISM 修复系统文件，并排查 SSD 是否掉盘。",
        ),
        "0x00000101" => (
            "CLOCK_WATCHDOG_TIMEOUT",
            "CPU 某个核心未按时响应中断。多见于 CPU 降压/超频不稳、BIOS 版本过旧或供电不足。",
        ),
        "0x00000109" => (
            "CRITICAL_STRUCTURE_CORRUPTION",
            "内核关键数据结构被破坏，常见于过时驱动、内存错误或反作弊/调试驱动冲突。",
        ),
        "0x00000116" => (
            "VIDEO_TDR_FAILURE",
            "显卡驱动无响应且重置失败。建议用 DDU 干净重装显卡驱动、检查显卡供电线与温度，或关闭超频。",
        ),
        "0x00000119" => (
            "VIDEO_SCHEDULER_INTERNAL_ERROR",
            "显卡调度器内部错误，优先排查显卡驱动、DirectX 或显存稳定性。",
        ),
        "0x00000124" => (
            "WHEA_UNCORRECTABLE_ERROR",
            "严重硬件错误（CPU/缓存/PCIe/主板供电）。若开启了 CPU 降压或超频请先恢复 BIOS 默认值，并检查散热。",
        ),
        "0x00000133" => (
            "DPC_WATCHDOG_TIMEOUT",
            "驱动响应卡死超时（常见于 NVMe 固件、Wi-Fi/蓝牙驱动、显卡驱动或 USB 外设）。",
        ),
        "0x00000139" => (
            "KERNEL_SECURITY_CHECK_FAILURE",
            "内核安全检查失败（数据结构损坏），排查近期新装驱动、杀软及内存稳定性。",
        ),
        "0x00000154" => (
            "UNEXPECTED_STORE_EXCEPTION",
            "系统存储/压缩内存异常，重点检查 NVMe SSD 温度、健康度及内存状态，并运行 SFC 检测。",
        ),
        "0x000001D3" => (
            "PDC_WATCHDOG_TIMEOUT",
            "电源设备协调器超时，常与休眠/唤醒或主板芯片组驱动有关。",
        ),
        _ => (
            "未知蓝屏代码",
            "可记录该十六进制停机码与时间点，配合最近安装的软件/驱动或 WinDbg 分析 Minidump 文件定位根因。",
        ),
    }
}

pub fn normalize_hex_code(raw: &str) -> String {
    let trimmed = raw.trim().trim_start_matches("0x").trim_start_matches("0X");
    if let Ok(v) = u32::from_str_radix(trimmed, 16) {
        format!("0x{v:08X}")
    } else {
        raw.trim().to_ascii_uppercase()
    }
}

pub fn extract_first_hex_code(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i + 2 < bytes.len() {
        if bytes[i] == b'0' && (bytes[i + 1] == b'x' || bytes[i + 1] == b'X') {
            let start = i + 2;
            let mut end = start;
            while end < bytes.len() && bytes[end].is_ascii_hexdigit() && end - start < 16 {
                end += 1;
            }
            if end > start {
                let hex = &text[start..end];
                if let Ok(v) = u32::from_str_radix(hex, 16) {
                    if v != 0 {
                        return Some(format!("0x{v:08X}"));
                    }
                }
            }
            i = end;
        } else {
            i += 1;
        }
    }
    None
}

pub fn extract_suspected_module(text: &str) -> Option<String> {
    for raw_tok in text.split(|c: char| {
        c.is_whitespace() || matches!(c, ',' | ';' | ':' | '(' | ')' | '[' | ']' | '"' | '\'' | '，' | '。' | '：')
    }) {
        let tok = raw_tok.trim();
        let file = tok.rsplit(['\\', '/']).next().unwrap_or(tok);
        let lower = file.to_ascii_lowercase();
        if (lower.ends_with(".sys") || lower.ends_with(".exe") || lower.ends_with(".dll"))
            && file.len() >= 5
            && file.len() <= 80
            && !matches!(lower.as_str(), "memory.dmp" | "ntdll.dll" | "kernelbase.dll")
        {
            return Some(file.to_string());
        }
    }
    None
}

fn scan_dump_files(sysroot: &str) -> (String, Vec<MinidumpFileInfo>) {
    let minidump_dir = PathBuf::from(sysroot).join("Minidump");
    let mut dumps = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&minidump_dir) {
        for ent in rd.flatten() {
            let p = ent.path();
            let name = ent.file_name().to_string_lossy().into_owned();
            if !name.to_ascii_lowercase().ends_with(".dmp") {
                continue;
            }
            if let Ok(meta) = ent.metadata() {
                let modified_at = meta
                    .modified()
                    .ok()
                    .map(|t| {
                        let dt: DateTime<Local> = t.into();
                        dt.format("%Y-%m-%d %H:%M:%S").to_string()
                    })
                    .unwrap_or_default();
                dumps.push(MinidumpFileInfo {
                    file_name: name,
                    path: p.to_string_lossy().into_owned(),
                    size_bytes: meta.len(),
                    modified_at,
                    kind: "Minidump 小型转储".into(),
                });
            }
        }
    }
    let full_dmp = PathBuf::from(sysroot).join("MEMORY.DMP");
    let full_str = full_dmp.to_string_lossy().into_owned();
    if let Some(sz) = win_util::locked_file_size(&full_str) {
        if sz > 0 {
            let modified_at = std::fs::metadata(&full_dmp)
                .ok()
                .and_then(|m| m.modified().ok())
                .map(|t| {
                    let dt: DateTime<Local> = t.into();
                    dt.format("%Y-%m-%d %H:%M:%S").to_string()
                })
                .unwrap_or_default();
            dumps.push(MinidumpFileInfo {
                file_name: "MEMORY.DMP".into(),
                path: full_str,
                size_bytes: sz,
                modified_at,
                kind: "完整内核内存转储".into(),
            });
        }
    }
    dumps.sort_by(|a, b| b.modified_at.cmp(&a.modified_at));
    (minidump_dir.to_string_lossy().into_owned(), dumps)
}

struct RawCrashRow {
    cat: &'static str,
    ts: String,
    ev_id: u32,
    src: String,
    msg: String,
}

fn xml_unescape_basic(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_string();
    }
    raw.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

fn extract_xml_attr(xml: &str, tag: &str, attr: &str) -> Option<String> {
    let open = format!("<{tag}");
    let start = xml.find(&open)?;
    let rest = &xml[start + open.len()..];
    let tag_end = rest.find('>')?;
    let header = &rest[..tag_end];
    for quote in ['\'', '"'] {
        let needle = format!("{attr}={quote}");
        if let Some(p) = header.find(&needle) {
            let val_rest = &header[p + needle.len()..];
            if let Some(end) = val_rest.find(quote) {
                return Some(xml_unescape_basic(&val_rest[..end]));
            }
        }
    }
    None
}

fn extract_xml_tag_text(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let start = xml.find(&open)?;
    let after_open = &xml[start + open.len()..];
    // Ensure exact tag name boundary ('>' or whitespace)
    let first = after_open.as_bytes().first().copied()?;
    if first != b'>' && !first.is_ascii_whitespace() {
        return None;
    }
    let gt = after_open.find('>')?;
    let body = &after_open[gt + 1..];
    let close = format!("</{tag}>");
    let end = body.find(&close)?;
    Some(xml_unescape_basic(body[..end].trim()))
}

fn format_event_time_local(iso: &str) -> String {
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(iso) {
        return dt
            .with_timezone(&chrono::Local)
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();
    }
    iso.replace('T', " ").chars().take(19).collect()
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut it = s.chars();
    let out: String = it.by_ref().take(max_chars).collect();
    out
}

fn extract_event_data_fallback(xml: &str) -> String {
    let Some(s) = xml.find("<EventData>") else {
        return String::new();
    };
    let rest = &xml[s + "<EventData>".len()..];
    let Some(e) = rest.find("</EventData>") else {
        return String::new();
    };
    let mut parts = Vec::new();
    let mut cur = &rest[..e];
    while let Some(d_start) = cur.find("<Data") {
        let after = &cur[d_start + 5..];
        let Some(gt) = after.find('>') else { break };
        if after[..gt].ends_with('/') {
            cur = &after[gt + 1..];
            continue;
        }
        let body = &after[gt + 1..];
        let Some(d_end) = body.find("</Data>") else { break };
        let val = xml_unescape_basic(body[..d_end].trim());
        if !val.is_empty() {
            parts.push(val);
            if parts.len() >= 10 {
                break;
            }
        }
        cur = &body[d_end + 7..];
    }
    truncate_chars(&parts.join(" | "), 700)
}

/// Queries Windows Event Logs natively via `wevtapi.dll` (`EvtQuery` / `EvtNext` / `EvtRender` /
/// `EvtFormatMessage`) in ~15–50 ms with zero `powershell.exe` subprocess overhead.
#[cfg(windows)]
fn read_crash_rows_native(days: u32) -> Result<Vec<RawCrashRow>, String> {
    use std::collections::HashMap;
    use std::ffi::c_void;
    use windows::core::PCWSTR;
    use windows::Win32::System::EventLog::{
        EvtClose, EvtFormatMessage, EvtFormatMessageEvent, EvtNext, EvtOpenPublisherMetadata,
        EvtQuery, EvtQueryChannelPath, EvtQueryReverseDirection, EvtRender, EvtRenderEventXml,
        EVT_HANDLE,
    };

    struct EvtGuard(EVT_HANDLE);
    impl Drop for EvtGuard {
        fn drop(&mut self) {
            if self.0 .0 != 0 {
                unsafe {
                    let _ = EvtClose(self.0);
                }
            }
        }
    }

    fn render_xml(ev: EVT_HANDLE, buf: &mut Vec<u16>) -> Option<String> {
        let mut used_bytes = 0u32;
        let mut prop_count = 0u32;
        if buf.len() < 2048 {
            buf.resize(2048, 0);
        }
        let ok = unsafe {
            EvtRender(
                EVT_HANDLE(0),
                ev,
                EvtRenderEventXml.0,
                (buf.len() * 2) as u32,
                Some(buf.as_mut_ptr() as *mut c_void),
                &mut used_bytes,
                &mut prop_count,
            )
        };
        if ok.is_err() {
            let needed_u16 = (used_bytes as usize).div_ceil(2);
            if needed_u16 == 0 || needed_u16 > 262_144 {
                return None;
            }
            buf.resize(needed_u16 + 1, 0);
            unsafe {
                EvtRender(
                    EVT_HANDLE(0),
                    ev,
                    EvtRenderEventXml.0,
                    (buf.len() * 2) as u32,
                    Some(buf.as_mut_ptr() as *mut c_void),
                    &mut used_bytes,
                    &mut prop_count,
                )
            }
            .ok()?;
        }
        let words = ((used_bytes as usize) / 2).min(buf.len());
        let len = buf[..words].iter().position(|&c| c == 0).unwrap_or(words);
        Some(String::from_utf16_lossy(&buf[..len]))
    }

    fn format_msg(
        pub_cache: &mut HashMap<String, Option<EvtGuard>>,
        provider: &str,
        ev: EVT_HANDLE,
        buf: &mut Vec<u16>,
    ) -> Option<String> {
        if provider.is_empty() {
            return None;
        }
        let meta = pub_cache.entry(provider.to_string()).or_insert_with(|| {
            let pw = win_util::to_wide(provider);
            unsafe {
                EvtOpenPublisherMetadata(
                    EVT_HANDLE(0),
                    PCWSTR(pw.as_ptr()),
                    PCWSTR::null(),
                    0,
                    0,
                )
            }
            .ok()
            .map(EvtGuard)
        });
        let Some(guard) = meta.as_ref() else {
            return None;
        };
        if buf.len() < 1024 {
            buf.resize(1024, 0);
        }
        let mut used_chars = 0u32;
        let ok = unsafe {
            EvtFormatMessage(
                guard.0,
                ev,
                0,
                None,
                EvtFormatMessageEvent.0,
                Some(buf.as_mut_slice()),
                &mut used_chars,
            )
        };
        if ok.is_err() {
            let needed = used_chars as usize;
            if needed == 0 || needed > 65_536 {
                return None;
            }
            buf.resize(needed + 1, 0);
            unsafe {
                EvtFormatMessage(
                    guard.0,
                    ev,
                    0,
                    None,
                    EvtFormatMessageEvent.0,
                    Some(buf.as_mut_slice()),
                    &mut used_chars,
                )
            }
            .ok()?;
        }
        let cap = (used_chars as usize).min(buf.len());
        let len = buf[..cap].iter().position(|&c| c == 0).unwrap_or(cap);
        let text = String::from_utf16_lossy(&buf[..len]);
        let trimmed = text.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(truncate_chars(trimmed, 700))
        }
    }

    let window_ms = (days as u64).saturating_mul(86_400_000);
    let sys_xpath = format!(
        "*[System[(((Provider[@Name='Microsoft-Windows-WER-SystemErrorReporting'] or Provider[@Name='BugCheck']) and EventID=1001) or (Provider[@Name='Microsoft-Windows-Kernel-Power'] and EventID=41) or (Provider[@Name='Display'] and EventID=4101) or (Provider[@Name='Microsoft-Windows-WHEA-Logger'] and Level<=3)) and TimeCreated[timediff(@SystemTime) <= {window_ms}]]]"
    );
    let app_xpath = format!(
        "*[System[Provider[@Name='Application Error'] and EventID=1000 and TimeCreated[timediff(@SystemTime) <= {window_ms}]]]"
    );

    let mut rows = Vec::new();
    let mut pub_cache: HashMap<String, Option<EvtGuard>> = HashMap::new();
    let mut xml_buf = Vec::<u16>::with_capacity(4096);
    let mut msg_buf = Vec::<u16>::with_capacity(2048);
    let mut any_channel_ok = false;
    let mut last_err = String::new();

    // Per-category caps mirroring the original Get-WinEvent queries
    let mut cnt_bsod = 0usize;
    let mut cnt_power = 0usize;
    let mut cnt_gpu = 0usize;
    let mut cnt_hw = 0usize;
    let mut cnt_app = 0usize;

    let flags = EvtQueryChannelPath.0 | EvtQueryReverseDirection.0;
    for (channel, xpath, max_total) in [
        ("System", sys_xpath.as_str(), 120usize),
        ("Application", app_xpath.as_str(), 20usize),
    ] {
        let ch_w = win_util::to_wide(channel);
        let xp_w = win_util::to_wide(xpath);
        let q_handle = match unsafe {
            EvtQuery(EVT_HANDLE(0), PCWSTR(ch_w.as_ptr()), PCWSTR(xp_w.as_ptr()), flags)
        } {
            Ok(h) => EvtGuard(h),
            Err(e) => {
                last_err = format!("{channel}: {e}");
                continue;
            }
        };
        any_channel_ok = true;

        let mut batch = [0isize; 32];
        let mut fetched_total = 0usize;
        while fetched_total < max_total {
            let mut returned = 0u32;
            let res = unsafe { EvtNext(q_handle.0, &mut batch, 2_000, 0, &mut returned) };
            let n = returned as usize;
            if n == 0 {
                let _ = res;
                break;
            }
            for &raw_h in &batch[..n] {
                let ev_guard = EvtGuard(EVT_HANDLE(raw_h));
                if fetched_total >= max_total {
                    continue;
                }
                fetched_total += 1;
                let Some(xml) = render_xml(ev_guard.0, &mut xml_buf) else {
                    continue;
                };
                let src = extract_xml_attr(&xml, "Provider", "Name").unwrap_or_default();
                let ev_id = extract_xml_tag_text(&xml, "EventID")
                    .and_then(|s| s.parse::<u32>().ok())
                    .unwrap_or(0);
                let cat: &'static str = if channel == "Application" {
                    if cnt_app >= 20 {
                        continue;
                    }
                    cnt_app += 1;
                    "app"
                } else if src.eq_ignore_ascii_case("Microsoft-Windows-WER-SystemErrorReporting")
                    || src.eq_ignore_ascii_case("BugCheck")
                {
                    if cnt_bsod >= 50 {
                        continue;
                    }
                    cnt_bsod += 1;
                    "bsod"
                } else if src.eq_ignore_ascii_case("Microsoft-Windows-Kernel-Power") {
                    if cnt_power >= 25 {
                        continue;
                    }
                    cnt_power += 1;
                    "power"
                } else if src.eq_ignore_ascii_case("Display") {
                    if cnt_gpu >= 20 {
                        continue;
                    }
                    cnt_gpu += 1;
                    "gpu_tdr"
                } else {
                    if cnt_hw >= 15 {
                        continue;
                    }
                    cnt_hw += 1;
                    "hardware"
                };

                let ts = extract_xml_attr(&xml, "TimeCreated", "SystemTime")
                    .map(|iso| format_event_time_local(&iso))
                    .unwrap_or_default();
                let msg = format_msg(&mut pub_cache, &src, ev_guard.0, &mut msg_buf)
                    .unwrap_or_else(|| extract_event_data_fallback(&xml));

                rows.push(RawCrashRow {
                    cat,
                    ts,
                    ev_id,
                    src,
                    msg,
                });
            }
            if res.is_err() {
                break;
            }
        }
    }

    if !any_channel_ok {
        return Err(last_err);
    }
    Ok(rows)
}

fn read_crash_rows_ps_fallback(clamped_days: u32) -> Result<Vec<RawCrashRow>, String> {
    let ps = format!(
        r#"
$since = (Get-Date).AddDays(-{clamped_days})
$rows = [System.Collections.Generic.List[object]]::new()

function Add-Ev($cat, $ev) {{
  $msg = ''
  try {{ $msg = [string]$ev.Message }} catch {{}}
  if ($msg.Length -gt 700) {{ $msg = $msg.Substring(0, 700) }}
  $rows.Add([pscustomobject]@{{
    cat = $cat
    ts  = $ev.TimeCreated.ToString('yyyy-MM-dd HH:mm:ss')
    id  = [int]$ev.Id
    src = [string]$ev.ProviderName
    msg = $msg
  }})
}}

try {{
  Get-WinEvent -FilterHashtable @{{ LogName='System'; ProviderName='Microsoft-Windows-WER-SystemErrorReporting'; Id=1001; StartTime=$since }} -MaxEvents 25 -ErrorAction Stop |
    ForEach-Object {{ Add-Ev 'bsod' $_ }}
}} catch {{}}
try {{
  Get-WinEvent -FilterHashtable @{{ LogName='System'; ProviderName='BugCheck'; Id=1001; StartTime=$since }} -MaxEvents 25 -ErrorAction Stop |
    ForEach-Object {{ Add-Ev 'bsod' $_ }}
}} catch {{}}
try {{
  Get-WinEvent -FilterHashtable @{{ LogName='System'; ProviderName='Microsoft-Windows-Kernel-Power'; Id=41; StartTime=$since }} -MaxEvents 25 -ErrorAction Stop |
    ForEach-Object {{ Add-Ev 'power' $_ }}
}} catch {{}}
try {{
  Get-WinEvent -FilterHashtable @{{ LogName='System'; ProviderName='Display'; Id=4101; StartTime=$since }} -MaxEvents 20 -ErrorAction Stop |
    ForEach-Object {{ Add-Ev 'gpu_tdr' $_ }}
}} catch {{}}
try {{
  Get-WinEvent -FilterHashtable @{{ LogName='System'; ProviderName='Microsoft-Windows-WHEA-Logger'; StartTime=$since }} -MaxEvents 15 -ErrorAction Stop |
    ForEach-Object {{ if ($_.Level -le 3) {{ Add-Ev 'hardware' $_ }} }}
}} catch {{}}
try {{
  Get-WinEvent -FilterHashtable @{{ LogName='Application'; ProviderName='Application Error'; Id=1000; StartTime=$since }} -MaxEvents 20 -ErrorAction Stop |
    ForEach-Object {{ Add-Ev 'app' $_ }}
}} catch {{}}

@($rows) | ConvertTo-Json -Compress -Depth 3
"#
    );
    let out = win_util::run_powershell_utf8(&ps).map_err(|e| e.to_string())?;
    let trimmed = out.stdout.trim();
    if trimmed.is_empty() || trimmed == "null" {
        return Ok(Vec::new());
    }
    let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
        return Ok(Vec::new());
    };
    let arr = match val {
        Value::Array(a) => a,
        o @ Value::Object(_) => vec![o],
        _ => vec![],
    };
    let mut rows = Vec::with_capacity(arr.len());
    for row in arr {
        let cat: &'static str = match row["cat"].as_str().unwrap_or("app") {
            "bsod" => "bsod",
            "power" => "power",
            "gpu_tdr" => "gpu_tdr",
            "hardware" => "hardware",
            _ => "app",
        };
        rows.push(RawCrashRow {
            cat,
            ts: row["ts"].as_str().unwrap_or("").to_string(),
            ev_id: row["id"].as_u64().unwrap_or(0) as u32,
            src: row["src"].as_str().unwrap_or("").to_string(),
            msg: row["msg"].as_str().unwrap_or("").trim().to_string(),
        });
    }
    Ok(rows)
}

pub fn read_crash_logs(days: u32) -> AppResult<CrashLogSnapshot> {
    let clamped_days = days.clamp(1, 365);
    let sysroot = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let (minidump_dir, dump_files) = scan_dump_files(&sysroot);

    #[cfg(windows)]
    let raw_res = read_crash_rows_native(clamped_days)
        .or_else(|_| read_crash_rows_ps_fallback(clamped_days));
    #[cfg(not(windows))]
    let raw_res = read_crash_rows_ps_fallback(clamped_days);

    let mut events = Vec::new();
    let mut note = None;
    match raw_res {
        Ok(rows) => {
            let mut seen_dedup = std::collections::HashSet::new();
            for (idx, row) in rows.into_iter().enumerate() {
                // Deduplicate BugCheck vs WER-SystemErrorReporting fired at the same second.
                if row.cat == "bsod" && !seen_dedup.insert(format!("bsod:{}", row.ts)) {
                    continue;
                }
                let (cat_label, title, stop_code, stop_name, suspected, advice) =
                    interpret_crash_event(row.cat, row.ev_id, &row.msg);
                events.push(CrashEventEntry {
                    id: format!("{}-{}-{}", row.cat, idx, row.ev_id),
                    timestamp: row.ts,
                    category: row.cat.to_string(),
                    category_label: cat_label.into(),
                    event_id: row.ev_id,
                    source: row.src,
                    title,
                    stop_code,
                    stop_name,
                    suspected_module: suspected,
                    friendly_advice: advice,
                    raw_message: row.msg,
                });
            }
        }
        Err(e) => {
            note = Some(format!("读取 Windows 事件日志受限：{e}"));
        }
    }

    events.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
    let bsod_count = events.iter().filter(|e| e.category == "bsod").count();
    let power_loss_count = events.iter().filter(|e| e.category == "power").count();
    let gpu_reset_count = events.iter().filter(|e| e.category == "gpu_tdr").count();
    let hardware_err_count = events.iter().filter(|e| e.category == "hardware").count();
    let app_crash_count = events.iter().filter(|e| e.category == "app").count();

    let summary_text = if bsod_count == 0
        && power_loss_count == 0
        && gpu_reset_count == 0
        && hardware_err_count == 0
    {
        format!(
            "近 {clamped_days} 天系统运行非常稳定：未发现蓝屏、异常断电、显卡驱动重置或硬件告警记录{}。",
            if app_crash_count > 0 {
                format!("（有 {app_crash_count} 条普通软件闪退记录）")
            } else {
                String::new()
            }
        )
    } else {
        format!(
            "近 {clamped_days} 天共发现：{bsod_count} 次蓝屏、{power_loss_count} 次异常断电/强关、{gpu_reset_count} 次显卡驱动重置、{hardware_err_count} 次硬件告警、{app_crash_count} 次软件闪退。"
        )
    };

    Ok(CrashLogSnapshot {
        days: clamped_days,
        minidump_dir,
        dump_files,
        events,
        bsod_count,
        power_loss_count,
        gpu_reset_count,
        hardware_err_count,
        app_crash_count,
        summary_text,
        note,
    })
}

fn interpret_crash_event(
    cat: &str,
    ev_id: u32,
    msg: &str,
) -> (
    &'static str,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    String,
) {
    match cat {
        "bsod" => {
            let code = extract_first_hex_code(msg);
            let (name, advice) = code
                .as_deref()
                .map(lookup_bsod_stop_code)
                .unwrap_or(("BugCheck 蓝屏重启", "系统检测错误后自动重启，建议检查 Minidump 转储文件与近期更新的驱动。"));
            let suspected = extract_suspected_module(msg);
            let title = match &code {
                Some(c) => format!("系统蓝屏重启 ({c} · {name})"),
                None => "系统蓝屏重启 (BugCheck)".into(),
            };
            (
                "蓝屏 BSOD",
                title,
                code,
                Some(name.into()),
                suspected,
                advice.into(),
            )
        }
        "power" => (
            "异常断电",
            "系统未正常关机即重新启动 (Kernel-Power 41)".into(),
            None,
            None,
            None,
            "如果你曾长按电源键强制关机或家里突然停电，此记录属于正常现象；若是正常使用中无故黑屏重启，请重点排查电源供电、CPU/内存超频与散热。".into(),
        ),
        "gpu_tdr" => (
            "显卡重置",
            "显示器驱动程序停止响应并已自动恢复 (Display 4101)".into(),
            None,
            None,
            extract_suspected_module(msg),
            "短时间黑屏后又恢复画面通常就是它。建议更新/回退显卡驱动、检查显卡温度，或到「系统偏好」尝试关闭 MPO 多平面叠加。".into(),
        ),
        "hardware" => (
            "硬件告警",
            format!("WHEA 底层硬件错误报告 (事件 {ev_id})"),
            None,
            None,
            None,
            "多与 CPU 降压/超频、内存时序、PCIe 通道或 NVMe SSD 通信重试有关。如频繁出现建议先恢复 BIOS 默认设置。".into(),
        ),
        _ => {
            let app = extract_suspected_module(msg);
            let title = match &app {
                Some(exe) => format!("应用程序闪退：{exe}"),
                None => "应用程序意外退出 (事件 1000)".into(),
            };
            let first_line = msg.lines().next().unwrap_or("").trim();
            let advice = if first_line.is_empty() {
                "普通软件闪退不会损坏系统，若频繁崩溃可尝试更新该软件或检查缺失的 VC++ 运行库。".into()
            } else {
                "普通软件自身崩溃（不影响系统内核）；若频繁发生建议升级该软件、关闭插件或到「软件 → 可选功能与运行库」核对运行库。".into()
            };
            ("软件闪退", title, None, None, app, advice)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bsod_code_extract_and_lookup() {
        let sample = "计算机已经从检测错误后重新启动。检测错误: 0x00000116 (0xfffffa80, 0x00000000)。nvlddmkm.sys";
        let code = extract_first_hex_code(sample).unwrap();
        assert_eq!(code, "0x00000116");
        let (name, advice) = lookup_bsod_stop_code(&code);
        assert_eq!(name, "VIDEO_TDR_FAILURE");
        assert!(advice.contains("显卡"));
        assert_eq!(extract_suspected_module(sample).as_deref(), Some("nvlddmkm.sys"));
    }

    #[test]
    fn repair_op_whitelist_rejects_unknown() {
        assert!(find_repair_meta("dism_check").is_ok());
        assert!(find_repair_meta("rm_rf").is_err());
    }

    #[test]
    fn sfc_utf16le_decoder_handles_bom_and_bomless_cjk() {
        let text = "Windows 资源保护未找到任何完整性冲突。";
        let mut with_bom = vec![0xFFu8, 0xFE];
        let mut without_bom = Vec::new();
        for u in text.encode_utf16() {
            let le = u.to_le_bytes();
            with_bom.extend_from_slice(&le);
            without_bom.extend_from_slice(&le);
        }
        assert_eq!(decode_sfc_bytes(&with_bom), text);
        assert_eq!(decode_sfc_bytes(&without_bom), text);
    }

    #[test]
    fn event_xml_helpers_parse_attrs_tags_and_cjk_safely() {
        let sample = "<Event><System><Provider Name='BugCheck' Guid='{1}'/><EventID Qualifiers='16384'>1001</EventID><TimeCreated SystemTime=\"2026-12-08T01:02:03.1234567Z\"/></System><EventData><Data Name='p1'>0x0000009F &amp; test</Data><Data/></EventData></Event>";
        assert_eq!(extract_xml_attr(sample, "Provider", "Name").as_deref(), Some("BugCheck"));
        assert_eq!(extract_xml_tag_text(sample, "EventID").as_deref(), Some("1001"));
        assert_eq!(
            extract_xml_attr(sample, "TimeCreated", "SystemTime").as_deref(),
            Some("2026-12-08T01:02:03.1234567Z")
        );
        assert_eq!(extract_event_data_fallback(sample), "0x0000009F & test");
        assert_eq!(truncate_chars("中文截断安全测试", 4), "中文截断");
    }
}
