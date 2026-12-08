//! Pure-Rust Bluetooth peripheral battery reader & optional low-battery alert guard.
//!
//! Uses native `cfgmgr32.dll` (`CM_Get_Device_ID_ListW` + `CM_Get_DevNode_PropertyW` with
//! `DEVPKEY_Bluetooth_Battery`) and merges multi-profile DevNodes by `DEVPKEY_Device_ContainerId`.
//! Zero Tauri framework imports, zero external crates, zero kernel drivers, zero background wakeups
//! when disabled (`Condvar` parked).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{Local, TimeZone, Utc};
use parking_lot::{Condvar, Mutex};
use uuid::Uuid;

use crate::core::error::AppResult;
use crate::core::store::Store;
use crate::core::types::{
    BluetoothAlertEvent, BluetoothDeviceInfo, BluetoothGuardConfig, BluetoothGuardStatus,
    BluetoothGuardTick,
};

pub const BT_GUARD_CONFIG_KEY: &str = "bt_guard_config";
pub const BT_GUARD_EVENTS_KEY: &str = "bt_guard_events";

const MAX_EVENTS: usize = 25;
const MAX_IGNORED: usize = 64;
const ALERT_COOLDOWN_SECS: u64 = 30 * 60;
const HYSTERESIS_RECOVERY_PCT: u8 = 10;

pub type BluetoothTickCallback = Arc<dyn Fn(&BluetoothGuardTick) + Send + Sync + 'static>;

pub fn sanitize_config(mut cfg: BluetoothGuardConfig) -> BluetoothGuardConfig {
    cfg.interval_secs = cfg.interval_secs.clamp(60, 1_800);
    cfg.low_threshold_pct = cfg.low_threshold_pct.clamp(5, 50);
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for id in cfg.ignored_ids {
        let s = id.trim().to_ascii_lowercase();
        if s.is_empty() || s.len() > 128 || s.chars().any(char::is_control) {
            continue;
        }
        if seen.insert(s.clone()) {
            out.push(s);
            if out.len() >= MAX_IGNORED {
                break;
            }
        }
    }
    cfg.ignored_ids = out;
    cfg
}

pub fn load_config(store: &Store) -> BluetoothGuardConfig {
    store
        .get_kv(BT_GUARD_CONFIG_KEY)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<BluetoothGuardConfig>(&raw).ok())
        .map(sanitize_config)
        .unwrap_or_default()
}

pub fn save_config_to_store(
    store: &Store,
    cfg: BluetoothGuardConfig,
) -> AppResult<BluetoothGuardConfig> {
    let clean = sanitize_config(cfg);
    store.set_kv(BT_GUARD_CONFIG_KEY, &serde_json::to_string(&clean)?)?;
    Ok(clean)
}

fn load_events(store: &Store) -> Vec<BluetoothAlertEvent> {
    let mut list: Vec<BluetoothAlertEvent> = store
        .get_kv(BT_GUARD_EVENTS_KEY)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<Vec<BluetoothAlertEvent>>(&raw).ok())
        .unwrap_or_default();
    list.truncate(MAX_EVENTS);
    list
}

fn persist_events(store: &Store, events: &[BluetoothAlertEvent]) {
    if let Ok(raw) = serde_json::to_string(events) {
        let _ = store.set_kv(BT_GUARD_EVENTS_KEY, &raw);
    }
}

/// Strips redundant Windows Bluetooth profile suffixes from secondary DevNode names.
pub fn clean_bt_device_name(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    for suffix in [
        " Hands-Free AG Audio",
        " Hands-Free AG",
        " Hands-Free",
        " Avrcp Transport",
        " Stereo",
        " Find My",
        " Battery Service",
        " Bluetooth LE Device",
    ] {
        if let Some(stripped) = s.strip_suffix(suffix) {
            if !stripped.trim().is_empty() {
                s = stripped.trim().to_string();
            }
        }
    }
    s
}

/// Infers a coarse peripheral category from device name & PnP class hints.
pub fn infer_bt_kind(name: &str, class_hint: &str) -> &'static str {
    let n = name.to_ascii_lowercase();
    let c = class_hint.to_ascii_lowercase();
    if n.contains("mouse")
        || n.contains("鼠标")
        || n.contains("mx master")
        || n.contains("mx anywhere")
        || n.contains("g pro")
        || n.contains("viper")
        || n.contains("deathadder")
        || c == "mouse"
    {
        "mouse"
    } else if n.contains("keyboard")
        || n.contains("keychron")
        || n.contains("hhkb")
        || n.contains("nuphy")
        || n.contains("键盘")
        || c == "keyboard"
    {
        "keyboard"
    } else if n.contains("xbox")
        || n.contains("dualsense")
        || n.contains("dualshock")
        || n.contains("controller")
        || n.contains("pro controller")
        || n.contains("gamepad")
        || n.contains("8bitdo")
        || n.contains("手柄")
    {
        "gamepad"
    } else if n.contains("iphone")
        || n.contains("ipad")
        || n.contains("pixel")
        || n.contains("galaxy")
        || n.contains("xiaomi")
        || n.contains("huawei")
        || n.contains("oppo")
        || n.contains("vivo")
        || n.contains("oneplus")
        || n.contains("phone")
        || n.contains("手机")
    {
        "phone"
    } else if n.contains("airpods")
        || n.contains("buds")
        || n.contains("headphone")
        || n.contains("headset")
        || n.contains("earbud")
        || n.contains("earphone")
        || n.contains("speaker")
        || n.contains("wh-1000")
        || n.contains("wf-1000")
        || n.contains("bose")
        || n.contains("jbl")
        || n.contains("sony")
        || n.contains("beats")
        || n.contains("sennheiser")
        || n.contains("philips")
        || n.contains("marshall")
        || n.contains("hands-free")
        || n.contains("耳机")
        || n.contains("音箱")
        || c == "media"
        || c == "audioendpoint"
    {
        "audio"
    } else {
        "other"
    }
}

/// Converts a Windows FILETIME (100-ns ticks since 1601-01-01 UTC) to local formatted time.
pub fn format_filetime_local(ft_100ns: u64) -> Option<String> {
    const EPOCH_DIFF: u64 = 116_444_736_000_000_000;
    if ft_100ns <= EPOCH_DIFF {
        return None;
    }
    let unix_secs = ((ft_100ns - EPOCH_DIFF) / 10_000_000) as i64;
    let dt = Utc.timestamp_opt(unix_secs, 0).single()?;
    Some(dt.with_timezone(&Local).format("%m-%d %H:%M").to_string())
}

#[derive(Debug, Default)]
struct RawNode {
    container_id: String,
    instance_id: String,
    is_primary_dev: bool,
    is_ble: bool,
    name: String,
    class_name: String,
    connected: Option<bool>,
    battery: Option<u8>,
    last_connected_ft: Option<u64>,
}

fn is_generic_bt_service_name(name: &str) -> bool {
    let l = name.trim().to_ascii_lowercase();
    l.is_empty()
        || l.starts_with("bluetooth ")
        || l.starts_with("microsoft bluetooth")
        || l.starts_with("generic access")
        || l.starts_with("generic attribute")
        || l.starts_with("device information")
        || l == "bluetooth"
        || l == "avrcp transport"
        || l == "hid-compliant consumer control device"
        || l == "hid-compliant mouse"
        || l == "hid keyboard device"
        || l.starts_with("符合 hid")
        || l.starts_with("标准串行")
        || l.starts_with("服务发现")
}

fn merge_nodes(nodes: Vec<RawNode>, cfg: &BluetoothGuardConfig) -> Vec<BluetoothDeviceInfo> {
    let ignored: HashSet<&str> = cfg.ignored_ids.iter().map(String::as_str).collect();

    struct Acc {
        id: String,
        best_name: String,
        best_name_prio: u8,
        class_hint: String,
        has_primary: bool,
        is_ble: bool,
        connected: bool,
        battery: Option<u8>,
        last_ft: Option<u64>,
    }

    let mut map: HashMap<String, Acc> = HashMap::new();
    for n in nodes {
        if n.container_id.is_empty()
            || n.container_id == "00000000-0000-0000-0000-000000000000"
        {
            continue;
        }
        let key = n.container_id.to_ascii_lowercase();
        let acc = map.entry(key.clone()).or_insert_with(|| Acc {
            id: key,
            best_name: String::new(),
            best_name_prio: 0,
            class_hint: String::new(),
            has_primary: false,
            is_ble: false,
            connected: false,
            battery: None,
            last_ft: None,
        });

        acc.has_primary |= n.is_primary_dev;
        acc.is_ble |= n.is_ble;
        if n.connected == Some(true) {
            acc.connected = true;
        }
        if let Some(b) = n.battery.filter(|&v| v <= 100) {
            acc.battery = Some(match acc.battery {
                Some(prev) => prev.min(b),
                None => b,
            });
        }
        if let Some(ft) = n.last_connected_ft {
            acc.last_ft = Some(acc.last_ft.map_or(ft, |p| p.max(ft)));
        }
        if matches!(
            n.class_name.to_ascii_lowercase().as_str(),
            "mouse" | "keyboard" | "media" | "audioendpoint"
        ) || acc.class_hint.is_empty()
        {
            acc.class_hint = n.class_name.clone();
        }

        let cleaned = clean_bt_device_name(&n.name);
        if !cleaned.is_empty() && !is_generic_bt_service_name(&cleaned) {
            let prio = if n.is_primary_dev {
                3
            } else if n.battery.is_some() {
                2
            } else {
                1
            };
            if prio > acc.best_name_prio
                || (prio == acc.best_name_prio && cleaned.len() < acc.best_name.len())
            {
                acc.best_name = cleaned;
                acc.best_name_prio = prio;
            }
        }
        let _ = n.instance_id;
    }

    let threshold = cfg.low_threshold_pct as u8;
    let mut out: Vec<BluetoothDeviceInfo> = map
        .into_values()
        .filter(|a| (a.has_primary || a.battery.is_some()) && !a.best_name.is_empty())
        .map(|a| {
            let is_low = a.battery.is_some_and(|b| b <= threshold);
            let is_ignored = ignored.contains(a.id.as_str());
            let kind = infer_bt_kind(&a.best_name, &a.class_hint).to_string();
            BluetoothDeviceInfo {
                id: a.id,
                name: a.best_name,
                kind,
                connected: a.connected,
                battery_percent: a.battery,
                is_ble: a.is_ble,
                last_connected: a.last_ft.and_then(format_filetime_local),
                is_low,
                ignored: is_ignored,
            }
        })
        .collect();

    out.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| b.battery_percent.is_some().cmp(&a.battery_percent.is_some()))
            .then_with(|| {
                a.battery_percent
                    .unwrap_or(200)
                    .cmp(&b.battery_percent.unwrap_or(200))
            })
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
    out
}

/// Evaluates whether a device should emit a low-battery alert given cooldown & hysteresis state.
pub fn should_fire_low_alert(
    battery: u8,
    connected: bool,
    ignored: bool,
    cfg: &BluetoothGuardConfig,
    prev_state: Option<(Instant, u8)>,
    now: Instant,
) -> bool {
    if ignored {
        return false;
    }
    if cfg.only_connected && !connected {
        return false;
    }
    let thresh = cfg.low_threshold_pct as u8;
    if battery > thresh {
        return false;
    }
    match prev_state {
        None => true,
        Some((last_at, last_bat)) => {
            // Re-alert if battery dropped significantly further (>= 5%) after at least 2 min,
            // or if cooldown elapsed.
            let elapsed = now.duration_since(last_at).as_secs();
            elapsed >= ALERT_COOLDOWN_SECS
                || (elapsed >= 120 && battery.saturating_add(5) <= last_bat)
        }
    }
}

#[cfg(windows)]
mod win_bt {
    use super::*;
    use std::ffi::c_void;
    use windows::core::GUID;

    const CM_GETIDLIST_FILTER_PRESENT: u32 = 0x0000_0100;
    const CR_SUCCESS: u32 = 0;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct DevPropKey {
        fmtid: GUID,
        pid: u32,
    }

    const DEVPKEY_BT_BATTERY: DevPropKey = DevPropKey {
        fmtid: GUID::from_u128(0x104EA319_6EE2_4701_BD47_8DDBF425BBE5),
        pid: 2,
    };
    const DEVPKEY_DEVICE_FRIENDLY_NAME: DevPropKey = DevPropKey {
        fmtid: GUID::from_u128(0xA45C254E_DF1C_4EFD_8020_67D146A850E0),
        pid: 14,
    };
    const DEVPKEY_DEVICE_DESC: DevPropKey = DevPropKey {
        fmtid: GUID::from_u128(0xA45C254E_DF1C_4EFD_8020_67D146A850E0),
        pid: 2,
    };
    const DEVPKEY_DEVICE_CLASS: DevPropKey = DevPropKey {
        fmtid: GUID::from_u128(0xA45C254E_DF1C_4EFD_8020_67D146A850E0),
        pid: 9,
    };
    const DEVPKEY_DEVICE_IS_CONNECTED: DevPropKey = DevPropKey {
        fmtid: GUID::from_u128(0x83DA6326_97A6_4088_9453_A1923F573B29),
        pid: 15,
    };
    const DEVPKEY_DEVICE_CONTAINER_ID: DevPropKey = DevPropKey {
        fmtid: GUID::from_u128(0x8C7ED206_3F8A_4827_B3AB_AE9E1FAEFC6C),
        pid: 2,
    };
    const DEVPKEY_BT_LAST_CONNECTED: DevPropKey = DevPropKey {
        fmtid: GUID::from_u128(0x2BD67D8B_8BEB_48D5_87E0_6CDA3428040A),
        pid: 11,
    };

    #[link(name = "cfgmgr32")]
    extern "system" {
        fn CM_Get_Device_ID_List_SizeW(pul_len: *mut u32, psz_filter: *const u16, ul_flags: u32) -> u32;
        fn CM_Get_Device_ID_ListW(
            psz_filter: *const u16,
            buffer: *mut u16,
            buffer_len: u32,
            ul_flags: u32,
        ) -> u32;
        fn CM_Locate_DevNodeW(pdn_dev_inst: *mut u32, p_device_id: *const u16, ul_flags: u32) -> u32;
        fn CM_Get_DevNode_PropertyW(
            dn_dev_inst: u32,
            property_key: *const DevPropKey,
            property_type: *mut u32,
            property_buffer: *mut c_void,
            property_buffer_size: *mut u32,
            ul_flags: u32,
        ) -> u32;
    }

    fn prop_string(dn: u32, key: &DevPropKey) -> Option<String> {
        let mut ptype = 0u32;
        let mut buf = [0u16; 256];
        let mut sz = (buf.len() * 2) as u32;
        let cr = unsafe {
            CM_Get_DevNode_PropertyW(
                dn,
                key,
                &mut ptype,
                buf.as_mut_ptr().cast::<c_void>(),
                &mut sz,
                0,
            )
        };
        if cr != CR_SUCCESS || sz < 2 {
            return None;
        }
        let chars = ((sz as usize) / 2).min(buf.len());
        let end = buf[..chars].iter().position(|&c| c == 0).unwrap_or(chars);
        let s = String::from_utf16_lossy(&buf[..end]).trim().to_string();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }

    fn prop_guid(dn: u32, key: &DevPropKey) -> Option<String> {
        let mut ptype = 0u32;
        let mut raw = [0u8; 16];
        let mut sz = 16u32;
        let cr = unsafe {
            CM_Get_DevNode_PropertyW(
                dn,
                key,
                &mut ptype,
                raw.as_mut_ptr().cast::<c_void>(),
                &mut sz,
                0,
            )
        };
        if cr != CR_SUCCESS || sz != 16 {
            return None;
        }
        Some(Uuid::from_bytes_le(raw).to_string())
    }

    fn prop_u8(dn: u32, key: &DevPropKey) -> Option<u8> {
        let mut ptype = 0u32;
        let mut val = 0u8;
        let mut sz = 1u32;
        let cr = unsafe {
            CM_Get_DevNode_PropertyW(
                dn,
                key,
                &mut ptype,
                (&mut val as *mut u8).cast::<c_void>(),
                &mut sz,
                0,
            )
        };
        if cr == CR_SUCCESS && sz == 1 {
            Some(val)
        } else {
            None
        }
    }

    fn prop_bool(dn: u32, key: &DevPropKey) -> Option<bool> {
        prop_u8(dn, key).map(|v| v != 0)
    }

    fn prop_u64(dn: u32, key: &DevPropKey) -> Option<u64> {
        let mut ptype = 0u32;
        let mut val = 0u64;
        let mut sz = 8u32;
        let cr = unsafe {
            CM_Get_DevNode_PropertyW(
                dn,
                key,
                &mut ptype,
                (&mut val as *mut u64).cast::<c_void>(),
                &mut sz,
                0,
            )
        };
        if cr == CR_SUCCESS && sz == 8 {
            Some(val)
        } else {
            None
        }
    }

    pub fn scan_raw_nodes() -> Vec<RawNode> {
        let mut len = 0u32;
        let cr = unsafe {
            CM_Get_Device_ID_List_SizeW(&mut len, std::ptr::null(), CM_GETIDLIST_FILTER_PRESENT)
        };
        if cr != CR_SUCCESS || len == 0 || len > 4_000_000 {
            return Vec::new();
        }
        let mut buf = vec![0u16; len as usize];
        let cr2 = unsafe {
            CM_Get_Device_ID_ListW(
                std::ptr::null(),
                buf.as_mut_ptr(),
                len,
                CM_GETIDLIST_FILTER_PRESENT,
            )
        };
        if cr2 != CR_SUCCESS {
            return Vec::new();
        }

        let mut out = Vec::new();
        for slice in buf.split(|&c| c == 0) {
            if slice.is_empty() {
                continue;
            }
            let id = String::from_utf16_lossy(slice);
            let upper = id.to_ascii_uppercase();
            let is_bt = upper.starts_with("BTHENUM\\")
                || upper.starts_with("BTHLE\\")
                || upper.starts_with("BTHLEDEVICE\\");
            if !is_bt {
                continue;
            }
            let mut wide = Vec::with_capacity(slice.len() + 1);
            wide.extend_from_slice(slice);
            wide.push(0);
            let mut dn = 0u32;
            if unsafe { CM_Locate_DevNodeW(&mut dn, wide.as_ptr(), 0) } != CR_SUCCESS {
                continue;
            }
            let Some(container_id) = prop_guid(dn, &DEVPKEY_DEVICE_CONTAINER_ID) else {
                continue;
            };
            let is_primary_dev =
                upper.starts_with("BTHENUM\\DEV_") || upper.starts_with("BTHLE\\DEV_");
            let is_ble = upper.starts_with("BTHLE\\") || upper.starts_with("BTHLEDEVICE\\");
            let battery = prop_u8(dn, &DEVPKEY_BT_BATTERY);
            let connected = prop_bool(dn, &DEVPKEY_DEVICE_IS_CONNECTED);
            let name = prop_string(dn, &DEVPKEY_DEVICE_FRIENDLY_NAME)
                .or_else(|| prop_string(dn, &DEVPKEY_DEVICE_DESC))
                .unwrap_or_default();
            let class_name = prop_string(dn, &DEVPKEY_DEVICE_CLASS).unwrap_or_default();
            let last_connected_ft = prop_u64(dn, &DEVPKEY_BT_LAST_CONNECTED);

            out.push(RawNode {
                container_id,
                instance_id: id,
                is_primary_dev,
                is_ble,
                name,
                class_name,
                connected,
                battery,
                last_connected_ft,
            });
        }
        out
    }

    pub fn send_balloon(title: &str, body: &str) {
        let title_s = title.to_string();
        let body_s = body.to_string();
        std::thread::spawn(move || {
            use std::mem::size_of;
            use windows::core::PCWSTR;
            use windows::Win32::Foundation::HWND;
            use windows::Win32::System::LibraryLoader::GetModuleHandleW;
            use windows::Win32::UI::Shell::{
                Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_TIP, NIIF_WARNING, NIM_ADD, NIM_DELETE,
                NOTIFYICONDATAW, NOTIFYICONDATAW_0,
            };
            use windows::Win32::UI::WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, LoadIconW, IDI_WARNING, WINDOW_EX_STYLE,
                WINDOW_STYLE,
            };

            fn copy_u16(dst: &mut [u16], src: &str) {
                if dst.is_empty() {
                    return;
                }
                let mut i = 0usize;
                for unit in src.encode_utf16() {
                    if i + 1 >= dst.len() {
                        break;
                    }
                    dst[i] = unit;
                    i += 1;
                }
                dst[i] = 0;
            }

            let cls: Vec<u16> = "STATIC\0".encode_utf16().collect();
            let hinst = unsafe { GetModuleHandleW(None) }.unwrap_or_default();
            let Ok(hwnd) = (unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    PCWSTR(cls.as_ptr()),
                    PCWSTR::null(),
                    WINDOW_STYLE(0),
                    0,
                    0,
                    0,
                    0,
                    HWND::default(),
                    None,
                    hinst,
                    None,
                )
            }) else {
                return;
            };

            let mut nid = NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: 0x4254_01,
                uFlags: NIF_ICON | NIF_TIP | NIF_INFO,
                hIcon: unsafe { LoadIconW(None, IDI_WARNING) }.unwrap_or_default(),
                dwInfoFlags: NIIF_WARNING,
                Anonymous: NOTIFYICONDATAW_0 { uTimeout: 8000 },
                ..Default::default()
            };
            copy_u16(&mut nid.szTip, "WinDeck 蓝牙电量提醒");
            copy_u16(&mut nid.szInfoTitle, &title_s);
            copy_u16(&mut nid.szInfo, &body_s);
            unsafe {
                let _ = Shell_NotifyIconW(NIM_ADD, &nid);
            }
            std::thread::sleep(Duration::from_secs(8));
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                let _ = DestroyWindow(hwnd);
            }
        });
    }
}

#[cfg(not(windows))]
mod win_bt {
    use super::*;
    pub fn scan_raw_nodes() -> Vec<RawNode> {
        Vec::new()
    }
    pub fn send_balloon(_title: &str, _body: &str) {}
}

struct GuardState {
    config: BluetoothGuardConfig,
    devices: Vec<BluetoothDeviceInfo>,
    sampled_at: String,
    events: Vec<BluetoothAlertEvent>,
    alerted: HashMap<String, (Instant, u8)>,
}

struct Inner {
    store: Arc<Store>,
    state: Mutex<GuardState>,
    cvar: Condvar,
    stop: AtomicBool,
    tick_cb: Mutex<Option<BluetoothTickCallback>>,
}

pub struct BluetoothGuard {
    inner: Arc<Inner>,
}

impl BluetoothGuard {
    pub fn new(store: Arc<Store>) -> Arc<Self> {
        let cfg = load_config(&store);
        let events = load_events(&store);
        let inner = Arc::new(Inner {
            store,
            state: Mutex::new(GuardState {
                config: cfg,
                devices: Vec::new(),
                sampled_at: String::new(),
                events,
                alerted: HashMap::new(),
            }),
            cvar: Condvar::new(),
            stop: AtomicBool::new(false),
            tick_cb: Mutex::new(None),
        });

        let mon = inner.clone();
        let _ = std::thread::Builder::new()
            .name("windeck-bt-guard".into())
            .spawn(move || monitor_loop(mon));

        Arc::new(Self { inner })
    }

    pub fn set_tick_callback(&self, cb: BluetoothTickCallback) {
        *self.inner.tick_cb.lock() = Some(cb);
    }

    pub fn config_snapshot(&self) -> BluetoothGuardConfig {
        self.inner.state.lock().config.clone()
    }

    pub fn scan_and_status(&self, emit_alerts: bool) -> BluetoothGuardStatus {
        let cfg = self.config_snapshot();
        let raw = win_bt::scan_raw_nodes();
        let devices = merge_nodes(raw, &cfg);
        let sampled_at = Local::now().format("%H:%M:%S").to_string();
        let now_inst = Instant::now();
        let thresh = cfg.low_threshold_pct as u8;

        let mut new_events = Vec::new();
        let (low_count, with_bat, events_copy, running) = {
            let mut g = self.inner.state.lock();
            for d in &devices {
                if let Some(bat) = d.battery_percent {
                    // Reset hysteresis memory once device charges safely above threshold.
                    if bat >= thresh.saturating_add(HYSTERESIS_RECOVERY_PCT) {
                        g.alerted.remove(&d.id);
                    } else if emit_alerts {
                        let prev = g.alerted.get(&d.id).copied();
                        if should_fire_low_alert(bat, d.connected, d.ignored, &cfg, prev, now_inst) {
                            g.alerted.insert(d.id.clone(), (now_inst, bat));
                            let ev = BluetoothAlertEvent {
                                id: Uuid::new_v4().to_string(),
                                timestamp: Local::now().format("%m-%d %H:%M:%S").to_string(),
                                device_id: d.id.clone(),
                                device_name: d.name.clone(),
                                battery_percent: bat,
                                threshold_pct: cfg.low_threshold_pct,
                                connected: d.connected,
                                summary: format!(
                                    "蓝牙设备「{}」电量仅剩 {}%（≤ {}% 提醒阈值）",
                                    d.name, bat, cfg.low_threshold_pct
                                ),
                            };
                            g.events.insert(0, ev.clone());
                            g.events.truncate(MAX_EVENTS);
                            new_events.push(ev);
                        }
                    }
                }
            }
            if !new_events.is_empty() {
                persist_events(&self.inner.store, &g.events);
            }
            g.devices = devices.clone();
            g.sampled_at = sampled_at.clone();
            let low = devices
                .iter()
                .filter(|d| d.is_low && (!cfg.only_connected || d.connected) && !d.ignored)
                .count();
            let wb = devices.iter().filter(|d| d.battery_percent.is_some()).count();
            let run = g.config.enabled && !self.inner.stop.load(Ordering::Acquire);
            (low, wb, g.events.clone(), run)
        };

        if emit_alerts && cfg.notify_windows {
            for ev in &new_events {
                win_bt::send_balloon("WinDeck 蓝牙低电量提醒", &ev.summary);
            }
        }
        if !new_events.is_empty() {
            let tick = BluetoothGuardTick {
                running,
                sampled_at: sampled_at.clone(),
                devices: devices.clone(),
                low_count,
                new_events,
            };
            if let Some(cb) = self.inner.tick_cb.lock().clone() {
                cb(&tick);
            }
        }

        BluetoothGuardStatus {
            config: cfg,
            running,
            sampled_at,
            devices,
            low_count,
            with_battery_count: with_bat,
            events: events_copy,
        }
    }

    pub fn update_config(&self, next: BluetoothGuardConfig) -> AppResult<BluetoothGuardStatus> {
        let saved = save_config_to_store(&self.inner.store, next)?;
        {
            let mut g = self.inner.state.lock();
            if g.config.low_threshold_pct != saved.low_threshold_pct
                || g.config.only_connected != saved.only_connected
            {
                g.alerted.clear();
            }
            g.config = saved;
        }
        self.inner.cvar.notify_all();
        Ok(self.scan_and_status(false))
    }

    pub fn clear_events(&self) -> AppResult<()> {
        let mut g = self.inner.state.lock();
        g.events.clear();
        g.alerted.clear();
        drop(g);
        self.inner.store.set_kv(BT_GUARD_EVENTS_KEY, "[]")?;
        Ok(())
    }

    pub fn stop(&self) {
        self.inner.stop.store(true, Ordering::Release);
        self.inner.cvar.notify_all();
    }
}

fn monitor_loop(inner: Arc<Inner>) {
    let helper = BluetoothGuard {
        inner: inner.clone(),
    };
    loop {
        let interval_secs = {
            let mut g = inner.state.lock();
            while !g.config.enabled && !inner.stop.load(Ordering::Acquire) {
                inner.cvar.wait(&mut g);
            }
            if inner.stop.load(Ordering::Acquire) {
                break;
            }
            g.config.interval_secs
        };

        let _ = helper.scan_and_status(true);

        let mut g = inner.state.lock();
        if !inner.stop.load(Ordering::Acquire) && g.config.enabled {
            let _ = inner
                .cvar
                .wait_for(&mut g, Duration::from_secs(interval_secs as u64));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_bt_name_and_infer_kind() {
        assert_eq!(
            clean_bt_device_name("Philips S1009 Hands-Free AG Audio"),
            "Philips S1009"
        );
        assert_eq!(clean_bt_device_name("Sony WH-1000XM5 Stereo"), "Sony WH-1000XM5");
        assert_eq!(infer_bt_kind("MX Master 3S", "Bluetooth"), "mouse");
        assert_eq!(infer_bt_kind("Keychron Q1 Pro", "Bluetooth"), "keyboard");
        assert_eq!(infer_bt_kind("Xbox Wireless Controller", "HIDClass"), "gamepad");
        assert_eq!(infer_bt_kind("iPhone", "Bluetooth"), "phone");
        assert_eq!(infer_bt_kind("Philips S1009", "Bluetooth"), "audio");
    }

    #[test]
    fn merge_nodes_combines_container_profiles() {
        let cid = "6b2f0702-1111-2222-3333-444444444444".to_string();
        let nodes = vec![
            RawNode {
                container_id: cid.clone(),
                instance_id: "BTHENUM\\Dev_1234".into(),
                is_primary_dev: true,
                is_ble: false,
                name: "Philips S1009".into(),
                class_name: "Bluetooth".into(),
                connected: Some(false),
                battery: None,
                last_connected_ft: None,
            },
            RawNode {
                container_id: cid,
                instance_id: "BTHENUM\\{0000111e}".into(),
                is_primary_dev: false,
                is_ble: false,
                name: "Philips S1009 Hands-Free AG".into(),
                class_name: "System".into(),
                connected: Some(true),
                battery: Some(15),
                last_connected_ft: None,
            },
        ];
        let cfg = BluetoothGuardConfig::default();
        let merged = merge_nodes(nodes, &cfg);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].name, "Philips S1009");
        assert_eq!(merged[0].battery_percent, Some(15));
        assert!(merged[0].connected);
        assert!(merged[0].is_low);
    }

    #[test]
    fn low_alert_respects_connected_ignored_and_cooldown() {
        let cfg = BluetoothGuardConfig {
            low_threshold_pct: 20,
            only_connected: true,
            ..Default::default()
        };
        let now = Instant::now();
        assert!(!should_fire_low_alert(10, false, false, &cfg, None, now));
        assert!(!should_fire_low_alert(10, true, true, &cfg, None, now));
        assert!(!should_fire_low_alert(25, true, false, &cfg, None, now));
        assert!(should_fire_low_alert(20, true, false, &cfg, None, now));
        assert!(!should_fire_low_alert(18, true, false, &cfg, Some((now, 20)), now));
        assert!(should_fire_low_alert(
            14,
            true,
            false,
            &cfg,
            Some((now - Duration::from_secs(180), 20)),
            now
        ));
    }

    #[test]
    fn sanitize_bt_config_bounds() {
        let c = sanitize_config(BluetoothGuardConfig {
            enabled: true,
            interval_secs: 5,
            low_threshold_pct: 99,
            only_connected: false,
            notify_windows: true,
            notify_toast: true,
            ignored_ids: vec![" ABC ".into(), "abc".into(), "".into()],
        });
        assert_eq!(c.interval_secs, 60);
        assert_eq!(c.low_threshold_pct, 50);
        assert_eq!(c.ignored_ids, vec!["abc".to_string()]);
    }
}
