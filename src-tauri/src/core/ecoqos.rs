use std::collections::{HashMap, HashSet};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Duration;

use serde_json::{json, Value};

use crate::core::actions::{ActionHandler, ExecutionContext};
use crate::core::error::{AppError, AppResult};
use crate::core::store::Store;
use crate::core::types::{
    ActionPreview, ActionSpec, EcoQosProcessItem, EcoQosSnapshot, ElevatedCommand, RiskLevel,
};
use crate::core::win_util::{self, is_protected_process_name};

pub const ECOQOS_WHITELIST_KEY: &str = "ecoqos_whitelist";
pub const ECOQOS_AUTO_KEY: &str = "ecoqos_auto_enabled";

const DEFAULT_WHITELIST: &[&str] = &[
    "explorer.exe",
    "dwm.exe",
    "audiodg.exe",
    "taskmgr.exe",
    "searchhost.exe",
    "startmenuexperiencehost.exe",
    "shellexperiencehost.exe",
    "textinputhost.exe",
    "ctfmon.exe",
    "obs64.exe",
    "obs32.exe",
    "cloudmusic.exe",
    "qqmusic.exe",
    "spotify.exe",
    "foobar2000.exe",
    "potplayermini64.exe",
    "clash-verge.exe",
    "mihomo.exe",
    "v2rayn.exe",
    "sunloginclient.exe",
    "gameviewer.exe",
    "magpie.exe",
    "losslessscaling.exe",
    "todesk.exe",
    "parsec.exe",
    "rustdesk.exe",
    "snipaste.exe",
    "everything.exe",
    "windeck.exe",
    "pc-control.exe",
];

struct EcoQosState {
    enabled: bool,
    whitelist: Vec<String>,
    /// PIDs currently set to EcoQoS by us (both manual & auto).
    throttled_pids: HashSet<u32>,
    /// Manually pinned PIDs (`pid -> true` stay throttled even if auto is off).
    manual_pids: HashSet<u32>,
    worker_started: bool,
}

static STATE: OnceLock<(Mutex<EcoQosState>, Condvar)> = OnceLock::new();

fn shared() -> &'static (Mutex<EcoQosState>, Condvar) {
    STATE.get_or_init(|| {
        (
            Mutex::new(EcoQosState {
                enabled: false,
                whitelist: DEFAULT_WHITELIST.iter().map(|s| s.to_string()).collect(),
                throttled_pids: HashSet::new(),
                manual_pids: HashSet::new(),
                worker_started: false,
            }),
            Condvar::new(),
        )
    })
}

pub fn load_whitelist(store: &Store) -> Vec<String> {
    match store.get_kv(ECOQOS_WHITELIST_KEY) {
        Ok(Some(raw)) => serde_json::from_str::<Vec<String>>(&raw)
            .ok()
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| DEFAULT_WHITELIST.iter().map(|s| s.to_string()).collect()),
        _ => DEFAULT_WHITELIST.iter().map(|s| s.to_string()).collect(),
    }
}

pub fn save_whitelist_kv(store: &Store, list: &[String]) -> AppResult<Vec<String>> {
    let mut seen = HashSet::new();
    let mut clean = Vec::new();
    for item in list {
        let s = item.trim().to_ascii_lowercase();
        if s.is_empty() || s.len() > 128 {
            continue;
        }
        if s.chars().any(|c| c.is_control() || matches!(c, '\\' | '/' | ':' | '*')) {
            return Err(AppError::InvalidInput(format!("非法进程白名单项: {item}")));
        }
        if seen.insert(s.clone()) {
            clean.push(s);
        }
    }
    store.set_kv(ECOQOS_WHITELIST_KEY, &serde_json::to_string(&clean)?)?;
    let (lock, _) = shared();
    if let Ok(mut guard) = lock.lock() {
        guard.whitelist = clean.clone();
    }
    Ok(clean)
}

pub fn is_auto_enabled() -> bool {
    let (lock, _) = shared();
    lock.lock().map(|g| g.enabled).unwrap_or(false)
}

/// Applies or removes Windows 11 EcoQoS (`PROCESS_POWER_THROTTLING_EXECUTION_SPEED`) on `pid`.
pub fn set_process_ecoqos_direct(pid: u32, enabled: bool) -> AppResult<()> {
    if pid <= 4 || pid == std::process::id() {
        return Err(AppError::InvalidInput("不能对系统核心或本程序自身应用节流".into()));
    }
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        use std::mem::size_of;
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{
            OpenProcess, ProcessPowerThrottling, SetPriorityClass, SetProcessInformation,
            IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
            PROCESS_SET_INFORMATION,
        };

        let handle = unsafe { OpenProcess(PROCESS_SET_INFORMATION, false, pid) }.map_err(|e| {
            let code = e.code().0 as u32 & 0xFFFF;
            if code == 5 {
                AppError::ElevationRequired(format!("调整进程 PID {pid} 的效率模式需要管理员权限"))
            } else {
                AppError::System(format!("无法打开进程 PID {pid}: {e}"))
            }
        })?;

        let state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: if enabled {
                PROCESS_POWER_THROTTLING_EXECUTION_SPEED
            } else {
                0
            },
            StateMask: if enabled {
                PROCESS_POWER_THROTTLING_EXECUTION_SPEED
            } else {
                0
            },
        };

        let res = unsafe {
            SetProcessInformation(
                handle,
                ProcessPowerThrottling,
                (&state as *const PROCESS_POWER_THROTTLING_STATE).cast::<c_void>(),
                size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
            )
        };
        if res.is_ok() {
            let prio = if enabled {
                IDLE_PRIORITY_CLASS
            } else {
                NORMAL_PRIORITY_CLASS
            };
            let _ = unsafe { SetPriorityClass(handle, prio) };
        }
        unsafe {
            let _ = CloseHandle(handle);
        }
        res.map_err(|e| AppError::System(format!("设置 EcoQoS 失败: {e}")))?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (pid, enabled);
        Err(AppError::System("仅支持 Windows".into()))
    }
}

fn foreground_pid() -> Option<u32> {
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{
            GetForegroundWindow, GetWindowThreadProcessId,
        };
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.0.is_null() {
            return None;
        }
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        if pid > 0 {
            Some(pid)
        } else {
            None
        }
    }
    #[cfg(not(windows))]
    None
}

fn ensure_worker_thread() {
    let (lock, cvar) = shared();
    let mut guard = match lock.lock() {
        Ok(g) => g,
        Err(_) => return,
    };
    if guard.worker_started {
        return;
    }
    guard.worker_started = true;
    drop(guard);

    let _ = std::thread::Builder::new()
        .name("pccontrol-ecoqos".into())
        .spawn(move || loop {
            let (enabled, whitelist, prev_throttled, manual) = {
                let mut g = match lock.lock() {
                    Ok(g) => g,
                    Err(_) => return,
                };
                // Park completely when disabled -> zero CPU & zero wakeups!
                while !g.enabled {
                    g = match cvar.wait(g) {
                        Ok(g) => g,
                        Err(_) => return,
                    };
                }
                (
                    g.enabled,
                    g.whitelist.clone(),
                    g.throttled_pids.clone(),
                    g.manual_pids.clone(),
                )
            };

            if !enabled {
                continue;
            }

            let fg = foreground_pid();
            let self_pid = std::process::id();
            let wl_set: HashSet<String> = whitelist
                .iter()
                .map(|s| s.trim().to_ascii_lowercase())
                .collect();
            let procs = win_util::list_processes_basic(false);
            let alive: HashSet<u32> = procs.iter().map(|p| p.pid).collect();
            let mut next_throttled: HashSet<u32> = prev_throttled
                .into_iter()
                .filter(|pid| alive.contains(pid))
                .collect();

            for p in procs {
                if p.pid <= 4 || p.pid == self_pid {
                    continue;
                }
                let lower = p.name.to_ascii_lowercase();
                let is_fg = fg == Some(p.pid);
                let skip = is_protected_process_name(&lower) || wl_set.contains(&lower);

                if is_fg || skip {
                    if next_throttled.contains(&p.pid) && !manual.contains(&p.pid) {
                        let _ = set_process_ecoqos_direct(p.pid, false);
                        next_throttled.remove(&p.pid);
                    }
                    continue;
                }

                if !next_throttled.contains(&p.pid) && set_process_ecoqos_direct(p.pid, true).is_ok()
                {
                    next_throttled.insert(p.pid);
                }
            }

            if let Ok(mut g) = lock.lock() {
                if g.enabled {
                    g.throttled_pids = next_throttled;
                }
                let _ = cvar.wait_timeout(g, Duration::from_secs(2));
            }
        });
}

/// Switches automatic background EcoQoS throttling on or off.
/// Turning it off immediately restores every process throttled by the auto-watcher.
pub fn set_auto_enabled(store: &Store, enabled: bool) -> AppResult<usize> {
    let wl = load_whitelist(store);
    ensure_worker_thread();

    let (lock, cvar) = shared();
    let to_restore: Vec<u32> = {
        let mut g = lock
            .lock()
            .map_err(|_| AppError::System("EcoQoS 状态锁异常".into()))?;
        g.whitelist = wl;
        g.enabled = enabled;
        if !enabled {
            let manual = g.manual_pids.clone();
            let restore: Vec<u32> = g
                .throttled_pids
                .iter()
                .copied()
                .filter(|pid| !manual.contains(pid))
                .collect();
            g.throttled_pids.retain(|pid| manual.contains(pid));
            restore
        } else {
            Vec::new()
        }
    };

    let mut restored_count = 0usize;
    for pid in to_restore {
        if set_process_ecoqos_direct(pid, false).is_ok() {
            restored_count += 1;
        }
    }

    store.set_kv(ECOQOS_AUTO_KEY, if enabled { "true" } else { "false" })?;
    cvar.notify_all();
    Ok(restored_count)
}

pub fn get_ecoqos_snapshot(store: &Store) -> AppResult<EcoQosSnapshot> {
    let whitelist = load_whitelist(store);
    let wl_set: HashSet<String> = whitelist
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();
    let fg = foreground_pid();
    let (auto_enabled, throttled_set) = {
        let (lock, _) = shared();
        let g = lock
            .lock()
            .map_err(|_| AppError::System("EcoQoS 状态锁异常".into()))?;
        (g.enabled, g.throttled_pids.clone())
    };

    let mut procs = win_util::list_processes_basic(false);
    procs.sort_by(|a, b| b.working_set_bytes.cmp(&a.working_set_bytes));

    let pid_names: HashMap<u32, String> = procs.iter().map(|p| (p.pid, p.name.clone())).collect();
    let foreground_name = fg.and_then(|id| pid_names.get(&id).cloned());

    let mut items = Vec::new();
    for p in procs.into_iter().take(60) {
        if p.pid <= 4 {
            continue;
        }
        let lower = p.name.to_ascii_lowercase();
        let is_protected = is_protected_process_name(&lower);
        let whitelisted = wl_set.contains(&lower);
        let throttled = throttled_set.contains(&p.pid);
        let is_foreground = fg == Some(p.pid);
        items.push(EcoQosProcessItem {
            pid: p.pid,
            name: p.name,
            working_set_bytes: p.working_set_bytes,
            throttled,
            whitelisted,
            is_protected,
            is_foreground,
        });
    }

    Ok(EcoQosSnapshot {
        auto_enabled,
        foreground_pid: fg,
        foreground_name,
        throttled_count: throttled_set.len(),
        whitelist,
        processes: items,
    })
}

pub struct EcoQosToggleAutoAction;

impl ActionHandler for EcoQosToggleAutoAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "power.ecoqos.toggle_auto".into(),
            module: "power".into(),
            title: "开关后台自动节流（效率模式）".into(),
            description: "自动将非前台后台进程切至 Win11 EcoQoS 效率模式省电降温，前台保持满血；关闭时立即恢复".into(),
            risk: RiskLevel::Safe,
            requires_elevation: false,
            reversible: true,
        }
    }

    fn read_state(&self, _ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        Ok(json!({ "enabled": is_auto_enabled() }))
    }

    fn preview(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let enabled = input
            .get("enabled")
            .and_then(Value::as_bool)
            .ok_or_else(|| AppError::InvalidInput("缺少 enabled 布尔值".into()))?;
        let cur = is_auto_enabled();
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: self.spec().title,
            summary: if enabled {
                "开启后台进程自动节流（EcoQoS 效率模式）".into()
            } else {
                "关闭后台自动节流并立即恢复已节流进程".into()
            },
            requires_elevation: false,
            risk: RiskLevel::Safe,
            before: json!({ "enabled": cur }),
            after: json!({ "enabled": enabled }),
            changed: cur != enabled,
        })
    }

    fn apply(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let enabled = input
            .get("enabled")
            .and_then(Value::as_bool)
            .ok_or_else(|| AppError::InvalidInput("缺少 enabled 布尔值".into()))?;
        let restored = set_auto_enabled(ctx.store, enabled)?;
        let msg = if enabled {
            "已开启后台进程自动节流（前台与白名单进程保持满血）".into()
        } else {
            format!("已关闭后台自动节流，恢复 {restored} 个进程为正常调度")
        };
        Ok((msg, json!({ "enabled": enabled }), false))
    }

    fn rollback(
        &self,
        snapshot: &Value,
        ctx: &ExecutionContext<'_>,
    ) -> AppResult<(String, Value, bool)> {
        let prev = snapshot
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let _ = set_auto_enabled(ctx.store, prev)?;
        Ok((
            format!("已回滚后台自动节流状态为：{}", if prev { "开启" } else { "关闭" }),
            json!({ "enabled": prev }),
            false,
        ))
    }
}

pub struct EcoQosWhitelistSaveAction;

impl ActionHandler for EcoQosWhitelistSaveAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "power.ecoqos.whitelist.save".into(),
            module: "power".into(),
            title: "保存效率模式进程白名单".into(),
            description: "白名单内的进程（如音乐播放器、录屏、远程工具）即使在后台也不会被节流".into(),
            risk: RiskLevel::Safe,
            requires_elevation: false,
            reversible: true,
        }
    }

    fn read_state(&self, ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        Ok(json!({ "whitelist": load_whitelist(ctx.store) }))
    }

    fn preview(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let next: Vec<String> = serde_json::from_value(
            input
                .get("whitelist")
                .cloned()
                .ok_or_else(|| AppError::InvalidInput("缺少 whitelist 数组".into()))?,
        )?;
        let cur = load_whitelist(ctx.store);
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: self.spec().title,
            summary: format!("更新 EcoQoS 进程白名单（共 {} 项）", next.len()),
            requires_elevation: false,
            risk: RiskLevel::Safe,
            before: json!({ "whitelist": cur }),
            after: json!({ "whitelist": next }),
            changed: cur != next,
        })
    }

    fn apply(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let next: Vec<String> = serde_json::from_value(
            input
                .get("whitelist")
                .cloned()
                .ok_or_else(|| AppError::InvalidInput("缺少 whitelist 数组".into()))?,
        )?;
        let saved = save_whitelist_kv(ctx.store, &next)?;
        Ok((
            format!("已保存效率模式白名单（{} 个进程）", saved.len()),
            json!({ "whitelist": saved }),
            false,
        ))
    }

    fn rollback(
        &self,
        snapshot: &Value,
        ctx: &ExecutionContext<'_>,
    ) -> AppResult<(String, Value, bool)> {
        let prev: Vec<String> = serde_json::from_value(
            snapshot
                .get("whitelist")
                .cloned()
                .unwrap_or_else(|| json!([])),
        )?;
        let saved = save_whitelist_kv(ctx.store, &prev)?;
        Ok((
            format!("已还原效率模式白名单（{} 个进程）", saved.len()),
            json!({ "whitelist": saved }),
            false,
        ))
    }
}

pub struct EcoQosProcessSetAction;

impl ActionHandler for EcoQosProcessSetAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "power.ecoqos.process.set".into(),
            module: "power".into(),
            title: "设置单个进程效率模式".into(),
            description: "手动开启或关闭指定进程的 Win11 EcoQoS 节流".into(),
            risk: RiskLevel::Safe,
            requires_elevation: false,
            reversible: true,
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
        let enabled = input
            .get("enabled")
            .and_then(Value::as_bool)
            .ok_or_else(|| AppError::InvalidInput("缺少 enabled".into()))?;
        let name = input
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("进程")
            .to_string();
        if is_protected_process_name(&name) || pid <= 4 {
            return Err(AppError::InvalidInput(format!("受保护的系统进程 {name} 禁止手动节流")));
        }
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: self.spec().title,
            summary: format!(
                "{}进程 {} (PID {}) 的效率模式",
                if enabled { "开启" } else { "关闭" },
                name,
                pid
            ),
            requires_elevation: false,
            risk: RiskLevel::Safe,
            before: json!({ "pid": pid, "name": name, "enabled": !enabled }),
            after: json!({ "pid": pid, "name": name, "enabled": enabled }),
            changed: true,
        })
    }

    fn apply(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let pid = input
            .get("pid")
            .and_then(Value::as_u64)
            .ok_or_else(|| AppError::InvalidInput("缺少 pid".into()))? as u32;
        let enabled = input
            .get("enabled")
            .and_then(Value::as_bool)
            .ok_or_else(|| AppError::InvalidInput("缺少 enabled".into()))?;
        let name = input
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("进程")
            .to_string();
        if is_protected_process_name(&name) || pid <= 4 {
            return Err(AppError::InvalidInput(format!("受保护的系统进程 {name} 禁止手动节流")));
        }

        let used_elev = match set_process_ecoqos_direct(pid, enabled) {
            Ok(()) => false,
            Err(AppError::ElevationRequired(_)) => {
                ctx.elevated
                    .execute(ElevatedCommand::SetProcessEcoQos { pid, enabled })?;
                true
            }
            Err(e) => return Err(e),
        };

        let (lock, _) = shared();
        if let Ok(mut g) = lock.lock() {
            if enabled {
                g.throttled_pids.insert(pid);
                g.manual_pids.insert(pid);
            } else {
                g.throttled_pids.remove(&pid);
                g.manual_pids.remove(&pid);
            }
        }

        Ok((
            format!(
                "已{} {} (PID {}) 的效率模式",
                if enabled { "开启" } else { "关闭" },
                name,
                pid
            ),
            json!({ "pid": pid, "name": name, "enabled": enabled }),
            used_elev,
        ))
    }

    fn rollback(
        &self,
        snapshot: &Value,
        ctx: &ExecutionContext<'_>,
    ) -> AppResult<(String, Value, bool)> {
        let pid = snapshot
            .get("pid")
            .and_then(Value::as_u64)
            .ok_or_else(|| AppError::RollbackUnavailable("快照缺少 pid".into()))? as u32;
        let prev = snapshot
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let used_elev = match set_process_ecoqos_direct(pid, prev) {
            Ok(()) => false,
            Err(AppError::ElevationRequired(_)) => {
                ctx.elevated
                    .execute(ElevatedCommand::SetProcessEcoQos { pid, enabled: prev })?;
                true
            }
            Err(e) => return Err(e),
        };
        Ok((
            format!("已恢复 PID {pid} 效率模式为 {}", if prev { "开启" } else { "关闭" }),
            json!({ "pid": pid, "enabled": prev }),
            used_elev,
        ))
    }
}
