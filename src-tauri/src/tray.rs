use std::sync::atomic::Ordering;

use serde_json::json;
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::window::Color;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent, Wry};

use crate::core::system_info;
use crate::core::types::KeepAwakeMode;
use crate::core::win_util;
use crate::AppState;

/// Lean Chromium/WebView2 runtime flags: strips background telemetry, component updates,
/// extensions, translation, SmartScreen overhead, and media router when the UI window opens.
const LEAN_WEBVIEW2_ARGS: &str = "\
--disable-background-networking \
--disable-component-update \
--disable-default-apps \
--disable-domain-reliability \
--disable-extensions \
--disable-sync \
--disable-translate \
--metrics-recording-only \
--no-first-run \
--no-default-browser-check \
--disable-features=msSmartScreenProtection,Translate,OptimizationHints,MediaRouter,AutofillServerCommunication";

/// Trims SQLite WAL/page-cache and releases idle OS working-set pages (keeps tray resident tiny).
pub fn reclaim_idle_memory(app: &AppHandle) {
    let state = app.state::<AppState>();
    state.engine.store().shrink_memory();
    win_util::trim_process_memory();
}

fn prefers_light_window(theme: &str) -> bool {
    if theme == "light" {
        return true;
    }
    if theme == "dark" {
        return false;
    }
    #[cfg(windows)]
    {
        use crate::core::types::RegHive;
        win_util::reg::read_dword(
            RegHive::Hkcu,
            r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
            "AppsUseLightTheme",
            false,
        )
        .map(|v| v != 0)
        .unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub const MAIN_WINDOW_LABEL: &str = "main";
const TRAY_ID: &str = "windeck-tray";

pub struct TrayHandles {
    update_item: MenuItem<Wry>,
    awake_off: CheckMenuItem<Wry>,
    awake_sys: CheckMenuItem<Wry>,
    awake_disp: CheckMenuItem<Wry>,
    mem_monitor: CheckMenuItem<Wry>,
    cpu_guard: CheckMenuItem<Wry>,
    cursor_guard: CheckMenuItem<Wry>,
    ip_monitor: CheckMenuItem<Wry>,
    proxy_traffic: CheckMenuItem<Wry>,
    float_ball: CheckMenuItem<Wry>,
    last_tooltip: parking_lot::Mutex<String>,
    last_update_label: parking_lot::Mutex<String>,
}

impl TrayHandles {
    pub fn sync_keep_awake(&self, mode: KeepAwakeMode) {
        let _ = self.awake_off.set_checked(mode == KeepAwakeMode::Off);
        let _ = self.awake_sys.set_checked(mode == KeepAwakeMode::SystemOnly);
        let _ = self
            .awake_disp
            .set_checked(mode == KeepAwakeMode::SystemAndDisplay);
    }

    pub fn sync_mem_monitor(&self, enabled: bool) {
        let _ = self.mem_monitor.set_checked(enabled);
    }

    pub fn sync_cpu_guard(&self, enabled: bool) {
        let _ = self.cpu_guard.set_checked(enabled);
    }

    pub fn sync_cursor_guard(&self, enabled: bool) {
        let _ = self.cursor_guard.set_checked(enabled);
    }

    pub fn sync_ip_monitor(&self, enabled: bool) {
        let _ = self.ip_monitor.set_checked(enabled);
    }

    pub fn sync_proxy_traffic(&self, enabled: bool) {
        let _ = self.proxy_traffic.set_checked(enabled);
    }

    pub fn sync_float_ball(&self, enabled: bool) {
        let _ = self.float_ball.set_checked(enabled);
    }

    pub fn sync_update_status(&self, status: &crate::core::types::UpdateOverviewStatus) {
        let label = format_tray_update_label(status);
        let mut last = self.last_update_label.lock();
        if last.as_str() == label.as_str() {
            return;
        }
        *last = label.clone();
        drop(last);
        let _ = self.update_item.set_text(&label);
    }
}

fn format_tray_update_label(status: &crate::core::types::UpdateOverviewStatus) -> String {
    if !status.has_available_update {
        return "检查 WinDeck 更新".to_string();
    }
    let tag = status
        .latest
        .as_ref()
        .map(|l| l.latest_tag.as_str())
        .unwrap_or("新版");
    if status.is_staged_ready {
        if status.download.apply_mode.as_deref() == Some("nsis") {
            return format!("★ 安装已就绪更新 {tag}");
        }
        return format!("★ 重启更新到 {tag}（已就绪）");
    }
    if matches!(
        status.download.phase.as_str(),
        "fetching_checksum" | "downloading" | "verifying"
    ) {
        return format!("正在后台预下载 {tag}…");
    }
    format!("发现新版本 {tag}（点击更新）")
}

pub fn sync_tray_update_status(
    app: &AppHandle,
    status: &crate::core::types::UpdateOverviewStatus,
) {
    let state = app.state::<AppState>();
    let guard = state.tray.lock();
    if let Some(handles) = guard.as_ref() {
        handles.sync_update_status(status);
    }
}

/// Updates the system tray tooltip only when the formatted text actually changes.
pub fn update_tray_tooltip(app: &AppHandle, text: &str) {
    let state = app.state::<AppState>();
    let guard = state.tray.lock();
    let Some(handles) = guard.as_ref() else {
        return;
    };
    let mut last = handles.last_tooltip.lock();
    if last.as_str() == text {
        return;
    }
    *last = text.to_string();
    drop(last);
    drop(guard);
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let _ = tray.set_tooltip(Some(text));
    }
}

pub fn setup_tray(app: &AppHandle) -> tauri::Result<TrayHandles> {
    let initial_update = app.state::<AppState>().engine.get_update_overview();
    let initial_update_label = format_tray_update_label(&initial_update);

    let open_item = MenuItem::with_id(app, "open", "打开控制中心", true, None::<&str>)?;
    let update_item = MenuItem::with_id(
        app,
        "update_action",
        &initial_update_label,
        true,
        None::<&str>,
    )?;
    let release_item = MenuItem::with_id(
        app,
        "release_window",
        "转入纯托盘（释放窗口内存）",
        true,
        None::<&str>,
    )?;
    let sep1 = PredefinedMenuItem::separator(app)?;

    let awake_off = CheckMenuItem::with_id(
        app,
        "awake_off",
        "防休眠：关闭",
        true,
        true,
        None::<&str>,
    )?;
    let awake_sys = CheckMenuItem::with_id(
        app,
        "awake_sys",
        "防休眠：保持系统唤醒（允许熄屏）",
        true,
        false,
        None::<&str>,
    )?;
    let awake_disp = CheckMenuItem::with_id(
        app,
        "awake_disp",
        "防休眠：保持系统与屏幕常亮",
        true,
        false,
        None::<&str>,
    )?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let scene_daily = MenuItem::with_id(app, "scene_daily", "场景：日常办公", true, None::<&str>)?;
    let scene_gaming = MenuItem::with_id(app, "scene_gaming", "场景：游戏全力", true, None::<&str>)?;
    let scene_remote = MenuItem::with_id(app, "scene_remote", "场景：远程无人值守", true, None::<&str>)?;
    let scene_download = MenuItem::with_id(app, "scene_download", "场景：夜间挂机下载", true, None::<&str>)?;
    let sep_scene = PredefinedMenuItem::separator(app)?;

    let open_memory = MenuItem::with_id(app, "open_memory", "打开内存实时监控", true, None::<&str>)?;
    let open_cpu = MenuItem::with_id(app, "open_cpu", "打开 CPU 防卡顿与诊断", true, None::<&str>)?;
    let open_cursor = MenuItem::with_id(app, "open_cursor", "打开鼠标锁定抓凶与解锁", true, None::<&str>)?;
    let open_ip = MenuItem::with_id(app, "open_ip", "打开 IP 变更监控", true, None::<&str>)?;
    let open_proxy_traffic =
        MenuItem::with_id(app, "open_proxy_traffic", "打开梯子流量统计", true, None::<&str>)?;
    let mem_monitor_enabled = app.state::<AppState>().mem_guard.status().config.monitor_enabled;
    let mem_monitor = CheckMenuItem::with_id(
        app,
        "mem_monitor_toggle",
        "后台持续监控内存",
        true,
        mem_monitor_enabled,
        None::<&str>,
    )?;
    let cpu_guard_enabled = app.state::<AppState>().cpu_guard.config_snapshot().enabled;
    let cpu_guard = CheckMenuItem::with_id(
        app,
        "cpu_guard_toggle",
        "后台 CPU 防卡顿守护",
        true,
        cpu_guard_enabled,
        None::<&str>,
    )?;
    let cursor_guard_enabled = app.state::<AppState>().cursor_guard.config_snapshot().enabled;
    let cursor_guard = CheckMenuItem::with_id(
        app,
        "cursor_guard_toggle",
        "后台监控鼠标锁定 (ClipCursor)",
        true,
        cursor_guard_enabled,
        None::<&str>,
    )?;
    let cursor_unlock_now = MenuItem::with_id(
        app,
        "cursor_unlock_now",
        "立即解除鼠标锁定",
        true,
        None::<&str>,
    )?;
    let mem_trim_now = MenuItem::with_id(
        app,
        "mem_trim_now",
        "立即整理内存（温和）",
        true,
        None::<&str>,
    )?;
    let ip_monitor_enabled = app.state::<AppState>().ip_guard.config_snapshot().enabled;
    let ip_monitor = CheckMenuItem::with_id(
        app,
        "ip_monitor_toggle",
        "后台持续监控 IP 变更",
        true,
        ip_monitor_enabled,
        None::<&str>,
    )?;
    let ip_check_now = MenuItem::with_id(
        app,
        "ip_check_now",
        "立即检测公网 IP",
        true,
        None::<&str>,
    )?;
    let proxy_traffic_enabled = app.state::<AppState>().proxy_traffic.config().enabled;
    let proxy_traffic = CheckMenuItem::with_id(
        app,
        "proxy_traffic_toggle",
        "后台统计梯子流量",
        true,
        proxy_traffic_enabled,
        None::<&str>,
    )?;
    let fb_enabled = app.state::<AppState>().float_ball.config_snapshot().enabled;
    let float_ball = CheckMenuItem::with_id(
        app,
        "float_ball_toggle",
        "显示桌面状态悬浮球",
        true,
        fb_enabled,
        None::<&str>,
    )?;
    let float_ball_reset = MenuItem::with_id(
        app,
        "float_ball_reset",
        "重置悬浮球位置 / 解除穿透",
        true,
        None::<&str>,
    )?;
    let sep_mem = PredefinedMenuItem::separator(app)?;

    let lock_item = MenuItem::with_id(
        app,
        "lock_elevation",
        "立即锁定管理员授权",
        true,
        None::<&str>,
    )?;
    let sep3 = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "quit", "完全退出 WinDeck", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &open_item,
            &update_item,
            &open_memory,
            &open_cpu,
            &open_cursor,
            &open_ip,
            &open_proxy_traffic,
            &release_item,
            &sep1,
            &mem_monitor,
            &mem_trim_now,
            &cpu_guard,
            &cursor_guard,
            &cursor_unlock_now,
            &ip_monitor,
            &ip_check_now,
            &proxy_traffic,
            &float_ball,
            &float_ball_reset,
            &sep_mem,
            &awake_off,
            &awake_sys,
            &awake_disp,
            &sep2,
            &scene_daily,
            &scene_gaming,
            &scene_remote,
            &scene_download,
            &sep_scene,
            &lock_item,
            &sep3,
            &quit_item,
        ],
    )?;

    let icon = Image::from_bytes(include_bytes!("../icons/32x32.png"))?;

    TrayIconBuilder::with_id(TRAY_ID)
        .icon(icon)
        .tooltip("WinDeck — 系统控制中心（低占用托盘常驻）")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let _ = ensure_main_window(tray.app_handle());
            }
        })
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => {
                let _ = ensure_main_window(app);
            }
            "update_action" => {
                let ov = app.state::<AppState>().engine.get_update_overview();
                if ov.is_staged_ready {
                    let app_clone = app.clone();
                    std::thread::spawn(move || {
                        let engine = app_clone.state::<AppState>().engine.clone();
                        match engine.launch_downloaded_update() {
                            Ok(_) => {
                                std::thread::sleep(std::time::Duration::from_millis(180));
                                request_full_exit(&app_clone);
                            }
                            Err(_) => {
                                *app_clone.state::<AppState>().pending_open_route.lock() =
                                    Some("settings".to_string());
                                let _ = ensure_main_window(&app_clone);
                                let _ = app_clone.emit("windeck://navigate", "settings");
                            }
                        }
                    });
                } else {
                    *app.state::<AppState>().pending_open_route.lock() =
                        Some("settings".to_string());
                    let _ = ensure_main_window(app);
                    let _ = app.emit("windeck://navigate", "settings");
                }
            }
            "open_memory" => {
                *app.state::<AppState>().pending_open_route.lock() =
                    Some("hardware:memory".to_string());
                let _ = ensure_main_window(app);
                let _ = app.emit("windeck://navigate", "hardware:memory");
            }
            "open_cpu" => {
                *app.state::<AppState>().pending_open_route.lock() =
                    Some("hardware:cpu".to_string());
                let _ = ensure_main_window(app);
                let _ = app.emit("windeck://navigate", "hardware:cpu");
            }
            "cpu_guard_toggle" => {
                let state = app.state::<AppState>();
                let next = !state.cpu_guard.config_snapshot().enabled;
                if let Ok(st) = state.cpu_guard.toggle_enabled(next) {
                    if let Some(handles) = state.tray.lock().as_ref() {
                        handles.sync_cpu_guard(st.config.enabled);
                    }
                    if app.get_webview_window(MAIN_WINDOW_LABEL).is_some() {
                        let _ = app.emit("windeck://cpu-config", &st.config);
                    }
                }
            }
            "open_cursor" => {
                *app.state::<AppState>().pending_open_route.lock() =
                    Some("toolbox:cursor".to_string());
                let _ = ensure_main_window(app);
                let _ = app.emit("windeck://navigate", "toolbox:cursor");
            }
            "cursor_guard_toggle" => {
                let app_clone = app.clone();
                std::thread::spawn(move || {
                    let state = app_clone.state::<AppState>();
                    let next = !state.cursor_guard.config_snapshot().enabled;
                    if let Ok(st) = state.cursor_guard.toggle_enabled(next) {
                        if let Some(handles) = state.tray.lock().as_ref() {
                            handles.sync_cursor_guard(st.config.enabled);
                        }
                        if app_clone.get_webview_window(MAIN_WINDOW_LABEL).is_some() {
                            let _ = app_clone.emit("windeck://cursor-config", &st.config);
                        }
                    }
                });
            }
            "cursor_unlock_now" => {
                let app_clone = app.clone();
                std::thread::spawn(move || {
                    let _ = app_clone.state::<AppState>().cursor_guard.unlock_now("tray");
                });
            }
            "open_ip" => {
                *app.state::<AppState>().pending_open_route.lock() =
                    Some("network:ip".to_string());
                let _ = ensure_main_window(app);
                let _ = app.emit("windeck://navigate", "network:ip");
            }
            "ip_monitor_toggle" => {
                let state = app.state::<AppState>();
                let next = !state.ip_guard.config_snapshot().enabled;
                if let Ok(st) = state.ip_guard.toggle_enabled(next) {
                    if let Some(handles) = state.tray.lock().as_ref() {
                        handles.sync_ip_monitor(st.config.enabled);
                    }
                    if app.get_webview_window(MAIN_WINDOW_LABEL).is_some() {
                        let _ = app.emit("windeck://ip-config", &st.config);
                    }
                }
            }
            "ip_check_now" => {
                let app_clone = app.clone();
                std::thread::spawn(move || {
                    let _ = app_clone.state::<AppState>().ip_guard.check_now(true);
                });
            }
            "open_proxy_traffic" => {
                *app.state::<AppState>().pending_open_route.lock() =
                    Some("network:traffic".to_string());
                let _ = ensure_main_window(app);
                let _ = app.emit("windeck://navigate", "network:traffic");
            }
            "proxy_traffic_toggle" => {
                let app_clone = app.clone();
                std::thread::spawn(move || {
                    let state = app_clone.state::<AppState>();
                    let mut cfg = state.proxy_traffic.config();
                    cfg.enabled = !cfg.enabled;
                    if let Ok(st) = state.proxy_traffic.save_config(cfg) {
                        if let Some(handles) = state.tray.lock().as_ref() {
                            handles.sync_proxy_traffic(st.config.enabled);
                        }
                        if app_clone.get_webview_window(MAIN_WINDOW_LABEL).is_some() {
                            let _ = app_clone.emit("windeck://proxy-traffic-config", &st.config);
                        }
                    }
                });
            }
            "mem_monitor_toggle" => {
                let state = app.state::<AppState>();
                let next = !state.mem_guard.status().config.monitor_enabled;
                if let Ok(st) = state.mem_guard.toggle_monitor(next) {
                    if let Some(handles) = state.tray.lock().as_ref() {
                        handles.sync_mem_monitor(st.config.monitor_enabled);
                    }
                }
            }
            "mem_trim_now" => {
                let app_clone = app.clone();
                std::thread::spawn(move || {
                    let state = app_clone.state::<AppState>();
                    let _ = state.engine.execute_action(
                        "hardware.memory.optimize",
                        &json!({ "mode": "working_set" }),
                    );
                    state.mem_guard.record_manual_release_point();
                    state.float_ball.trigger_trim_flash();
                });
            }
            "float_ball_toggle" => {
                let state = app.state::<AppState>();
                let next = !state.float_ball.config_snapshot().enabled;
                if let Ok(st) = state.float_ball.toggle_enabled(next) {
                    if let Some(handles) = state.tray.lock().as_ref() {
                        handles.sync_float_ball(st.config.enabled);
                    }
                    if app.get_webview_window(MAIN_WINDOW_LABEL).is_some() {
                        let _ = app.emit("windeck://float-ball-config", &st.config);
                    }
                }
            }
            "float_ball_reset" => {
                let state = app.state::<AppState>();
                let _ = state.float_ball.disable_click_through();
                if let Ok(st) = state.float_ball.reset_position() {
                    if app.get_webview_window(MAIN_WINDOW_LABEL).is_some() {
                        let _ = app.emit("windeck://float-ball-config", &st.config);
                    }
                }
            }
            "release_window" => {
                release_main_window(app);
            }
            "awake_off" => apply_tray_awake(app, KeepAwakeMode::Off),
            "awake_sys" => apply_tray_awake(app, KeepAwakeMode::SystemOnly),
            "awake_disp" => apply_tray_awake(app, KeepAwakeMode::SystemAndDisplay),
            "scene_daily" => apply_tray_scene(app, "builtin_daily"),
            "scene_gaming" => apply_tray_scene(app, "builtin_gaming"),
            "scene_remote" => apply_tray_scene(app, "builtin_remote"),
            "scene_download" => apply_tray_scene(app, "builtin_download"),
            "lock_elevation" => {
                let state = app.state::<AppState>();
                let _ = state.elevation.lock();
            }
            "quit" => {
                request_full_exit(app);
            }
            _ => {}
        })
        .build(app)?;

    Ok(TrayHandles {
        update_item,
        awake_off,
        awake_sys,
        awake_disp,
        mem_monitor,
        cpu_guard,
        cursor_guard,
        ip_monitor,
        proxy_traffic,
        float_ball,
        last_tooltip: parking_lot::Mutex::new(
            "WinDeck — 系统控制中心（低占用托盘常驻）".to_string(),
        ),
        last_update_label: parking_lot::Mutex::new(initial_update_label),
    })
}

fn apply_tray_scene(app: &AppHandle, profile_id: &str) {
    let app_clone = app.clone();
    let pid = profile_id.to_string();
    std::thread::spawn(move || {
        let state = app_clone.state::<AppState>();
        let _ = state
            .engine
            .execute_action("profile.apply", &json!({ "id": pid }));
        let guard = state.tray.lock();
        if let Some(handles) = guard.as_ref() {
            handles.sync_keep_awake(state.engine.keep_awake_mode());
        }
    });
}

fn apply_tray_awake(app: &AppHandle, mode: KeepAwakeMode) {
    let state = app.state::<AppState>();
    let _ = state
        .engine
        .execute_action("power.keep_awake.set", &json!({ "mode": mode.as_str() }));
    let guard = state.tray.lock();
    if let Some(handles) = guard.as_ref() {
        handles.sync_keep_awake(state.engine.keep_awake_mode());
    }
}

/// Applies Windows 11 native DWM rounded corners, immersive dark mode, and Acrylic/Mica
/// system backdrop (`DWMWA_SYSTEMBACKDROP_TYPE`). Gracefully returns `false` on Windows 10
/// or whenever `backdrop == "solid"`.
#[cfg(windows)]
fn apply_native_backdrop(win: &tauri::WebviewWindow<Wry>, theme: &str, backdrop: &str) -> bool {
    use std::ffi::c_void;
    use std::mem::size_of;
    use windows::Win32::Foundation::{BOOL, HWND};
    use windows::Win32::Graphics::Dwm::{
        DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMSBT_MAINWINDOW, DWMSBT_NONE,
        DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    };
    use windows::Win32::UI::Controls::MARGINS;

    let Ok(raw_hwnd) = win.hwnd() else {
        return false;
    };
    let hwnd = HWND(raw_hwnd.0 as *mut c_void);
    let is_dark = !prefers_light_window(theme);

    unsafe {
        // Native Windows 11 rounded corners + drop shadow on frameless window.
        let corner = DWMWCP_ROUND.0 as u32;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&corner as *const u32).cast::<c_void>(),
            size_of::<u32>() as u32,
        );

        // Sync dark/light DWM frame tint so Acrylic/Mica matches app polarity.
        let dark_flag = BOOL::from(is_dark);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark_flag as *const BOOL).cast::<c_void>(),
            size_of::<BOOL>() as u32,
        );

        // Extend glass sheet across entire client area so WebView2 transparency composites cleanly.
        let margins = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);

        let want_native = matches!(backdrop, "acrylic" | "mica");
        let sbt: i32 = if !want_native {
            DWMSBT_NONE.0
        } else if backdrop == "mica" {
            DWMSBT_MAINWINDOW.0
        } else {
            DWMSBT_TRANSIENTWINDOW.0
        };
        let res = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            (&sbt as *const i32).cast::<c_void>(),
            size_of::<i32>() as u32,
        );
        want_native && res.is_ok()
    }
}

#[cfg(not(windows))]
fn apply_native_backdrop(_win: &tauri::WebviewWindow<Wry>, _theme: &str, _backdrop: &str) -> bool {
    false
}

/// Live-updates the existing main window's Windows 11 DWM backdrop & dark polarity.
pub fn sync_main_window_backdrop(app: &AppHandle, theme: &str, backdrop: &str) -> bool {
    let active = if let Some(win) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        apply_native_backdrop(&win, theme, backdrop)
    } else {
        false
    };
    app.state::<AppState>()
        .native_backdrop_active
        .store(active, Ordering::SeqCst);
    active
}

/// Shows the existing main window or creates a brand-new WebView2 instance on demand.
pub fn ensure_main_window(app: &AppHandle) -> tauri::Result<()> {
    if let Some(win) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        return Ok(());
    }

    let settings = app
        .state::<AppState>()
        .engine
        .get_settings()
        .unwrap_or_default();

    let win = WebviewWindowBuilder::new(
        app,
        MAIN_WINDOW_LABEL,
        WebviewUrl::App("index.html".into()),
    )
    .title("WinDeck — 系统控制中心")
    .inner_size(1260.0, 810.0)
    .min_inner_size(920.0, 620.0)
    .decorations(false)
    .transparent(true)
    .shadow(true)
    .background_color(Color(0, 0, 0, 0))
    .additional_browser_args(LEAN_WEBVIEW2_ARGS)
    .center()
    .resizable(true)
    .visible(true)
    .build()?;

    let native_ok = apply_native_backdrop(&win, &settings.theme, &settings.window_backdrop);
    app.state::<AppState>()
        .native_backdrop_active
        .store(native_ok, Ordering::SeqCst);

    let handle_for_event = app.clone();
    win.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { api, .. } => {
            let state = handle_for_event.state::<AppState>();
            if state.quitting.load(Ordering::SeqCst) {
                return;
            }
            let settings = state.engine.get_settings().unwrap_or_default();
            if settings.close_to_tray {
                if !settings.destroy_webview_on_close {
                    // Instant re-show mode: hide without destroying WebView2, still trim idle pages.
                    api.prevent_close();
                    if let Some(w) = handle_for_event.get_webview_window(MAIN_WINDOW_LABEL) {
                        let _ = w.hide();
                    }
                    reclaim_idle_memory(&handle_for_event);
                }
                // When destroy_webview_on_close == true (default), allow the window to
                // close and release WebView2 memory completely; RunEvent::ExitRequested
                // keeps the pure Rust tray process running.
            } else {
                request_full_exit(&handle_for_event);
            }
        }
        WindowEvent::Destroyed => {
            // Reclaim SQLite caches & Rust host working set once WebView2 releases cleanly.
            let h = handle_for_event.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(250));
                if h.get_webview_window(MAIN_WINDOW_LABEL).is_none() {
                    reclaim_idle_memory(&h);
                }
            });
        }
        _ => {}
    });

    let _ = win.set_focus();
    Ok(())
}

/// Explicitly destroys the WebView2 window to return to minimal Rust-only tray footprint.
pub fn release_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = win.destroy();
    }
    reclaim_idle_memory(app);
}

/// Clean shutdown: clears keep-awake, locks/terminates any active elevated worker, exits.
pub fn request_full_exit(app: &AppHandle) {
    let state = app.state::<AppState>();
    state.quitting.store(true, Ordering::SeqCst);
    state.float_ball.stop();
    state.proxy_traffic.stop();
    state.ip_guard.stop();
    state.bt_guard.stop();
    state.cursor_guard.stop();
    state.cpu_guard.stop();
    state.mem_guard.stop();
    let _ = system_info::apply_keep_awake(KeepAwakeMode::Off);
    let _ = state.elevation.lock();
    app.exit(0);
}
