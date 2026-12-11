use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

use chrono::Utc;
use parking_lot::Mutex;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::core::actions::{ActionHandler, ExecutionContext};
use crate::core::ecoqos::ECOQOS_WHITELIST_KEY;
use crate::core::error::{AppError, AppResult};
use crate::core::store::Store;
use crate::core::types::{
    default_dashboard_section_order, ActionPreview, ActionSpec, AppSettings, ConfigImportSummary,
    DashboardLayoutConfig, DashboardWidgetItem, ElevatedCommand, ExeMetaPreview, ExternalToolEntry,
    FavoriteItem, FileLockHolder, FileLockReport, HistoryItem, ManagedWindowInfo, RiskLevel,
    SceneProfile, WindowManagerSnapshot,
};
use crate::core::win_util::{self, is_protected_process_name};

pub const EXTERNAL_TOOLS_KEY: &str = "external_tools";
pub const FAVORITES_KEY: &str = "favorite_tools";
pub const HISTORY_KEY: &str = "launch_history";
pub const DASHBOARD_LAYOUT_KEY: &str = "dashboard_widgets";

// ==================== File Locksmith (Win32 Restart Manager) ====================

fn collect_target_files(target: &Path, limit: usize) -> (bool, Vec<String>) {
    if target.is_file() {
        return (false, vec![target.to_string_lossy().into_owned()]);
    }
    let mut files = Vec::new();
    let mut stack = vec![(target.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        if files.len() >= limit {
            break;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            if files.len() >= limit {
                break;
            }
            let p = entry.path();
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
                if depth < 4 {
                    stack.push((p, depth + 1));
                }
            } else {
                files.push(p.to_string_lossy().into_owned());
            }
        }
    }
    (true, files)
}

pub fn find_file_locks(raw_path: &str) -> AppResult<FileLockReport> {
    let clean = raw_path.trim().trim_matches('"');
    if clean.is_empty() {
        return Err(AppError::InvalidInput("请先选择或输入要检查的文件或文件夹路径".into()));
    }
    let expanded = win_util::expand_env_vars(clean);
    let path = Path::new(&expanded);
    if !path.exists() {
        return Err(AppError::InvalidInput(format!("路径不存在: {expanded}")));
    }

    let (is_dir, files) = collect_target_files(path, 256);
    if files.is_empty() {
        return Ok(FileLockReport {
            target_path: expanded,
            is_dir,
            scanned_files: 0,
            holders: Vec::new(),
            note: Some("该文件夹为空或无可读常规文件。若仍无法删除，可能是资源管理器/终端当前工作目录停留在此文件夹。".into()),
        });
    }

    #[cfg(windows)]
    {
        use windows::core::{PCWSTR, PWSTR};
        use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS};
        use windows::Win32::System::RestartManager::{
            RmConsole, RmCritical, RmEndSession, RmExplorer, RmGetList, RmMainWindow,
            RmOtherWindow, RmRegisterResources, RmService, RmStartSession,
            CCH_RM_SESSION_KEY, RM_PROCESS_INFO,
        };

        let mut session_handle = 0u32;
        let mut session_key = [0u16; (CCH_RM_SESSION_KEY as usize) + 1];
        let start_err = unsafe {
            RmStartSession(
                &mut session_handle,
                0,
                PWSTR(session_key.as_mut_ptr()),
            )
        };
        if start_err != ERROR_SUCCESS {
            return Err(AppError::System(format!(
                "启动 Restart Manager 会话失败: {start_err:?}"
            )));
        }

        struct RmGuard(u32);
        impl Drop for RmGuard {
            fn drop(&mut self) {
                unsafe {
                    let _ = RmEndSession(self.0);
                }
            }
        }
        let _guard = RmGuard(session_handle);

        let wide_paths: Vec<Vec<u16>> = files.iter().map(|f| win_util::to_wide(f)).collect();
        let ptrs: Vec<PCWSTR> = wide_paths.iter().map(|w| PCWSTR(w.as_ptr())).collect();
        let reg_err = unsafe {
            RmRegisterResources(session_handle, Some(&ptrs), None, None)
        };
        if reg_err != ERROR_SUCCESS {
            return Err(AppError::System(format!(
                "注册检查路径失败: {reg_err:?}"
            )));
        }

        let mut needed = 0u32;
        let mut count = 0u32;
        let mut reboot_reasons = 0u32;
        let first = unsafe {
            RmGetList(
                session_handle,
                &mut needed,
                &mut count,
                None,
                &mut reboot_reasons,
            )
        };

        let mut raw_infos: Vec<RM_PROCESS_INFO> = Vec::new();
        if first == ERROR_MORE_DATA && needed > 0 {
            let cap = (needed as usize).saturating_add(8);
            raw_infos = vec![unsafe { std::mem::zeroed() }; cap];
            count = cap as u32;
            let second = unsafe {
                RmGetList(
                    session_handle,
                    &mut needed,
                    &mut count,
                    Some(raw_infos.as_mut_ptr()),
                    &mut reboot_reasons,
                )
            };
            if second == ERROR_SUCCESS {
                raw_infos.truncate(count as usize);
            } else {
                raw_infos.clear();
            }
        }

        let proc_map: HashMap<u32, win_util::ProcessBasicInfo> = win_util::list_processes_basic(false)
            .into_iter()
            .map(|p| (p.pid, p))
            .collect();

        let mut seen_pids = std::collections::HashSet::new();
        let mut holders = Vec::new();
        for info in raw_infos {
            let pid = info.Process.dwProcessId;
            if pid == 0 || !seen_pids.insert(pid) {
                continue;
            }
            let app_end = info
                .strAppName
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(info.strAppName.len());
            let app_name = String::from_utf16_lossy(&info.strAppName[..app_end]).trim().to_string();

            let svc_end = info
                .strServiceShortName
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(info.strServiceShortName.len());
            let svc_raw = String::from_utf16_lossy(&info.strServiceShortName[..svc_end]).trim().to_string();
            let service_name = if svc_raw.is_empty() { None } else { Some(svc_raw) };

            let pinfo = proc_map.get(&pid);
            let process_name = pinfo
                .map(|p| p.name.clone())
                .unwrap_or_else(|| if app_name.is_empty() { format!("PID {pid}") } else { app_name.clone() });
            let working_set_bytes = pinfo.map(|p| p.working_set_bytes).unwrap_or(0);
            let exe_path = win_util::query_process_exe_path(pid);

            let app_type = match info.ApplicationType {
                t if t == RmMainWindow => "主窗口应用",
                t if t == RmOtherWindow => "窗口应用",
                t if t == RmService => "系统服务",
                t if t == RmExplorer => "资源管理器",
                t if t == RmConsole => "命令行程序",
                t if t == RmCritical => "关键系统进程",
                _ => "其他进程",
            }
            .to_string();

            let is_protected = info.ApplicationType == RmCritical
                || is_protected_process_name(&process_name)
                || pid <= 4
                || pid == std::process::id();

            holders.push(FileLockHolder {
                pid,
                process_name,
                app_name: if app_name.is_empty() {
                    "未知程序".into()
                } else {
                    app_name
                },
                service_name,
                app_type,
                exe_path,
                working_set_bytes,
                restartable: info.bRestartable.as_bool(),
                is_protected,
            });
        }

        let note = if is_dir && files.len() >= 256 {
            Some("文件夹内文件较多，已优先扫描前 256 个文件（如需精确定位，可直接选择报错的那个具体文件）。".into())
        } else if holders.is_empty() {
            Some("当前未检测到常规文件句柄占用。若由管理员/内核驱动占用，可先点击右上角解锁管理员权限后重试，或关闭停留在当前目录的终端/窗口。".into())
        } else {
            None
        };

        Ok(FileLockReport {
            target_path: expanded,
            is_dir,
            scanned_files: files.len(),
            holders,
            note,
        })
    }
    #[cfg(not(windows))]
    {
        Ok(FileLockReport {
            target_path: expanded,
            is_dir,
            scanned_files: files.len(),
            holders: Vec::new(),
            note: None,
        })
    }
}

fn try_terminate_user_pid(pid: u32) -> AppResult<()> {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
        let handle = unsafe { OpenProcess(PROCESS_TERMINATE, false, pid) }.map_err(|e| {
            let code = e.code().0 as u32 & 0xFFFF;
            if code == 5 {
                AppError::ElevationRequired(format!("结束进程 PID {pid} 需要管理员权限"))
            } else {
                AppError::System(format!("无法打开进程 PID {pid}: {e}"))
            }
        })?;
        let res = unsafe { TerminateProcess(handle, 1) };
        unsafe {
            let _ = CloseHandle(handle);
        }
        res.map_err(|e| AppError::System(format!("结束进程失败: {e}")))
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        Err(AppError::System("仅支持 Windows".into()))
    }
}

pub struct FileLockKillAction;

impl ActionHandler for FileLockKillAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "toolbox.file_lock.kill".into(),
            module: "toolbox".into(),
            title: "结束占用文件的进程".into(),
            description: "终止锁定目标文件或文件夹的非受保护进程以解除占用".into(),
            risk: RiskLevel::High,
            requires_elevation: false,
            reversible: false,
        }
    }

    fn read_state(&self, _ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        Ok(json!({}))
    }

    fn preview(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let pid = input
            .get("pid")
            .and_then(Value::as_u64)
            .ok_or_else(|| AppError::InvalidInput("缺少 pid".into()))? as u32;
        let name = input
            .get("processName")
            .and_then(Value::as_str)
            .unwrap_or("进程")
            .to_string();
        if pid <= 4 || pid == std::process::id() || is_protected_process_name(&name) {
            return Err(AppError::InvalidInput(format!("受保护的系统关键进程 {name} (PID {pid}) 禁止终止")));
        }
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: self.spec().title,
            summary: format!("结束占用进程 {name} (PID {pid})"),
            requires_elevation: false,
            risk: RiskLevel::High,
            before: json!({ "pid": pid, "processName": name }),
            after: json!({ "terminated": true }),
            changed: true,
        })
    }

    fn apply(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let pid = input
            .get("pid")
            .and_then(Value::as_u64)
            .ok_or_else(|| AppError::InvalidInput("缺少 pid".into()))? as u32;
        let name = input
            .get("processName")
            .and_then(Value::as_str)
            .unwrap_or("进程")
            .to_string();
        if pid <= 4 || pid == std::process::id() || is_protected_process_name(&name) {
            return Err(AppError::InvalidInput(format!("受保护的系统关键进程 {name} (PID {pid}) 禁止终止")));
        }
        let used_elev = match try_terminate_user_pid(pid) {
            Ok(()) => false,
            Err(AppError::ElevationRequired(_)) => {
                ctx.elevated.execute(ElevatedCommand::KillProcess { pid })?;
                true
            }
            Err(e) => return Err(e),
        };
        Ok((
            format!("已结束进程 {name} (PID {pid})，现在可重新尝试删除/移动文件"),
            json!({ "pid": pid, "processName": name, "terminated": true }),
            used_elev,
        ))
    }
}

// ==================== Window Manager (Pure Win32) ====================

#[derive(Debug, Clone)]
struct SavedWindowStyle {
    style: isize,
    ex_style: isize,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

#[derive(Default)]
struct WindowTracker {
    hidden_by_us: std::collections::HashSet<isize>,
    borderless_saved: HashMap<isize, SavedWindowStyle>,
}

static WIN_TRACKER: OnceLock<Mutex<WindowTracker>> = OnceLock::new();

fn tracker() -> &'static Mutex<WindowTracker> {
    WIN_TRACKER.get_or_init(|| Mutex::new(WindowTracker::default()))
}

pub fn list_windows() -> AppResult<WindowManagerSnapshot> {
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
        use windows::Win32::UI::WindowsAndMessaging::{
            EnumWindows, GetClassNameW, GetLayeredWindowAttributes, GetSystemMetrics,
            GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
            GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, IsZoomed,
            GWL_EXSTYLE, LAYERED_WINDOW_ATTRIBUTES_FLAGS, LWA_ALPHA, SM_CXSCREEN, SM_CYSCREEN,
            WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
        };

        let screen_width = unsafe { GetSystemMetrics(SM_CXSCREEN) };
        let screen_height = unsafe { GetSystemMetrics(SM_CYSCREEN) };

        let proc_names: HashMap<u32, String> = win_util::list_processes_basic(false)
            .into_iter()
            .map(|p| (p.pid, p.name))
            .collect();

        // Prune dead HWNDs from tracker first
        {
            let mut tr = tracker().lock();
            tr.hidden_by_us
                .retain(|&h| unsafe { IsWindow(HWND(h as *mut c_void)).as_bool() });
            tr.borderless_saved
                .retain(|&h, _| unsafe { IsWindow(HWND(h as *mut c_void)).as_bool() });
        }

        let (hidden_set, borderless_keys) = {
            let tr = tracker().lock();
            (
                tr.hidden_by_us.clone(),
                tr.borderless_saved
                    .keys()
                    .copied()
                    .collect::<std::collections::HashSet<isize>>(),
            )
        };

        struct EnumCtx {
            hwnds: Vec<HWND>,
        }
        unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let ctx = &mut *(lparam.0 as *mut EnumCtx);
            ctx.hwnds.push(hwnd);
            BOOL(1)
        }

        let mut ectx = EnumCtx { hwnds: Vec::new() };
        unsafe {
            let _ = EnumWindows(Some(enum_proc), LPARAM((&mut ectx as *mut EnumCtx) as isize));
        }

        let mut windows = Vec::new();
        for hwnd in ectx.hwnds {
            let h_val = hwnd.0 as isize;
            let visible = unsafe { IsWindowVisible(hwnd).as_bool() };
            let hidden_by_us = hidden_set.contains(&h_val);
            if !visible && !hidden_by_us {
                continue;
            }
            let title_len = unsafe { GetWindowTextLengthW(hwnd) };
            if title_len <= 0 {
                continue;
            }
            let mut tbuf = vec![0u16; (title_len as usize) + 1];
            let got = unsafe { GetWindowTextW(hwnd, &mut tbuf) };
            let title = String::from_utf16_lossy(&tbuf[..got as usize]).trim().to_string();
            if title.is_empty() || title == "Program Manager" || title == "Windows Input Experience"
            {
                continue;
            }

            let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
            if (ex & WS_EX_TOOLWINDOW.0) != 0 && !hidden_by_us {
                continue;
            }

            let mut cbuf = [0u16; 128];
            let clen = unsafe { GetClassNameW(hwnd, &mut cbuf) };
            let class_name = String::from_utf16_lossy(&cbuf[..clen as usize]);
            if matches!(
                class_name.as_str(),
                "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
            ) {
                continue;
            }

            let mut rect = RECT::default();
            let _ = unsafe { GetWindowRect(hwnd, &mut rect) };
            let width = rect.right - rect.left;
            let height = rect.bottom - rect.top;
            let minimized = unsafe { IsIconic(hwnd).as_bool() };
            if !minimized && !hidden_by_us && (width < 80 || height < 40) {
                continue;
            }

            let mut pid = 0u32;
            unsafe {
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
            }
            let process_name = proc_names
                .get(&pid)
                .cloned()
                .unwrap_or_else(|| format!("PID {pid}"));

            let mut opacity_pct = 100u8;
            if (ex & WS_EX_LAYERED.0) != 0 {
                let mut alpha = 255u8;
                let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
                if unsafe { GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), Some(&mut flags)) }
                    .is_ok()
                    && (flags.0 & LWA_ALPHA.0) != 0
                {
                    opacity_pct = ((alpha as u32 * 100 + 127) / 255).clamp(10, 100) as u8;
                }
            }

            windows.push(ManagedWindowInfo {
                hwnd: h_val,
                title,
                class_name,
                pid,
                process_name,
                visible,
                hidden_by_us,
                minimized,
                maximized: unsafe { IsZoomed(hwnd).as_bool() },
                topmost: (ex & WS_EX_TOPMOST.0) != 0,
                click_through: (ex & WS_EX_TRANSPARENT.0) != 0 && (ex & WS_EX_LAYERED.0) != 0,
                borderless: borderless_keys.contains(&h_val),
                opacity_pct,
                x: rect.left,
                y: rect.top,
                width,
                height,
            });
        }

        windows.sort_by(|a, b| {
            b.hidden_by_us
                .cmp(&a.hidden_by_us)
                .then_with(|| b.topmost.cmp(&a.topmost))
                .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
        });

        Ok(WindowManagerSnapshot {
            hidden_by_us_count: hidden_set.len(),
            windows,
            screen_width,
            screen_height,
        })
    }
    #[cfg(not(windows))]
    Ok(WindowManagerSnapshot {
        windows: Vec::new(),
        screen_width: 1920,
        screen_height: 1080,
        hidden_by_us_count: 0,
    })
}

pub fn control_window(input: &Value) -> AppResult<String> {
    let hwnd_val = input
        .get("hwnd")
        .and_then(Value::as_i64)
        .ok_or_else(|| AppError::InvalidInput("缺少窗口句柄 hwnd".into()))? as isize;
    let op = input
        .get("op")
        .and_then(Value::as_str)
        .ok_or_else(|| AppError::InvalidInput("缺少窗口操作 op".into()))?;

    #[cfg(windows)]
    {
        use std::ffi::c_void;
        use windows::Win32::Foundation::{COLORREF, HWND, RECT};
        use windows::Win32::UI::WindowsAndMessaging::{
            GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, IsWindow, SetForegroundWindow,
            SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, ShowWindow, GWL_EXSTYLE,
            GWL_STYLE, HWND_NOTOPMOST, HWND_TOPMOST, LWA_ALPHA, SM_CXSCREEN, SM_CYSCREEN,
            SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE,
            SW_RESTORE, SW_SHOW, WS_BORDER, WS_CAPTION, WS_DLGFRAME, WS_EX_LAYERED,
            WS_EX_TRANSPARENT, WS_THICKFRAME,
        };

        let hwnd = HWND(hwnd_val as *mut c_void);
        if !unsafe { IsWindow(hwnd).as_bool() } {
            let mut tr = tracker().lock();
            tr.hidden_by_us.remove(&hwnd_val);
            tr.borderless_saved.remove(&hwnd_val);
            return Err(AppError::InvalidInput("该窗口已关闭或不存在，请刷新列表".into()));
        }

        match op {
            "topmost" => {
                let enabled = input.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                let insert_after = if enabled { HWND_TOPMOST } else { HWND_NOTOPMOST };
                unsafe {
                    SetWindowPos(hwnd, insert_after, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)
                }
                .map_err(|e| AppError::System(format!("设置窗口置顶失败（若为管理员窗口需提权）: {e}")))?;
                Ok(if enabled { "已将窗口置顶" } else { "已取消窗口置顶" }.into())
            }
            "opacity" => {
                let pct = input
                    .get("opacityPct")
                    .and_then(Value::as_u64)
                    .unwrap_or(100)
                    .clamp(25, 100) as u8;
                let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
                let alpha = ((pct as u32 * 255 + 50) / 100).min(255) as u8;
                unsafe {
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, (ex | WS_EX_LAYERED.0) as isize);
                    SetLayeredWindowAttributes(hwnd, COLORREF(0), alpha, LWA_ALPHA)
                }
                .map_err(|e| AppError::System(format!("调整透明度失败: {e}")))?;
                Ok(format!("已将窗口不透明度设为 {pct}%"))
            }
            "click_through" => {
                let enabled = input.get("enabled").and_then(Value::as_bool).unwrap_or(false);
                let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
                let next = if enabled {
                    ex | WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0
                } else {
                    ex & !WS_EX_TRANSPARENT.0
                };
                unsafe {
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next as isize);
                    if enabled {
                        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 220, LWA_ALPHA);
                    }
                    let _ = SetWindowPos(
                        hwnd,
                        HWND::default(),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED | SWP_NOACTIVATE,
                    );
                }
                Ok(if enabled {
                    "已开启鼠标穿透（可随时在本页点击关闭恢复交互）"
                } else {
                    "已关闭鼠标穿透"
                }
                .into())
            }
            "center" => {
                let _ = unsafe { ShowWindow(hwnd, SW_RESTORE) };
                let mut rect = RECT::default();
                let _ = unsafe { GetWindowRect(hwnd, &mut rect) };
                let w = (rect.right - rect.left).max(200);
                let h = (rect.bottom - rect.top).max(150);
                let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) };
                let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) };
                let x = ((sw - w) / 2).max(0);
                let y = ((sh - h) / 2).max(0);
                unsafe { SetWindowPos(hwnd, HWND::default(), x, y, w, h, SWP_NOZORDER) }
                    .map_err(|e| AppError::System(format!("居中窗口失败: {e}")))?;
                Ok("已将窗口居中显示".into())
            }
            "resize" => {
                let w = input
                    .get("width")
                    .and_then(Value::as_i64)
                    .unwrap_or(1280)
                    .clamp(320, 7680) as i32;
                let h = input
                    .get("height")
                    .and_then(Value::as_i64)
                    .unwrap_or(720)
                    .clamp(240, 4320) as i32;
                let _ = unsafe { ShowWindow(hwnd, SW_RESTORE) };
                let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) };
                let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) };
                let x = ((sw - w) / 2).max(0);
                let y = ((sh - h) / 2).max(0);
                unsafe { SetWindowPos(hwnd, HWND::default(), x, y, w, h, SWP_NOZORDER) }
                    .map_err(|e| AppError::System(format!("调整窗口尺寸失败: {e}")))?;
                Ok(format!("已调整窗口尺寸为 {w}×{h} 并居中"))
            }
            "borderless" => {
                let enabled = input.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                if enabled {
                    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) };
                    let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
                    let mut rect = RECT::default();
                    let _ = unsafe { GetWindowRect(hwnd, &mut rect) };
                    tracker().lock().borderless_saved.entry(hwnd_val).or_insert(
                        SavedWindowStyle {
                            style,
                            ex_style,
                            x: rect.left,
                            y: rect.top,
                            w: (rect.right - rect.left).max(400),
                            h: (rect.bottom - rect.top).max(300),
                        },
                    );
                    let mask = (WS_CAPTION.0 | WS_THICKFRAME.0 | WS_BORDER.0 | WS_DLGFRAME.0) as isize;
                    let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) };
                    let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) };
                    unsafe {
                        SetWindowLongPtrW(hwnd, GWL_STYLE, style & !mask);
                        let _ = SetWindowPos(
                            hwnd,
                            HWND::default(),
                            0,
                            0,
                            sw,
                            sh,
                            SWP_NOZORDER | SWP_FRAMECHANGED,
                        );
                    }
                    Ok("已切换为无边框全屏（可随时一键还原）".into())
                } else {
                    let saved = tracker().lock().borderless_saved.remove(&hwnd_val);
                    if let Some(s) = saved {
                        unsafe {
                            SetWindowLongPtrW(hwnd, GWL_STYLE, s.style);
                            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, s.ex_style);
                            let _ = SetWindowPos(
                                hwnd,
                                HWND::default(),
                                s.x,
                                s.y,
                                s.w,
                                s.h,
                                SWP_NOZORDER | SWP_FRAMECHANGED,
                            );
                        }
                        Ok("已还原窗口边框与尺寸".into())
                    } else {
                        Ok("该窗口未记录无边框前状态".into())
                    }
                }
            }
            "hide" => {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
                tracker().lock().hidden_by_us.insert(hwnd_val);
                Ok("已隐藏窗口（可在本页顶部随时恢复显示）".into())
            }
            "show" | "activate" => {
                let _ = unsafe { ShowWindow(hwnd, SW_SHOW) };
                let _ = unsafe { ShowWindow(hwnd, SW_RESTORE) };
                let _ = unsafe { SetForegroundWindow(hwnd) };
                tracker().lock().hidden_by_us.remove(&hwnd_val);
                Ok("已恢复并切到该窗口".into())
            }
            _ => Err(AppError::InvalidInput(format!("不支持的窗口操作: {op}"))),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd_val, op);
        Err(AppError::System("仅支持 Windows".into()))
    }
}

pub struct WindowControlAction;

impl ActionHandler for WindowControlAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "toolbox.window.control".into(),
            module: "toolbox".into(),
            title: "调整窗口状态".into(),
            description: "设置窗口置顶、透明度、尺寸居中、无边框全屏、鼠标穿透或隐藏/恢复".into(),
            risk: RiskLevel::Safe,
            requires_elevation: false,
            reversible: false,
        }
    }

    fn read_state(&self, _ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        Ok(json!({}))
    }

    fn preview(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let op = input.get("op").and_then(Value::as_str).unwrap_or("control");
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: self.spec().title,
            summary: format!("执行窗口操作: {op}"),
            requires_elevation: false,
            risk: RiskLevel::Safe,
            before: json!({}),
            after: input.clone(),
            changed: true,
        })
    }

    fn apply(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let msg = control_window(input)?;
        Ok((msg, input.clone(), false))
    }
}

// ==================== External Green Tools Launcher ====================

pub fn list_external_tools(store: &Store) -> Vec<ExternalToolEntry> {
    let mut list: Vec<ExternalToolEntry> = store
        .get_kv(EXTERNAL_TOOLS_KEY)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    for t in &mut list {
        let exp = win_util::expand_env_vars(&t.exe_path);
        t.exists = Path::new(&exp).is_file();
    }
    list
}

pub fn inspect_exe_meta(path: &str) -> ExeMetaPreview {
    let clean = path.trim().trim_matches('"');
    let expanded = win_util::expand_env_vars(clean);
    let p = Path::new(&expanded);
    let exists = p.is_file();
    let stem = p
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("外部工具")
        .to_string();
    let info = if exists {
        win_util::read_exe_version_info(&expanded)
    } else {
        win_util::ExeVersionInfo::default()
    };
    let suggested_name = info
        .product_name
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(stem);
    let description = info
        .file_description
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "用户自定义收录的便携/绿色工具".into());
    ExeMetaPreview {
        path: expanded,
        suggested_name,
        description,
        publisher: info.company_name.filter(|s| !s.trim().is_empty()),
        exists,
    }
}

pub struct ExtToolSaveAction;

impl ActionHandler for ExtToolSaveAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "toolbox.ext_tool.save".into(),
            module: "toolbox".into(),
            title: "保存外部绿色工具".into(),
            description: "将本机已有的绿色工具/常用软件收录进统一工具箱，支持全局搜索和一键启动".into(),
            risk: RiskLevel::Safe,
            requires_elevation: false,
            reversible: true,
        }
    }

    fn read_state(&self, ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        Ok(json!({ "tools": list_external_tools(ctx.store) }))
    }

    fn preview(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let name = input
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AppError::InvalidInput("请输入工具名称".into()))?;
        let exe_path = input
            .get("exePath")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AppError::InvalidInput("请选择或输入程序路径".into()))?;
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: self.spec().title,
            summary: format!("收录外部工具「{name}」"),
            requires_elevation: false,
            risk: RiskLevel::Safe,
            before: json!({ "tools": list_external_tools(ctx.store) }),
            after: json!({ "name": name, "exePath": exe_path }),
            changed: true,
        })
    }

    fn apply(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let name = input
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AppError::InvalidInput("请输入工具名称".into()))?
            .to_string();
        let exe_path = input
            .get("exePath")
            .and_then(Value::as_str)
            .map(|s| s.trim().trim_matches('"'))
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AppError::InvalidInput("请选择或输入程序路径".into()))?
            .to_string();
        let meta = inspect_exe_meta(&exe_path);
        let id = input
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("ext_{}", Uuid::new_v4().simple()));
        let category = input
            .get("category")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("常用工具")
            .to_string();
        let description = input
            .get("description")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or(meta.description);
        let args = input
            .get("args")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let working_dir = input
            .get("workingDir")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let run_as_admin = input
            .get("runAsAdmin")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let entry = ExternalToolEntry {
            id: id.clone(),
            name: name.clone(),
            category,
            description,
            exe_path,
            args,
            working_dir,
            run_as_admin,
            exists: meta.exists,
            publisher: meta.publisher,
        };

        let mut list = list_external_tools(ctx.store);
        if let Some(slot) = list.iter_mut().find(|t| t.id == id) {
            *slot = entry;
        } else {
            list.push(entry);
        }
        ctx.store
            .set_kv(EXTERNAL_TOOLS_KEY, &serde_json::to_string(&list)?)?;
        Ok((
            format!("已保存外部工具「{name}」"),
            json!({ "id": id, "name": name }),
            false,
        ))
    }

    fn rollback(
        &self,
        snapshot: &Value,
        ctx: &ExecutionContext<'_>,
    ) -> AppResult<(String, Value, bool)> {
        let prev: Vec<ExternalToolEntry> = serde_json::from_value(
            snapshot.get("tools").cloned().unwrap_or_else(|| json!([])),
        )?;
        ctx.store
            .set_kv(EXTERNAL_TOOLS_KEY, &serde_json::to_string(&prev)?)?;
        Ok(("已还原外部工具列表".into(), json!({ "count": prev.len() }), false))
    }
}

pub struct ExtToolDeleteAction;

impl ActionHandler for ExtToolDeleteAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "toolbox.ext_tool.delete".into(),
            module: "toolbox".into(),
            title: "移除外部工具收录".into(),
            description: "仅从工具箱卡片移除，不会删除磁盘上的原程序文件".into(),
            risk: RiskLevel::Safe,
            requires_elevation: false,
            reversible: true,
        }
    }

    fn read_state(&self, ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        Ok(json!({ "tools": list_external_tools(ctx.store) }))
    }

    fn preview(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let id = input
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::InvalidInput("缺少工具 id".into()))?;
        let cur = list_external_tools(ctx.store);
        let found = cur.iter().find(|t| t.id == id);
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: self.spec().title,
            summary: format!(
                "从工具箱移除「{}」（不删除原文件）",
                found.map(|t| t.name.as_str()).unwrap_or(id)
            ),
            requires_elevation: false,
            risk: RiskLevel::Safe,
            before: json!({ "tools": cur }),
            after: json!({ "deletedId": id }),
            changed: found.is_some(),
        })
    }

    fn apply(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let id = input
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::InvalidInput("缺少工具 id".into()))?;
        let mut cur = list_external_tools(ctx.store);
        let name = cur
            .iter()
            .find(|t| t.id == id)
            .map(|t| t.name.clone())
            .unwrap_or_else(|| id.to_string());
        cur.retain(|t| t.id != id);
        ctx.store
            .set_kv(EXTERNAL_TOOLS_KEY, &serde_json::to_string(&cur)?)?;
        Ok((format!("已移除工具卡片「{name}」"), json!({ "id": id }), false))
    }

    fn rollback(
        &self,
        snapshot: &Value,
        ctx: &ExecutionContext<'_>,
    ) -> AppResult<(String, Value, bool)> {
        let prev: Vec<ExternalToolEntry> = serde_json::from_value(
            snapshot.get("tools").cloned().unwrap_or_else(|| json!([])),
        )?;
        ctx.store
            .set_kv(EXTERNAL_TOOLS_KEY, &serde_json::to_string(&prev)?)?;
        Ok(("已恢复被移除的外部工具".into(), json!({ "count": prev.len() }), false))
    }
}

pub fn launch_registered_tool(store: &Store, id: &str, force_admin: Option<bool>) -> AppResult<String> {
    let list = list_external_tools(store);
    let tool = list
        .into_iter()
        .find(|t| t.id == id)
        .ok_or_else(|| AppError::InvalidInput("未找到指定的外部工具".into()))?;
    let admin = force_admin.unwrap_or(tool.run_as_admin);
    win_util::launch_external_exe(
        &tool.exe_path,
        &tool.args,
        if tool.working_dir.is_empty() {
            None
        } else {
            Some(&tool.working_dir)
        },
        admin,
    )?;
    Ok(tool.name)
}

// ==================== Favorites, Recent History & Config Backup ====================

pub fn list_favorites(store: &Store) -> Vec<FavoriteItem> {
    store
        .get_kv(FAVORITES_KEY)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

pub fn save_favorites(store: &Store, items: Vec<FavoriteItem>) -> AppResult<Vec<FavoriteItem>> {
    if items.len() > 64 {
        return Err(AppError::InvalidInput("收藏数量不能超过 64 项".into()));
    }
    store.set_kv(FAVORITES_KEY, &serde_json::to_string(&items)?)?;
    Ok(items)
}

const VALID_DASHBOARD_WIDGET_KINDS: &[&str] = &[
    "ext_tool",
    "ext_tools_group",
    "sub_tool",
    "native_tool",
    "peripheral_battery",
    "proxy_traffic",
    "cursor_guard",
    "quick_tools",
    "all_disks",
    "power_actions",
    "system_brief",
    "favorites_grid",
    "note",
];

const VALID_DASHBOARD_WIDGET_SIZES: &[&str] = &["sm", "md", "lg"];

const VALID_DASHBOARD_WIDGET_ACCENTS: &[&str] = &[
    "auto", "blue", "green", "purple", "amber", "teal", "rose",
];

const MAX_DASHBOARD_WIDGETS: usize = 48;

fn cap_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

fn normalize_dashboard_layout(mut cfg: DashboardLayoutConfig) -> DashboardLayoutConfig {
    let known = default_dashboard_section_order();
    let mut order = Vec::with_capacity(known.len());
    for sec in cfg.section_order.drain(..) {
        let s = sec.trim();
        if known.iter().any(|k| k == s) && !order.iter().any(|o| o == s) {
            order.push(s.to_string());
        }
    }
    for k in &known {
        if !order.iter().any(|o| o == k) {
            order.push(k.clone());
        }
    }

    let mut hidden = Vec::new();
    for sec in cfg.hidden_sections.drain(..) {
        let s = sec.trim();
        if known.iter().any(|k| k == s) && !hidden.iter().any(|h| h == s) {
            hidden.push(s.to_string());
        }
    }

    let mut seen_ids = std::collections::HashSet::new();
    let mut widgets = Vec::with_capacity(cfg.widgets.len().min(MAX_DASHBOARD_WIDGETS));
    for w in cfg.widgets.into_iter().take(MAX_DASHBOARD_WIDGETS) {
        let kind = w.kind.trim().to_string();
        if !VALID_DASHBOARD_WIDGET_KINDS.contains(&kind.as_str()) {
            continue;
        }
        let mut id = cap_chars(w.id.trim(), 64);
        if id.is_empty() || !seen_ids.insert(id.clone()) {
            id = format!("dw_{}", Uuid::new_v4().simple());
            seen_ids.insert(id.clone());
        }
        let target = cap_chars(w.target.trim(), 160);
        let size = if VALID_DASHBOARD_WIDGET_SIZES.contains(&w.size.trim()) {
            w.size.trim().to_string()
        } else {
            "sm".into()
        };
        let accent = if VALID_DASHBOARD_WIDGET_ACCENTS.contains(&w.accent.trim()) {
            w.accent.trim().to_string()
        } else {
            "auto".into()
        };
        let custom_title = w
            .custom_title
            .map(|t| cap_chars(t.trim(), 60))
            .filter(|t| !t.is_empty());
        let note_text = w
            .note_text
            .map(|t| cap_chars(t.trim_end(), 2000))
            .filter(|t| !t.trim().is_empty() || kind == "note");
        widgets.push(DashboardWidgetItem {
            id,
            kind,
            target,
            size,
            accent,
            custom_title,
            note_text,
        });
    }

    DashboardLayoutConfig {
        section_order: order,
        hidden_sections: hidden,
        widgets,
    }
}

pub fn get_dashboard_layout(store: &Store) -> DashboardLayoutConfig {
    let raw: DashboardLayoutConfig = store
        .get_kv(DASHBOARD_LAYOUT_KEY)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    normalize_dashboard_layout(raw)
}

pub fn save_dashboard_layout(
    store: &Store,
    layout: DashboardLayoutConfig,
) -> AppResult<DashboardLayoutConfig> {
    if layout.widgets.len() > MAX_DASHBOARD_WIDGETS {
        return Err(AppError::InvalidInput(format!(
            "首页自定义组件数量不能超过 {MAX_DASHBOARD_WIDGETS} 项"
        )));
    }
    let normalized = normalize_dashboard_layout(layout);
    store.set_kv(DASHBOARD_LAYOUT_KEY, &serde_json::to_string(&normalized)?)?;
    Ok(normalized)
}

pub fn list_history(store: &Store) -> Vec<HistoryItem> {
    store
        .get_kv(HISTORY_KEY)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

pub fn record_history(
    store: &Store,
    route: &str,
    tab: Option<&str>,
    label: &str,
) -> AppResult<Vec<HistoryItem>> {
    if route == "overview" && tab.is_none() {
        return Ok(list_history(store));
    }
    let mut items = list_history(store);
    items.retain(|h| !(h.route == route && h.tab.as_deref() == tab));
    items.insert(
        0,
        HistoryItem {
            route: route.to_string(),
            tab: tab.map(str::to_string),
            label: label.to_string(),
            visited_at: Utc::now().to_rfc3339(),
        },
    );
    items.truncate(8);
    store.set_kv(HISTORY_KEY, &serde_json::to_string(&items)?)?;
    Ok(items)
}

const BACKUP_KV_KEYS: &[&str] = &[
    FAVORITES_KEY,
    EXTERNAL_TOOLS_KEY,
    DASHBOARD_LAYOUT_KEY,
    ECOQOS_WHITELIST_KEY,
    "wol_saved_targets",
    "display_layout_presets",
    crate::core::mem_guard::MEMORY_GUARD_CONFIG_KEY,
    crate::core::float_ball::FLOAT_BALL_CONFIG_KEY,
    crate::core::ip_guard::IP_GUARD_CONFIG_KEY,
];

pub fn export_config_bundle(store: &Store) -> AppResult<String> {
    let settings = store.get_settings()?;
    let profiles = store.list_custom_profiles()?;
    let mut kv = serde_json::Map::new();
    for &key in BACKUP_KV_KEYS {
        if let Some(raw) = store.get_kv(key)? {
            if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                kv.insert(key.to_string(), val);
            }
        }
    }
    let bundle = json!({
        "schema": "windeck-config-v1",
        "exportedAt": Utc::now().to_rfc3339(),
        "settings": settings,
        "customProfiles": profiles,
        "kv": kv,
    });
    Ok(serde_json::to_string_pretty(&bundle)?)
}

pub fn import_config_bundle(store: &Store, raw_json: &str) -> AppResult<ConfigImportSummary> {
    if raw_json.len() > 2 * 1024 * 1024 {
        return Err(AppError::InvalidInput("配置文件超过 2 MB 上限".into()));
    }
    let val: Value = serde_json::from_str(raw_json)
        .map_err(|e| AppError::InvalidInput(format!("JSON 格式无效: {e}")))?;
    let schema = val.get("schema").and_then(Value::as_str).unwrap_or("");
    if schema != "windeck-config-v1" && schema != "pc-control-config-v1" {
        return Err(AppError::InvalidInput(
            "不是有效的 WinDeck 配置备份文件（缺少 schema: windeck-config-v1）".into(),
        ));
    }

    let mut imported_keys = Vec::new();
    if let Some(s_val) = val.get("settings") {
        let settings: AppSettings = serde_json::from_value(s_val.clone())
            .map_err(|e| AppError::InvalidInput(format!("settings 字段无效: {e}")))?;
        store.save_settings(settings)?;
        imported_keys.push("应用设置".into());
    }

    let mut profiles_count = 0usize;
    if let Some(p_arr) = val.get("customProfiles").and_then(Value::as_array) {
        if p_arr.len() > 64 {
            return Err(AppError::InvalidInput("自定义场景数量超过 64 上限".into()));
        }
        for pv in p_arr {
            let prof: SceneProfile = serde_json::from_value(pv.clone())
                .map_err(|e| AppError::InvalidInput(format!("场景配置无效: {e}")))?;
            store.upsert_custom_profile(prof)?;
            profiles_count += 1;
        }
        if profiles_count > 0 {
            imported_keys.push(format!("自定义场景 ({profiles_count})"));
        }
    }

    if let Some(kv_obj) = val.get("kv").and_then(Value::as_object) {
        for &allowed in BACKUP_KV_KEYS {
            if let Some(v) = kv_obj.get(allowed) {
                store.set_kv(allowed, &serde_json::to_string(v)?)?;
                let label = match allowed {
                    FAVORITES_KEY => "常用收藏",
                    EXTERNAL_TOOLS_KEY => "外部绿色工具",
                    DASHBOARD_LAYOUT_KEY => "首页自定义组件与布局",
                    ECOQOS_WHITELIST_KEY => "效率模式白名单",
                    "wol_saved_targets" => "WOL 唤醒目标",
                    "display_layout_presets" => "显示器布局预设",
                    crate::core::mem_guard::MEMORY_GUARD_CONFIG_KEY => "内存监控与自动释放规则",
                    crate::core::float_ball::FLOAT_BALL_CONFIG_KEY => "桌面状态悬浮球配置",
                    crate::core::ip_guard::IP_GUARD_CONFIG_KEY => "IP 变更监控规则",
                    _ => allowed,
                };
                imported_keys.push(label.into());
            }
        }
    }

    let message = format!("配置导入完成：{}", imported_keys.join("、"));
    Ok(ConfigImportSummary {
        imported_keys,
        profiles_count,
        message,
    })
}

pub struct ConfigImportAction;

impl ActionHandler for ConfigImportAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "settings.config.import".into(),
            module: "settings".into(),
            title: "导入 WinDeck 配置备份".into(),
            description: "还原设置、常用收藏、外部工具、场景方案、WOL 目标与显示预设（支持一键回滚）".into(),
            risk: RiskLevel::Elevated,
            requires_elevation: false,
            reversible: true,
        }
    }

    fn read_state(&self, ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        let cur = export_config_bundle(ctx.store)?;
        Ok(json!({ "bundleJson": cur }))
    }

    fn preview(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let raw = input
            .get("bundleJson")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::InvalidInput("缺少 bundleJson 内容".into()))?;
        let val: Value = serde_json::from_str(raw)
            .map_err(|e| AppError::InvalidInput(format!("JSON 格式无效: {e}")))?;
        let schema = val.get("schema").and_then(Value::as_str).unwrap_or("");
        if schema != "windeck-config-v1" && schema != "pc-control-config-v1" {
            return Err(AppError::InvalidInput("不是有效的 WinDeck 配置备份文件".into()));
        }
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: self.spec().title,
            summary: "导入 JSON 配置备份并覆盖对应条目（自动备份当前配置以便回滚）".into(),
            requires_elevation: false,
            risk: RiskLevel::Elevated,
            before: json!({ "hasBackup": true }),
            after: json!({ "exportedAt": val.get("exportedAt") }),
            changed: true,
        })
    }

    fn apply(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let raw = input
            .get("bundleJson")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::InvalidInput("缺少 bundleJson 内容".into()))?;
        let summary = import_config_bundle(ctx.store, raw)?;
        Ok((summary.message.clone(), serde_json::to_value(summary)?, false))
    }

    fn rollback(
        &self,
        snapshot: &Value,
        ctx: &ExecutionContext<'_>,
    ) -> AppResult<(String, Value, bool)> {
        let prev = snapshot
            .get("bundleJson")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::RollbackUnavailable("快照缺少原配置内容".into()))?;
        let summary = import_config_bundle(ctx.store, prev)?;
        Ok(("已回滚至导入前的全部配置".into(), serde_json::to_value(summary)?, false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_export_and_import_roundtrip() {
        let store = Store::open_in_memory().unwrap();
        save_favorites(
            &store,
            vec![FavoriteItem {
                id: "power".into(),
                route: "power".into(),
                tab: None,
                label: "性能与省电".into(),
                desc: "desc".into(),
            }],
        )
        .unwrap();
        save_dashboard_layout(
            &store,
            DashboardLayoutConfig {
                section_order: vec!["widgets".into(), "telemetry".into()],
                hidden_sections: vec!["recent".into()],
                widgets: vec![DashboardWidgetItem {
                    id: "w1".into(),
                    kind: "ext_tool".into(),
                    target: "ext_123".into(),
                    size: "md".into(),
                    accent: "teal".into(),
                    custom_title: Some("绿色工具".into()),
                    note_text: None,
                }],
            },
        )
        .unwrap();
        let exported = export_config_bundle(&store).unwrap();

        let store2 = Store::open_in_memory().unwrap();
        let sum = import_config_bundle(&store2, &exported).unwrap();
        assert!(!sum.imported_keys.is_empty());
        assert_eq!(list_favorites(&store2).len(), 1);
        assert_eq!(list_favorites(&store2)[0].route, "power");
        let restored = get_dashboard_layout(&store2);
        assert_eq!(restored.section_order[0], "widgets");
        assert_eq!(restored.hidden_sections, vec!["recent".to_string()]);
        assert_eq!(restored.widgets.len(), 1);
        assert_eq!(restored.widgets[0].target, "ext_123");

        assert!(import_config_bundle(&store2, r#"{"schema":"wrong"}"#).is_err());
    }

    #[test]
    fn dashboard_layout_defaults_and_normalization() {
        let store = Store::open_in_memory().unwrap();
        let def = get_dashboard_layout(&store);
        assert_eq!(def.section_order, default_dashboard_section_order());
        assert!(def.hidden_sections.is_empty());
        assert!(def.widgets.is_empty());

        // Partial legacy JSON deserializes cleanly via #[serde(default)]
        store.set_kv(DASHBOARD_LAYOUT_KEY, "{}").unwrap();
        let legacy = get_dashboard_layout(&store);
        assert_eq!(legacy.section_order, default_dashboard_section_order());

        // Normalization strips unknown kinds/sections, deduplicates ids, repairs sizes/accents
        let saved = save_dashboard_layout(
            &store,
            DashboardLayoutConfig {
                section_order: vec!["widgets".into(), "bogus".into(), "widgets".into()],
                hidden_sections: vec!["keep_awake".into(), "bogus".into()],
                widgets: vec![
                    DashboardWidgetItem {
                        id: "dup".into(),
                        kind: "ext_tool".into(),
                        target: "ext_a".into(),
                        size: "xl".into(),
                        accent: "neon".into(),
                        custom_title: Some("  测试工具  ".into()),
                        note_text: None,
                    },
                    DashboardWidgetItem {
                        id: "dup".into(),
                        kind: "note".into(),
                        target: String::new(),
                        size: "lg".into(),
                        accent: "amber".into(),
                        custom_title: Some("便签".into()),
                        note_text: Some("第一行\n第二行".into()),
                    },
                    DashboardWidgetItem {
                        id: "bad".into(),
                        kind: "unknown_kind".into(),
                        target: String::new(),
                        size: "sm".into(),
                        accent: "auto".into(),
                        custom_title: None,
                        note_text: None,
                    },
                ],
            },
        )
        .unwrap();
        assert_eq!(saved.section_order.len(), default_dashboard_section_order().len());
        assert_eq!(saved.section_order[0], "widgets");
        assert_eq!(saved.hidden_sections, vec!["keep_awake".to_string()]);
        assert_eq!(saved.widgets.len(), 2);
        assert_eq!(saved.widgets[0].size, "sm");
        assert_eq!(saved.widgets[0].accent, "auto");
        assert_eq!(saved.widgets[0].custom_title.as_deref(), Some("测试工具"));
        assert_ne!(saved.widgets[0].id, saved.widgets[1].id);
        assert_eq!(saved.widgets[1].size, "lg");

        // Enforce upper bound
        let too_many = (0..=MAX_DASHBOARD_WIDGETS)
            .map(|i| DashboardWidgetItem {
                id: format!("w_{i}"),
                kind: "note".into(),
                target: String::new(),
                size: "sm".into(),
                accent: "auto".into(),
                custom_title: None,
                note_text: None,
            })
            .collect();
        assert!(save_dashboard_layout(
            &store,
            DashboardLayoutConfig {
                widgets: too_many,
                ..Default::default()
            }
        )
        .is_err());
    }
}
