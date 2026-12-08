//! Pure-Rust continuous IP change monitor (`IpGuard`).
//!
//! - Strictly opt-in (`enabled` defaults to `false`): zero automatic outbound requests and zero
//!   background wakeups (`Condvar`-parked thread) when disabled.
//! - Local LAN IPv4 detection uses a zero-packet UDP route lookup (`<0.1 ms`, offline-safe).
//! - Public exit IP lookup uses native WinHTTP (`WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY`, so Windows
//!   system proxy and VPN/TUN routes are honored accurately) against fixed HTTPS-443 read-only
//!   endpoints with redirects disabled, strict 16 KB response cap, and `IpAddr::from_str` validation.
//! - Persists baseline IP state & last 100 change events in SQLite `kv_store`, catching overnight
//!   ISP/node changes even across reboots.
//! - Fires native Windows tray balloon notifications (`Shell_NotifyIconW` `NIF_INFO`) when an IP
//!   changes, even after the main WebView2 window has been destroyed to tray.

use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::str::FromStr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local};
use parking_lot::{Condvar, Mutex};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::core::error::{AppError, AppResult};
use crate::core::store::Store;
use crate::core::types::{
    IpChangeEvent, IpGuardConfig, IpGuardSnapshot, IpGuardStatus, IpGuardTick,
};

pub const IP_GUARD_CONFIG_KEY: &str = "ip_guard_config";
pub const IP_GUARD_EVENTS_KEY: &str = "ip_guard_events";
const IP_GUARD_STATE_KEY: &str = "ip_guard_state";
const MAX_STORED_EVENTS: usize = 100;
#[cfg(windows)]
const MAX_IP_RESPONSE_BYTES: usize = 16 * 1024;

pub type IpGuardTickCallback = Arc<dyn Fn(&IpGuardTick, bool) + Send + Sync>;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedIpState {
    #[serde(default)]
    public_ip: Option<String>,
    #[serde(default)]
    public_location: String,
    #[serde(default)]
    public_country: Option<String>,
    #[serde(default)]
    public_source: Option<String>,
    #[serde(default)]
    public_since: Option<String>,
    #[serde(default)]
    lan_ip: Option<String>,
    #[serde(default)]
    lan_is_tun: bool,
    #[serde(default)]
    lan_since: Option<String>,
    #[serde(default)]
    total_changes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicProbeResult {
    pub ip: String,
    pub location: String,
    pub country: Option<String>,
    pub source: String,
}

pub fn sanitize_config(mut cfg: IpGuardConfig) -> IpGuardConfig {
    cfg.interval_secs = cfg.interval_secs.clamp(10, 3600);
    cfg.probe_mode = match cfg.probe_mode.trim().to_ascii_lowercase().as_str() {
        "cn" => "cn".into(),
        _ => "global".into(),
    };
    let trimmed_exp = cfg.expected_public_ip.trim();
    if trimmed_exp.is_empty() {
        cfg.expected_public_ip = String::new();
    } else if let Ok(parsed) = IpAddr::from_str(trimmed_exp) {
        cfg.expected_public_ip = parsed.to_string();
    } else {
        // Reject arbitrary invalid strings silently by clearing.
        cfg.expected_public_ip = String::new();
    }
    if cfg.enabled && !cfg.watch_public && !cfg.watch_lan {
        cfg.watch_lan = true;
    }
    cfg
}

pub fn load_config(store: &Store) -> IpGuardConfig {
    store
        .get_kv(IP_GUARD_CONFIG_KEY)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<IpGuardConfig>(&raw).ok())
        .map(sanitize_config)
        .unwrap_or_default()
}

fn save_config(store: &Store, cfg: &IpGuardConfig) -> AppResult<()> {
    let raw = serde_json::to_string(cfg)
        .map_err(|e| AppError::System(format!("序列化 IP 监控配置失败: {e}")))?;
    store.set_kv(IP_GUARD_CONFIG_KEY, &raw)
}

fn load_events(store: &Store) -> Vec<IpChangeEvent> {
    store
        .get_kv(IP_GUARD_EVENTS_KEY)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<Vec<IpChangeEvent>>(&raw).ok())
        .map(|mut v| {
            v.truncate(MAX_STORED_EVENTS);
            v
        })
        .unwrap_or_default()
}

fn save_events(store: &Store, events: &[IpChangeEvent]) {
    if let Ok(raw) = serde_json::to_string(events) {
        let _ = store.set_kv(IP_GUARD_EVENTS_KEY, &raw);
    }
}

fn load_state(store: &Store) -> PersistedIpState {
    store
        .get_kv(IP_GUARD_STATE_KEY)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<PersistedIpState>(&raw).ok())
        .unwrap_or_default()
}

fn save_state(store: &Store, snap: &IpGuardSnapshot, total_changes: u64) {
    let st = PersistedIpState {
        public_ip: snap.public_ip.clone(),
        public_location: snap.public_location.clone(),
        public_country: snap.public_country.clone(),
        public_source: snap.public_source.clone(),
        public_since: snap.public_since.clone(),
        lan_ip: snap.lan_ip.clone(),
        lan_is_tun: snap.lan_is_tun,
        lan_since: snap.lan_since.clone(),
        total_changes,
    };
    if let Ok(raw) = serde_json::to_string(&st) {
        let _ = store.set_kv(IP_GUARD_STATE_KEY, &raw);
    }
}

/// Masks middle host segment for screenshots/screen sharing while preserving change visibility.
/// E.g. `104.28.14.9` -> `104.28.*.9`, IPv6 `2408:8207::1234` -> `2408:8207:*:1234`.
pub fn mask_ip_addr(ip: &str) -> String {
    let t = ip.trim();
    if let Ok(IpAddr::V4(v4)) = IpAddr::from_str(t) {
        let [a, b, _, d] = v4.octets();
        return format!("{a}.{b}.*.{d}");
    }
    if let Ok(IpAddr::V6(v6)) = IpAddr::from_str(t) {
        let segs = v6.segments();
        return format!("{:x}:{:x}:*:{:x}", segs[0], segs[1], segs[7]);
    }
    t.to_string()
}

/// Detects whether an IPv4 belongs to common virtual TUN / overlay ranges
/// (`198.18.0.0/15` Clash/Meta fake-ip TUN or `100.64.0.0/10` Tailscale/CGNAT).
pub fn is_virtual_tun_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    (a == 198 && (b == 18 || b == 19)) || (a == 100 && (64..=127).contains(&b))
}

/// Zero-packet local kernel routing lookup returning `(primary_ipv4, is_virtual_tun)`.
pub fn detect_local_ipv4() -> (Option<String>, bool) {
    for target in ["223.5.5.5:80", "1.1.1.1:80", "8.8.8.8:80"] {
        if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
            if sock.connect(target).is_ok() {
                if let Ok(addr) = sock.local_addr() {
                    if let IpAddr::V4(v4) = addr.ip() {
                        if !v4.is_loopback() && !v4.is_unspecified() && !v4.is_link_local() {
                            return (Some(v4.to_string()), is_virtual_tun_ipv4(v4));
                        }
                    }
                }
            }
        }
    }
    (None, false)
}

fn validate_public_ip_str(raw: &str) -> Option<String> {
    let parsed = IpAddr::from_str(raw.trim()).ok()?;
    if parsed.is_loopback() || parsed.is_unspecified() || parsed.is_multicast() {
        return None;
    }
    Some(parsed.to_string())
}

fn sanitize_short_tag(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() {
        return None;
    }
    if t == "中国" || t.eq_ignore_ascii_case("China") {
        return Some("CN".into());
    }
    if t.len() <= 3 && t.chars().all(|c| c.is_ascii_alphabetic()) {
        return Some(t.to_ascii_uppercase());
    }
    let short: String = t.chars().take(4).collect();
    Some(short)
}

pub fn parse_ipinfo_json(body: &[u8]) -> Option<PublicProbeResult> {
    let v: Value = serde_json::from_slice(body).ok()?;
    let ip = validate_public_ip_str(v.get("ip").and_then(Value::as_str)?)?;
    let country = v
        .get("country")
        .and_then(Value::as_str)
        .and_then(sanitize_short_tag);
    let city = v
        .get("city")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let region = v
        .get("region")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let org = v
        .get("org")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            // Strip leading "AS13335 " for a cleaner compact location line.
            if let Some(rest) = s.strip_prefix("AS") {
                if let Some(idx) = rest.find(' ') {
                    if rest[..idx].chars().all(|c| c.is_ascii_digit()) {
                        return rest[idx + 1..].trim();
                    }
                }
            }
            s
        });

    let mut place = Vec::new();
    if let Some(ref c) = country {
        place.push(c.as_str());
    }
    if let Some(ct) = city {
        place.push(ct);
    } else if let Some(rg) = region {
        place.push(rg);
    }
    let mut loc = place.join(" ");
    if let Some(o) = org {
        let short_org: String = o.chars().take(36).collect();
        if loc.is_empty() {
            loc = short_org;
        } else {
            loc = format!("{loc} · {short_org}");
        }
    }
    Some(PublicProbeResult {
        ip,
        location: loc,
        country,
        source: "ipinfo.io".into(),
    })
}

pub fn parse_ipip_json(body: &[u8]) -> Option<PublicProbeResult> {
    let v: Value = serde_json::from_slice(body).ok()?;
    let data = v.get("data")?;
    let ip = validate_public_ip_str(data.get("ip").and_then(Value::as_str)?)?;
    let parts: Vec<&str> = data
        .get("location")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let country = parts.first().and_then(|s| sanitize_short_tag(s));
    Some(PublicProbeResult {
        ip,
        location: parts.join(" "),
        country,
        source: "myip.ipip.net".into(),
    })
}

pub fn parse_ipify_json(body: &[u8]) -> Option<PublicProbeResult> {
    let v: Value = serde_json::from_slice(body).ok()?;
    let ip = validate_public_ip_str(v.get("ip").and_then(Value::as_str)?)?;
    Some(PublicProbeResult {
        ip,
        location: String::new(),
        country: None,
        source: "api4.ipify.org".into(),
    })
}

#[cfg(windows)]
fn winhttp_https_get_no_redirect(host: &str, path: &str, timeout_ms: i32) -> AppResult<Vec<u8>> {
    use std::ffi::c_void;
    use windows::core::PCWSTR;
    use windows::Win32::Networking::WinHttp::{
        WinHttpAddRequestHeaders, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen,
        WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData,
        WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
        WINHTTP_ADDREQ_FLAG_ADD, WINHTTP_DISABLE_REDIRECTS, WINHTTP_FLAG_SECURE,
        WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    };

    use crate::core::win_util::to_wide;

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

    let ua_w = to_wide(&format!("WinDeck/{}", env!("CARGO_PKG_VERSION")));
    let h_sess_raw = unsafe {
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
    if h_sess_raw.is_null() {
        return Err(AppError::System("无法初始化 WinHTTP".into()));
    }
    let h_sess = HandleGuard(h_sess_raw);
    unsafe {
        let _ = WinHttpSetTimeouts(h_sess.0, timeout_ms, timeout_ms, timeout_ms, timeout_ms);
    }

    let host_w = to_wide(host);
    let h_conn_raw = unsafe { WinHttpConnect(h_sess.0, PCWSTR(host_w.as_ptr()), 443, 0) };
    if h_conn_raw.is_null() {
        return Err(AppError::System(format!("无法连接 {host}")));
    }
    let h_conn = HandleGuard(h_conn_raw);

    let verb_w = to_wide("GET");
    let path_w = to_wide(path);
    let h_req_raw = unsafe {
        WinHttpOpenRequest(
            h_conn.0,
            PCWSTR(verb_w.as_ptr()),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    };
    if h_req_raw.is_null() {
        return Err(AppError::System(format!("创建请求失败: {host}")));
    }
    let h_req = HandleGuard(h_req_raw);

    // Reject redirects strictly so captive portals cannot redirect to unexpected hosts.
    let mut disable_redir: u32 = WINHTTP_DISABLE_REDIRECTS;
    unsafe {
        let _ = WinHttpSetOption(
            Some(h_req.0),
            WINHTTP_OPTION_DISABLE_FEATURE,
            Some(std::slice::from_raw_parts(
                (&mut disable_redir as *mut u32).cast::<u8>(),
                std::mem::size_of::<u32>(),
            )),
        );
    }

    let hdr_w: Vec<u16> = "Accept: application/json\r\nCache-Control: no-cache\r\n"
        .encode_utf16()
        .collect();
    unsafe {
        let _ = WinHttpAddRequestHeaders(h_req.0, &hdr_w, WINHTTP_ADDREQ_FLAG_ADD);
        WinHttpSendRequest(h_req.0, None, None, 0, 0, 0)
            .map_err(|_| AppError::System(format!("{host} 连接超时或失败")))?;
        WinHttpReceiveResponse(h_req.0, std::ptr::null_mut())
            .map_err(|_| AppError::System(format!("{host} 响应超时")))?;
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
        .map_err(|_| AppError::System(format!("{host} 状态码读取失败")))?;
    }
    if status_code != 200 {
        return Err(AppError::System(format!("{host} 返回 HTTP {status_code}")));
    }

    let mut body = Vec::new();
    loop {
        let mut avail: u32 = 0;
        unsafe {
            WinHttpQueryDataAvailable(h_req.0, &mut avail)
                .map_err(|_| AppError::System(format!("{host} 读取响应失败")))?;
        }
        if avail == 0 {
            break;
        }
        let rem = MAX_IP_RESPONSE_BYTES.saturating_sub(body.len());
        if rem == 0 {
            return Err(AppError::System(format!("{host} 响应超过 16 KB 安全上限")));
        }
        let want = (avail as usize).min(rem).min(4096);
        let mut chunk = vec![0u8; want];
        let mut got: u32 = 0;
        unsafe {
            WinHttpReadData(h_req.0, chunk.as_mut_ptr().cast(), want as u32, &mut got)
                .map_err(|_| AppError::System(format!("{host} 读取数据失败")))?;
        }
        if got == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..got as usize]);
    }
    Ok(body)
}

#[cfg(not(windows))]
fn winhttp_https_get_no_redirect(_host: &str, _path: &str, _timeout_ms: i32) -> AppResult<Vec<u8>> {
    Err(AppError::System("当前平台不支持 WinHTTP".into()))
}

/// Strictly allowlisted public IP probe via native WinHTTP (honors system proxy & TUN/VPN).
pub fn probe_public_ip(probe_mode: &str) -> AppResult<PublicProbeResult> {
    type Parser = fn(&[u8]) -> Option<PublicProbeResult>;
    let endpoints: &[(&str, &str, Parser)] = if probe_mode == "cn" {
        &[
            ("myip.ipip.net", "/json", parse_ipip_json),
            ("api4.ipify.org", "/?format=json", parse_ipify_json),
            ("ipinfo.io", "/json", parse_ipinfo_json),
        ]
    } else {
        &[
            ("ipinfo.io", "/json", parse_ipinfo_json),
            ("api4.ipify.org", "/?format=json", parse_ipify_json),
            ("myip.ipip.net", "/json", parse_ipip_json),
        ]
    };

    let mut last_err = String::new();
    for &(host, path, parser) in endpoints {
        match winhttp_https_get_no_redirect(host, path, 4_500) {
            Ok(bytes) => {
                if let Some(res) = parser(&bytes) {
                    return Ok(res);
                }
                last_err = format!("{host} 返回内容格式无法识别");
            }
            Err(e) => {
                last_err = e.to_string();
            }
        }
    }
    Err(AppError::System(if last_err.is_empty() {
        "无法连接公网 IP 查询服务（请检查网络或代理）".into()
    } else {
        format!("无法获取公网 IP：{last_err}")
    }))
}

fn elapsed_since_iso(iso: Option<&str>, now: DateTime<Local>) -> Option<u64> {
    let parsed = DateTime::parse_from_rfc3339(iso?).ok()?;
    let diff = now.signed_duration_since(parsed.with_timezone(&Local));
    if diff.num_seconds() >= 0 {
        Some(diff.num_seconds() as u64)
    } else {
        None
    }
}

/// Fires a native Windows balloon/toast notification via `Shell_NotifyIconW` (`NIF_INFO`) on a
/// detached short-lived thread so it works even after the main WebView2 window is destroyed.
#[cfg(windows)]
fn send_windows_balloon(title: &str, body: &str, warning: bool, play_sound: bool) {
    let title_s = title.to_string();
    let body_s = body.to_string();
    let _ = std::thread::Builder::new()
        .name("windeck-ip-notify".into())
        .spawn(move || unsafe {
            use std::mem::{size_of, zeroed};
            use windows::core::PCWSTR;
            use windows::Win32::Foundation::HINSTANCE;
            use windows::Win32::System::LibraryLoader::GetModuleHandleW;
            use windows::Win32::UI::Shell::{
                Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_TIP, NIIF_INFO, NIIF_NOSOUND,
                NIIF_WARNING, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, NOTIFYICONDATAW_0,
            };
            use windows::Win32::UI::WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, LoadIconW, HWND_MESSAGE, IDI_INFORMATION,
                IDI_WARNING, WINDOW_EX_STYLE, WINDOW_STYLE,
            };

            fn copy_utf16(dst: &mut [u16], src: &str) {
                dst.fill(0);
                let max = dst.len().saturating_sub(1);
                for (i, ch) in src.encode_utf16().take(max).enumerate() {
                    dst[i] = ch;
                }
            }

            let hinst: HINSTANCE = GetModuleHandleW(PCWSTR::null())
                .map(Into::into)
                .unwrap_or_default();
            let cls: Vec<u16> = "STATIC\0".encode_utf16().collect();
            let Ok(hwnd) = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(cls.as_ptr()),
                PCWSTR::null(),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                None,
                hinst,
                None,
            ) else {
                return;
            };
            if hwnd.is_invalid() {
                return;
            }

            let mut nid: NOTIFYICONDATAW = zeroed();
            nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = 0x5744_4950;
            nid.uFlags = NIF_ICON | NIF_TIP | NIF_INFO;
            nid.hIcon = LoadIconW(
                HINSTANCE::default(),
                if warning { IDI_WARNING } else { IDI_INFORMATION },
            )
            .unwrap_or_default();
            copy_utf16(&mut nid.szTip, "WinDeck IP 监控");
            copy_utf16(&mut nid.szInfoTitle, &title_s);
            copy_utf16(&mut nid.szInfo, &body_s);
            nid.dwInfoFlags = if warning { NIIF_WARNING } else { NIIF_INFO };
            if !play_sound {
                nid.dwInfoFlags |= NIIF_NOSOUND;
            }
            nid.Anonymous = NOTIFYICONDATAW_0 { uTimeout: 8000 };

            let added = Shell_NotifyIconW(NIM_ADD, &nid).as_bool();
            if added {
                std::thread::sleep(Duration::from_secs(9));
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            }
            let _ = DestroyWindow(hwnd);
        });
}

#[cfg(not(windows))]
fn send_windows_balloon(_title: &str, _body: &str, _warning: bool, _play_sound: bool) {}

fn format_notification_body(ev: &IpChangeEvent) -> (String, String, bool) {
    let kind_label = if ev.kind == "public" {
        "公网出口 IP"
    } else {
        "局域网 IP"
    };
    let title = if ev.expected_mismatch {
        format!("WinDeck · {kind_label}偏离预期")
    } else {
        format!("WinDeck · {kind_label}已变更")
    };
    let transition = match ev.old_ip.as_deref() {
        Some(old) => format!("{old} → {}", ev.new_ip),
        None => ev.new_ip.clone(),
    };
    let body = if !ev.new_location.is_empty() {
        format!("{transition}\n归属地：{}", ev.new_location)
    } else {
        transition
    };
    (title, body, ev.expected_mismatch)
}

struct Inner {
    config: IpGuardConfig,
    snapshot: IpGuardSnapshot,
    events: Vec<IpChangeEvent>,
    total_changes: u64,
    next_due: Option<Instant>,
    stopping: bool,
    force_check: bool,
    callback: Option<IpGuardTickCallback>,
}

pub struct IpGuard {
    store: Arc<Store>,
    state: Arc<(Mutex<Inner>, Condvar)>,
    worker: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl IpGuard {
    pub fn new(store: Arc<Store>) -> Arc<Self> {
        let config = load_config(&store);
        let persisted = load_state(&store);
        let events = load_events(&store);
        let (lan_now, lan_tun) = detect_local_ipv4();
        let expected_mismatch = match (
            persisted.public_ip.as_deref(),
            config.expected_public_ip.trim(),
        ) {
            (Some(cur), exp) if !exp.is_empty() => cur != exp,
            _ => false,
        };
        let snapshot = IpGuardSnapshot {
            public_ip: persisted.public_ip,
            public_location: persisted.public_location,
            public_country: persisted.public_country,
            public_source: persisted.public_source,
            public_since: persisted.public_since,
            lan_ip: lan_now.or(persisted.lan_ip),
            lan_is_tun: lan_tun || persisted.lan_is_tun,
            lan_since: persisted.lan_since,
            last_checked_at: None,
            last_error: None,
            consecutive_failures: 0,
            online: true,
            expected_mismatch,
            unread_changes: 0,
        };
        let next_due = if config.enabled {
            // Delay initial auto check slightly (1.2s) so startup tray settles cleanly.
            Some(Instant::now() + Duration::from_millis(1200))
        } else {
            None
        };
        let inner = Inner {
            config,
            snapshot,
            events,
            total_changes: persisted.total_changes,
            next_due,
            stopping: false,
            force_check: false,
            callback: None,
        };
        let state = Arc::new((Mutex::new(inner), Condvar::new()));
        let guard = Arc::new(Self {
            store: store.clone(),
            state: state.clone(),
            worker: Mutex::new(None),
        });

        let weak = Arc::downgrade(&guard);
        let handle = std::thread::Builder::new()
            .name("windeck-ip-guard".into())
            .spawn(move || Self::worker_loop(weak, state))
            .ok();
        *guard.worker.lock() = handle;
        guard
    }

    pub fn set_tick_callback(&self, cb: IpGuardTickCallback) {
        self.state.0.lock().callback = Some(cb);
    }

    pub fn config_snapshot(&self) -> IpGuardConfig {
        self.state.0.lock().config.clone()
    }

    pub fn snapshot_only(&self) -> IpGuardSnapshot {
        self.state.0.lock().snapshot.clone()
    }

    pub fn status(&self) -> IpGuardStatus {
        let g = self.state.0.lock();
        let next_secs = g
            .next_due
            .filter(|_| g.config.enabled)
            .map(|d| d.saturating_duration_since(Instant::now()).as_secs() as u32)
            .unwrap_or(0);
        IpGuardStatus {
            config: g.config.clone(),
            running: g.config.enabled && !g.stopping,
            next_check_in_secs: next_secs,
            snapshot: g.snapshot.clone(),
            total_changes: g.total_changes,
            events: g.events.clone(),
        }
    }

    pub fn update_config(&self, incoming: IpGuardConfig) -> AppResult<IpGuardStatus> {
        let clean = sanitize_config(incoming);
        save_config(&self.store, &clean)?;

        let (lock, cvar) = &*self.state;
        {
            let mut g = lock.lock();
            let was_enabled = g.config.enabled;
            let mode_changed = g.config.probe_mode != clean.probe_mode;
            g.config = clean.clone();
            g.snapshot.expected_mismatch = match (
                g.snapshot.public_ip.as_deref(),
                clean.expected_public_ip.trim(),
            ) {
                (Some(cur), exp) if !exp.is_empty() => cur != exp,
                _ => false,
            };
            if clean.enabled {
                if !was_enabled || mode_changed {
                    g.force_check = true;
                    g.next_due = Some(Instant::now());
                } else {
                    g.next_due =
                        Some(Instant::now() + Duration::from_secs(clean.interval_secs as u64));
                }
            } else {
                g.force_check = false;
                g.next_due = None;
            }
        }
        cvar.notify_all();
        Ok(self.status())
    }

    pub fn toggle_enabled(&self, enabled: bool) -> AppResult<IpGuardStatus> {
        let mut cfg = self.config_snapshot();
        cfg.enabled = enabled;
        self.update_config(cfg)
    }

    pub fn clear_events(&self) -> AppResult<()> {
        let mut g = self.state.0.lock();
        g.events.clear();
        g.snapshot.unread_changes = 0;
        save_events(&self.store, &g.events);
        Ok(())
    }

    pub fn ack_unread(&self) {
        self.state.0.lock().snapshot.unread_changes = 0;
    }

    /// Executes an immediate IP check (always probes public IP when `force_public` is true,
    /// e.g. explicit user click on "立即检测一次"). Safe to call from blocking thread.
    pub fn check_now(&self, force_public: bool) -> IpGuardStatus {
        let cfg = self.config_snapshot();
        let do_public = force_public || cfg.watch_public;
        let do_lan = true;
        self.run_probe_cycle(&cfg, do_public, do_lan);
        self.status()
    }

    pub fn stop(&self) {
        {
            let mut g = self.state.0.lock();
            g.stopping = true;
        }
        self.state.1.notify_all();
        if let Some(h) = self.worker.lock().take() {
            let _ = h.join();
        }
    }

    fn worker_loop(weak: std::sync::Weak<Self>, state: Arc<(Mutex<Inner>, Condvar)>) {
        let (lock, cvar) = &*state;
        loop {
            let cfg_opt = {
                let mut g = lock.lock();
                loop {
                    if g.stopping {
                        return;
                    }
                    if !g.config.enabled {
                        // Zero wakeups when disabled!
                        cvar.wait(&mut g);
                        continue;
                    }
                    if g.force_check {
                        g.force_check = false;
                        break Some(g.config.clone());
                    }
                    let now = Instant::now();
                    let due = g.next_due.unwrap_or(now);
                    if now >= due {
                        break Some(g.config.clone());
                    }
                    let wait_for = due.saturating_duration_since(now);
                    let _ = cvar.wait_for(&mut g, wait_for);
                }
            };
            let Some(cfg) = cfg_opt else {
                return;
            };
            let Some(this) = weak.upgrade() else {
                return;
            };
            this.run_probe_cycle(&cfg, cfg.watch_public, cfg.watch_lan);
        }
    }

    fn run_probe_cycle(&self, cfg: &IpGuardConfig, do_public: bool, do_lan: bool) {
        let lan_res = if do_lan {
            Some(detect_local_ipv4())
        } else {
            None
        };
        let pub_res = if do_public {
            Some(probe_public_ip(&cfg.probe_mode))
        } else {
            None
        };

        let now = Local::now();
        let now_iso = now.to_rfc3339();
        let mut notify_list: Vec<IpChangeEvent> = Vec::new();

        let (tick, cb_opt, should_flash_ball) = {
            let mut g = self.state.0.lock();
            let live_cfg = g.config.clone();
            let mut new_events: Vec<IpChangeEvent> = Vec::new();
            let mut real_change_happened = false;

            if let Some((lan_ip, is_tun)) = lan_res {
                g.snapshot.lan_is_tun = is_tun;
                if let Some(new_lan) = lan_ip {
                    match g.snapshot.lan_ip.clone() {
                        None => {
                            g.snapshot.lan_ip = Some(new_lan.clone());
                            g.snapshot.lan_since = Some(now_iso.clone());
                        }
                        Some(old_lan) if old_lan != new_lan => {
                            let dur = elapsed_since_iso(g.snapshot.lan_since.as_deref(), now);
                            let ev = IpChangeEvent {
                                id: Uuid::new_v4().to_string(),
                                timestamp: now_iso.clone(),
                                kind: "lan".into(),
                                old_ip: Some(old_lan),
                                new_ip: new_lan.clone(),
                                old_location: String::new(),
                                new_location: if is_tun {
                                    "虚拟网卡 / TUN 路由".into()
                                } else {
                                    "本地局域网".into()
                                },
                                source: "local-route".into(),
                                prev_duration_secs: dur,
                                expected_mismatch: false,
                                note: if is_tun {
                                    "局域网/路由出口切换为 TUN/虚拟网卡".into()
                                } else {
                                    "局域网 IPv4 发生变更".into()
                                },
                            };
                            g.snapshot.lan_ip = Some(new_lan);
                            g.snapshot.lan_since = Some(now_iso.clone());
                            if live_cfg.watch_lan {
                                g.total_changes += 1;
                                g.snapshot.unread_changes =
                                    g.snapshot.unread_changes.saturating_add(1);
                                real_change_happened = true;
                                new_events.push(ev.clone());
                                notify_list.push(ev);
                            }
                        }
                        Some(_) => {
                            if g.snapshot.lan_since.is_none() {
                                g.snapshot.lan_since = Some(now_iso.clone());
                            }
                        }
                    }
                }
            }

            if let Some(res) = pub_res {
                match res {
                    Ok(pr) => {
                        g.snapshot.online = true;
                        g.snapshot.consecutive_failures = 0;
                        g.snapshot.last_error = None;
                        let exp = live_cfg.expected_public_ip.trim();
                        let mismatch = !exp.is_empty() && pr.ip != exp;
                        g.snapshot.expected_mismatch = mismatch;

                        match g.snapshot.public_ip.clone() {
                            None => {
                                let ev = IpChangeEvent {
                                    id: Uuid::new_v4().to_string(),
                                    timestamp: now_iso.clone(),
                                    kind: "public".into(),
                                    old_ip: None,
                                    new_ip: pr.ip.clone(),
                                    old_location: String::new(),
                                    new_location: pr.location.clone(),
                                    source: pr.source.clone(),
                                    prev_duration_secs: None,
                                    expected_mismatch: mismatch,
                                    note: if mismatch {
                                        format!("首次记录（偏离预期 {exp}）")
                                    } else {
                                        "首次记录基准公网 IP".into()
                                    },
                                };
                                g.snapshot.public_ip = Some(pr.ip);
                                g.snapshot.public_location = pr.location;
                                g.snapshot.public_country = pr.country;
                                g.snapshot.public_source = Some(pr.source);
                                g.snapshot.public_since = Some(now_iso.clone());
                                new_events.push(ev);
                            }
                            Some(old_ip) if old_ip != pr.ip => {
                                let dur =
                                    elapsed_since_iso(g.snapshot.public_since.as_deref(), now);
                                let old_loc = g.snapshot.public_location.clone();
                                let ev = IpChangeEvent {
                                    id: Uuid::new_v4().to_string(),
                                    timestamp: now_iso.clone(),
                                    kind: "public".into(),
                                    old_ip: Some(old_ip),
                                    new_ip: pr.ip.clone(),
                                    old_location: old_loc,
                                    new_location: pr.location.clone(),
                                    source: pr.source.clone(),
                                    prev_duration_secs: dur,
                                    expected_mismatch: mismatch,
                                    note: if mismatch {
                                        format!("公网 IP 已变更且偏离预期 ({exp})")
                                    } else {
                                        "公网出口 IP 已变更".into()
                                    },
                                };
                                g.snapshot.public_ip = Some(pr.ip);
                                g.snapshot.public_location = pr.location;
                                g.snapshot.public_country = pr.country;
                                g.snapshot.public_source = Some(pr.source);
                                g.snapshot.public_since = Some(now_iso.clone());
                                g.total_changes += 1;
                                g.snapshot.unread_changes =
                                    g.snapshot.unread_changes.saturating_add(1);
                                real_change_happened = true;
                                new_events.push(ev.clone());
                                notify_list.push(ev);
                            }
                            Some(_) => {
                                // Same IP — refresh location/country/source metadata if richer.
                                if !pr.location.is_empty() {
                                    g.snapshot.public_location = pr.location;
                                }
                                if pr.country.is_some() {
                                    g.snapshot.public_country = pr.country;
                                }
                                g.snapshot.public_source = Some(pr.source);
                                if g.snapshot.public_since.is_none() {
                                    g.snapshot.public_since = Some(now_iso.clone());
                                }
                            }
                        }
                    }
                    Err(e) => {
                        g.snapshot.consecutive_failures =
                            g.snapshot.consecutive_failures.saturating_add(1);
                        g.snapshot.online = false;
                        g.snapshot.last_error = Some(e.to_string());
                    }
                }
            }

            g.snapshot.last_checked_at = Some(now_iso);
            if !new_events.is_empty() {
                for ev in new_events.iter().rev() {
                    g.events.insert(0, ev.clone());
                }
                g.events.truncate(MAX_STORED_EVENTS);
                save_events(&self.store, &g.events);
            }
            save_state(&self.store, &g.snapshot, g.total_changes);

            if g.config.enabled {
                g.next_due =
                    Some(Instant::now() + Duration::from_secs(g.config.interval_secs as u64));
            }
            let next_secs = if g.config.enabled {
                g.config.interval_secs
            } else {
                0
            };
            let tick = IpGuardTick {
                running: g.config.enabled && !g.stopping,
                next_check_in_secs: next_secs,
                snapshot: g.snapshot.clone(),
                total_changes: g.total_changes,
                new_events,
            };
            let flash = real_change_happened && live_cfg.notify_float_ball;
            (tick, g.callback.clone(), flash)
        };

        if cfg.notify_windows {
            for ev in &notify_list {
                let (title, body, warn) = format_notification_body(ev);
                send_windows_balloon(&title, &body, warn, cfg.sound_on_change);
            }
        }
        if let Some(cb) = cb_opt {
            cb(&tick, should_flash_ball);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_ip_guard_config_clamps_and_validates_ip() {
        let dirty = IpGuardConfig {
            enabled: true,
            interval_secs: 2,
            watch_public: false,
            watch_lan: false,
            probe_mode: "mars".into(),
            notify_windows: true,
            notify_float_ball: true,
            notify_toast: true,
            sound_on_change: false,
            mask_ip_in_ui: false,
            expected_public_ip: "not-an-ip".into(),
        };
        let clean = sanitize_config(dirty);
        assert_eq!(clean.interval_secs, 10);
        assert_eq!(clean.probe_mode, "global");
        assert!(clean.watch_lan);
        assert_eq!(clean.expected_public_ip, "");

        let valid = sanitize_config(IpGuardConfig {
            expected_public_ip: " 1.2.3.4 ".into(),
            probe_mode: "CN".into(),
            interval_secs: 99999,
            ..Default::default()
        });
        assert_eq!(valid.expected_public_ip, "1.2.3.4");
        assert_eq!(valid.probe_mode, "cn");
        assert_eq!(valid.interval_secs, 3600);
    }

    #[test]
    fn parses_all_three_public_ip_json_formats() {
        let ipinfo = br#"{"ip":"104.28.14.9","city":"Tokyo","region":"Tokyo","country":"JP","org":"AS13335 Cloudflare, Inc."}"#;
        let r1 = parse_ipinfo_json(ipinfo).unwrap();
        assert_eq!(r1.ip, "104.28.14.9");
        assert_eq!(r1.country.as_deref(), Some("JP"));
        assert_eq!(r1.location, "JP Tokyo · Cloudflare, Inc.");
        assert_eq!(r1.source, "ipinfo.io");

        let ipip = r#"{"ret":"ok","data":{"ip":"223.104.1.8","location":["中国","上海","上海","","移动"]}}"#.as_bytes();
        let r2 = parse_ipip_json(ipip).unwrap();
        assert_eq!(r2.ip, "223.104.1.8");
        assert_eq!(r2.country.as_deref(), Some("CN"));
        assert_eq!(r2.location, "中国 上海 上海 移动");

        let ipify = br#"{"ip":"1.1.1.1"}"#;
        let r3 = parse_ipify_json(ipify).unwrap();
        assert_eq!(r3.ip, "1.1.1.1");

        // Reject bogus / loopback / captive-portal payloads.
        assert!(parse_ipify_json(br#"{"ip":"127.0.0.1"}"#).is_none());
        assert!(parse_ipify_json(br#"{"ip":"<html>login</html>"}"#).is_none());
    }

    #[test]
    fn masks_ipv4_and_ipv6_and_detects_tun() {
        assert_eq!(mask_ip_addr("104.28.14.9"), "104.28.*.9");
        assert_eq!(mask_ip_addr("2408:8207::1234"), "2408:8207:*:1234");
        assert!(is_virtual_tun_ipv4(Ipv4Addr::new(198, 18, 0, 1)));
        assert!(is_virtual_tun_ipv4(Ipv4Addr::new(100, 100, 1, 2)));
        assert!(!is_virtual_tun_ipv4(Ipv4Addr::new(192, 168, 50, 10)));
    }
}
