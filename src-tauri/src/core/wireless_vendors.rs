//! Verified read-only 2.4G / USB wireless peripheral battery drivers by vendor.
//!
//! Every PID, report ID, command byte, and response offset in this module is derived from
//! upstream open-source hardware drivers (HeadsetControl, OpenRazer, rog-battery, rivalcfg,
//! ATK_tray, 2.4G-Battery-Tray, AreYouLowBattery, Linux `hid-nintendo`).
//! Only read-only query or passive-listen operations are ever executed — never device writes
//! that alter settings or flash storage. Zero Tauri framework imports, zero extra crates.

use crate::core::wireless_hid::{logi_voltage_to_percent, DecodedBattery};

/// Parses USB interface number `mi_XX` (hex) from a Windows HID interface path.
/// Returns `Some(0)` if the path has no `mi_` segment (single-interface USB device).
pub fn parse_hid_interface_num(path: &str) -> Option<u8> {
    let low = path.to_ascii_lowercase();
    if let Some(pos) = low.find("&mi_") {
        let hex = low.get(pos + 4..pos + 6)?;
        u8::from_str_radix(hex, 16).ok()
    } else if low.contains("vid_") {
        Some(0)
    } else {
        None
    }
}

/// Parses HID top-level collection tag (`col01`..`col09`) from a Windows HID path.
pub fn parse_hid_collection(path: &str) -> Option<&'static str> {
    let low = path.to_ascii_lowercase();
    let seg = low.split('#').nth(1)?;
    [
        "col01", "col02", "col03", "col04", "col05", "col06", "col07", "col08", "col09",
    ]
    .into_iter()
    .find(|c| seg.ends_with(&format!("&{c}")))
}

/// Normalizes a raw Win32 `ReadFile` HID input buffer to match `hidapi`'s Windows convention:
/// when a device uses unnumbered reports (`report_id == 0`), Win32 prepends a `0x00` byte
/// whereas `hidapi` strips it. Numbered reports keep `raw[0] == report_id`.
pub fn normalize_unnumbered_read(raw: &[u8]) -> &[u8] {
    if raw.first() == Some(&0x00) && raw.len() > 1 {
        &raw[1..]
    } else {
        raw
    }
}

/// Linear integer map clamped to `0..=100%`.
pub fn map_range_pct(val: u8, min_v: u8, max_v: u8) -> u8 {
    if max_v <= min_v {
        return 0;
    }
    let clamped = val.clamp(min_v, max_v) as u32;
    let lo = min_v as u32;
    let span = (max_v - min_v) as u32;
    (((clamped - lo) * 100 + span / 2) / span).min(100) as u8
}

// ==================== ASUS ROG (VID 0x0B05, verified via rog-battery) ====================

pub const ASUS_VID: u16 = 0x0B05;
pub const ASUS_OMNI_PID: u16 = 0x1ACE;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RogConn {
    Omni,
    Receiver,
    Wired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RogIface {
    Mi(u8),
    Col(u8, &'static str),
    VendorFf00,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RogProto {
    /// `12 01`: battery % at `bat_idx`, charging when `reply[9] == 1`.
    Keyboard { bat_idx: usize },
    /// `12 07`: battery at `bat_idx` * `scale`, charging when `reply[10] != 0`.
    Mouse { bat_idx: usize, scale: u8 },
}

#[derive(Debug, Clone, Copy)]
pub struct RogModel {
    pub pid: u16,
    pub name: &'static str,
    pub conn: RogConn,
    pub iface: RogIface,
    pub report_id: u8,
    pub report_len: usize,
    pub proto: RogProto,
}

const fn rog_m(
    pid: u16,
    name: &'static str,
    conn: RogConn,
    iface: RogIface,
    report_id: u8,
    report_len: usize,
    proto: RogProto,
) -> RogModel {
    RogModel {
        pid,
        name,
        conn,
        iface,
        report_id,
        report_len,
        proto,
    }
}

const ROG_KBD: RogProto = RogProto::Keyboard { bat_idx: 6 };
const ROG_FALCHION: RogProto = RogProto::Keyboard { bat_idx: 11 };
const ROG_MOUSE: RogProto = RogProto::Mouse { bat_idx: 5, scale: 1 };
const ROG_MOUSE_GAUGE: RogProto = RogProto::Mouse { bat_idx: 5, scale: 25 };
const ROG_STRIX_CARRY: RogProto = RogProto::Mouse { bat_idx: 7, scale: 25 };

pub const ROG_MODELS: &[RogModel] = &[
    // Keyboards
    rog_m(0x1A85, "ROG Azoth", RogConn::Omni, RogIface::Col(2, "col02"), 0x02, 64, ROG_KBD),
    rog_m(0x1A85, "ROG Azoth", RogConn::Receiver, RogIface::Mi(1), 0x00, 65, ROG_KBD),
    rog_m(0x1A83, "ROG Azoth", RogConn::Wired, RogIface::Mi(1), 0x00, 65, ROG_KBD),
    rog_m(0x1B42, "ROG Azoth Extreme", RogConn::Omni, RogIface::Col(2, "col02"), 0x02, 64, ROG_KBD),
    rog_m(0x1B3F, "ROG Azoth Extreme", RogConn::Wired, RogIface::Mi(1), 0x00, 65, ROG_KBD),
    rog_m(0x1CF1, "ROG Azoth Extreme SE", RogConn::Omni, RogIface::Col(2, "col02"), 0x02, 64, ROG_KBD),
    rog_m(0x1CEF, "ROG Azoth Extreme SE", RogConn::Wired, RogIface::Mi(1), 0x00, 65, ROG_KBD),
    rog_m(0x1C25, "ROG Azoth X", RogConn::Receiver, RogIface::Mi(1), 0x00, 65, ROG_KBD),
    rog_m(0x1C24, "ROG Azoth X", RogConn::Wired, RogIface::Mi(1), 0x00, 65, ROG_KBD),
    rog_m(0x196B, "ROG Claymore II", RogConn::Wired, RogIface::VendorFf00, 0x00, 65, ROG_KBD),
    rog_m(0x193E, "ROG Falchion", RogConn::Receiver, RogIface::Mi(1), 0x00, 65, ROG_FALCHION),
    rog_m(0x193C, "ROG Falchion", RogConn::Wired, RogIface::Mi(1), 0x00, 65, ROG_FALCHION),
    rog_m(0x1B04, "ROG Falchion RX", RogConn::Wired, RogIface::VendorFf00, 0x00, 65, ROG_FALCHION),
    rog_m(0x1B06, "ROG Falchion RX Low Profile", RogConn::Omni, RogIface::Col(2, "col02"), 0x02, 64, ROG_FALCHION),
    rog_m(0x1AB0, "ROG Strix Scope II 96", RogConn::Omni, RogIface::Col(2, "col02"), 0x02, 64, ROG_KBD),
    rog_m(0x1AAE, "ROG Strix Scope II 96", RogConn::Wired, RogIface::Mi(1), 0x00, 65, ROG_KBD),
    rog_m(0x1B7A, "ROG Strix Scope II 96 RX", RogConn::Omni, RogIface::Col(2, "col02"), 0x02, 64, ROG_KBD),
    rog_m(0x1B78, "ROG Strix Scope II 96 RX", RogConn::Wired, RogIface::Mi(1), 0x00, 65, ROG_KBD),
    rog_m(0x1A07, "ROG Strix Scope RX TKL", RogConn::Receiver, RogIface::VendorFf00, 0x00, 65, ROG_KBD),
    // Mice
    rog_m(0x18E5, "ROG Chakram", RogConn::Receiver, RogIface::Mi(0), 0x00, 65, ROG_MOUSE_GAUGE),
    rog_m(0x18E3, "ROG Chakram", RogConn::Wired, RogIface::Mi(0), 0x00, 65, ROG_MOUSE_GAUGE),
    rog_m(0x1A1A, "ROG Chakram X", RogConn::Receiver, RogIface::Mi(0), 0x00, 65, ROG_MOUSE),
    rog_m(0x1A18, "ROG Chakram X", RogConn::Wired, RogIface::Mi(0), 0x00, 65, ROG_MOUSE),
    rog_m(0x18A0, "ROG Gladius II Wireless", RogConn::Receiver, RogIface::Mi(2), 0x00, 65, ROG_MOUSE_GAUGE),
    rog_m(0x197F, "ROG Gladius III Wireless", RogConn::Receiver, RogIface::Mi(0), 0x00, 65, ROG_MOUSE),
    rog_m(0x197D, "ROG Gladius III Wireless", RogConn::Wired, RogIface::Mi(0), 0x00, 65, ROG_MOUSE),
    rog_m(0x1A72, "ROG Gladius III Aimpoint", RogConn::Omni, RogIface::Col(2, "col03"), 0x03, 64, ROG_MOUSE),
    rog_m(0x1A72, "ROG Gladius III Aimpoint", RogConn::Receiver, RogIface::Mi(0), 0x00, 65, ROG_MOUSE),
    rog_m(0x1A70, "ROG Gladius III Aimpoint", RogConn::Wired, RogIface::Mi(0), 0x00, 65, ROG_MOUSE),
    rog_m(0x1B0C, "ROG Gladius III Aimpoint EVA-02", RogConn::Receiver, RogIface::Mi(0), 0x00, 65, ROG_MOUSE),
    rog_m(0x1B0A, "ROG Gladius III Aimpoint EVA-02", RogConn::Wired, RogIface::Mi(0), 0x00, 65, ROG_MOUSE),
    rog_m(0x1A94, "ROG Harpe Ace Aim Lab", RogConn::Omni, RogIface::Col(2, "col03"), 0x03, 64, ROG_MOUSE),
    rog_m(0x1A94, "ROG Harpe Ace Aim Lab", RogConn::Receiver, RogIface::Mi(0), 0x00, 65, ROG_MOUSE),
    rog_m(0x1A92, "ROG Harpe Ace Aim Lab", RogConn::Wired, RogIface::Mi(0), 0x00, 65, ROG_MOUSE),
    rog_m(0x1B68, "ROG Harpe Ace Extreme", RogConn::Omni, RogIface::Col(2, "col03"), 0x03, 64, ROG_MOUSE),
    rog_m(0x1B69, "ROG Harpe Ace Extreme", RogConn::Omni, RogIface::Col(2, "col03"), 0x03, 64, ROG_MOUSE),
    rog_m(0x1B67, "ROG Harpe Ace Extreme", RogConn::Wired, RogIface::Mi(0), 0x00, 65, ROG_MOUSE),
    rog_m(0x1B65, "ROG Harpe Ace Mini", RogConn::Omni, RogIface::Col(2, "col03"), 0x03, 64, ROG_MOUSE),
    rog_m(0x1B63, "ROG Harpe Ace Mini", RogConn::Wired, RogIface::Mi(0), 0x00, 64, ROG_MOUSE),
    rog_m(0x1AD0, "ROG Harpe II Ace", RogConn::Receiver, RogIface::Col(2, "col03"), 0x03, 64, ROG_MOUSE),
    rog_m(0x1C69, "ROG Harpe II Ace", RogConn::Wired, RogIface::Mi(0), 0x00, 64, ROG_MOUSE),
    rog_m(0x1960, "ROG Keris Wireless", RogConn::Receiver, RogIface::Mi(0), 0x00, 65, ROG_MOUSE_GAUGE),
    rog_m(0x195E, "ROG Keris Wireless", RogConn::Wired, RogIface::Mi(0), 0x00, 65, ROG_MOUSE_GAUGE),
    rog_m(0x1A59, "ROG Keris Wireless EVA", RogConn::Receiver, RogIface::Mi(0), 0x00, 65, ROG_MOUSE_GAUGE),
    rog_m(0x1A57, "ROG Keris Wireless EVA", RogConn::Wired, RogIface::Mi(0), 0x00, 65, ROG_MOUSE_GAUGE),
    rog_m(0x1A68, "ROG Keris Wireless Aimpoint", RogConn::Omni, RogIface::Col(2, "col03"), 0x03, 64, ROG_MOUSE),
    rog_m(0x1A6A, "ROG Keris Wireless Aimpoint", RogConn::Omni, RogIface::Col(2, "col03"), 0x03, 64, ROG_MOUSE),
    rog_m(0x1A68, "ROG Keris Wireless Aimpoint", RogConn::Receiver, RogIface::Mi(0), 0x00, 65, ROG_MOUSE),
    rog_m(0x1A66, "ROG Keris Wireless Aimpoint", RogConn::Wired, RogIface::Mi(0), 0x00, 65, ROG_MOUSE),
    rog_m(0x1B1A, "ROG Keris II Ace", RogConn::Omni, RogIface::Col(2, "col03"), 0x03, 64, ROG_MOUSE),
    rog_m(0x1B18, "ROG Keris II Ace", RogConn::Omni, RogIface::Col(2, "col03"), 0x03, 64, ROG_MOUSE),
    rog_m(0x1B16, "ROG Keris II Ace", RogConn::Wired, RogIface::Mi(0), 0x00, 65, ROG_MOUSE),
    rog_m(0x1C0E, "ROG Keris II Origin", RogConn::Omni, RogIface::Col(2, "col03"), 0x03, 64, ROG_MOUSE),
    rog_m(0x1C0C, "ROG Keris II Origin", RogConn::Wired, RogIface::Mi(0), 0x00, 64, ROG_MOUSE),
    rog_m(0x1D4E, "ROG Keris II Origin KJP", RogConn::Omni, RogIface::Col(2, "col03"), 0x03, 64, ROG_MOUSE),
    rog_m(0x1D4C, "ROG Keris II Origin KJP", RogConn::Wired, RogIface::Mi(0), 0x00, 64, ROG_MOUSE),
    rog_m(0x1908, "ROG Pugio II", RogConn::Receiver, RogIface::Mi(0), 0x00, 65, ROG_MOUSE_GAUGE),
    rog_m(0x1906, "ROG Pugio II", RogConn::Wired, RogIface::Mi(0), 0x00, 65, ROG_MOUSE_GAUGE),
    rog_m(0x1979, "ROG Spatha X", RogConn::Receiver, RogIface::Mi(0), 0x00, 65, ROG_MOUSE),
    rog_m(0x1977, "ROG Spatha X", RogConn::Wired, RogIface::Mi(0), 0x00, 65, ROG_MOUSE),
    rog_m(0x18B4, "ROG Strix Carry", RogConn::Receiver, RogIface::Mi(1), 0x00, 65, ROG_STRIX_CARRY),
    rog_m(0x1949, "ROG Strix Impact II Wireless", RogConn::Receiver, RogIface::Mi(0), 0x00, 65, ROG_MOUSE_GAUGE),
    rog_m(0x1947, "ROG Strix Impact II Wireless", RogConn::Wired, RogIface::Mi(0), 0x00, 65, ROG_MOUSE_GAUGE),
    rog_m(0x1AD7, "ROG Strix Impact III Wireless", RogConn::Omni, RogIface::Col(2, "col03"), 0x03, 64, ROG_MOUSE),
];

/// Parses an ASUS ROG reply buffer with `reply[0] == report_id`.
/// Returns `Ok(Some(bat))` when awake, `Ok(None)` when receiver says asleep (`FF AA` or mouse `0%` uncharged).
pub fn decode_rog_reply(reply: &[u8], proto: RogProto) -> Option<Option<DecodedBattery>> {
    if reply.len() < 12 {
        return None;
    }
    if reply[1] == 0xFF && reply[2] == 0xAA {
        return Some(None);
    }
    match proto {
        RogProto::Keyboard { bat_idx } => {
            if reply.len() <= bat_idx || reply[bat_idx] > 100 {
                return None;
            }
            let pct = reply[bat_idx];
            let charging = reply[9] == 1;
            Some(Some(DecodedBattery {
                percent: Some(pct),
                charging_status: if charging && pct >= 100 {
                    "full"
                } else if charging {
                    "charging"
                } else {
                    "discharging"
                },
                rechargeable: Some(true),
                voltage_mv: None,
                is_approximate: false,
                note: None,
            }))
        }
        RogProto::Mouse { bat_idx, scale } => {
            if reply.len() <= bat_idx {
                return None;
            }
            let raw = reply[bat_idx];
            if scale == 1 && raw > 100 {
                return None;
            }
            if scale > 1 && raw > 4 {
                return None;
            }
            let pct = raw.saturating_mul(scale).min(100);
            let charging = reply[10] != 0;
            if pct == 0 && !charging {
                return Some(None);
            }
            Some(Some(DecodedBattery {
                percent: Some(pct),
                charging_status: if charging && pct >= 100 {
                    "full"
                } else if charging {
                    "charging"
                } else {
                    "discharging"
                },
                rechargeable: Some(true),
                voltage_mv: None,
                is_approximate: scale > 1,
                note: (scale > 1).then(|| "固件 4 档粗略电量".into()),
            }))
        }
    }
}

/// Parses paired child PIDs from ROG OMNI `[0x01, 0xA0, 0x00]` reply (`reply[5..]` LE pairs every 4 bytes).
pub fn parse_rog_omni_paired_pids(reply: &[u8]) -> Vec<u16> {
    if reply.len() < 9 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for slot in reply[5..].chunks_exact(4) {
        let pid = u16::from_le_bytes([slot[0], slot[1]]);
        if pid == 0 {
            break;
        }
        out.push(pid);
    }
    out
}

// ==================== SteelSeries Headsets & Mice (VID 0x1038) ====================

pub const STEELSERIES_VID: u16 = 0x1038;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SsHeadsetFamily {
    Arctis1,       // req [0x06, 0x12], resp[2]==0x01 offline, resp[3]=0..100
    Arctis7,       // req [0x06, 0x18], resp[2]=0..100
    Arctis7Plus,   // req [0x00, 0xB0], resp[1]==0x01 offline, resp[2]=0..4, resp[3]==0x01 chg
    Arctis9,       // req [0x00, 0x20], resp[3]=0x64..0x9A, resp[4]==0x01 chg
    ArctisProW,    // status [0x41,0xAA] resp[0]==0x02 offline; bat [0x40,0xAA] resp[0]=0..4
    GameBuds,      // req [0x00, 0xB0], resp[3]/resp[4]==0x03 active, resp[5]/resp[6]=L/R %
    Nova3pOr5,     // req [0x00, 0xB0], resp[1]==0x02 offline, resp[3]=0..100, resp[4]==0x01 chg
    Nova7Discrete, // req [0x00, 0xB0], resp[3]==0x00 offline, 0x01|0x02 chg, resp[2]=0..4
    Nova7Percent,  // req [0x00, 0xB0], resp[3]==0x00 offline, 0x01|0x02 chg, resp[2]=0..100
    NovaProW,      // req [0x06, 0xB0], resp[15]==0x01 offline, 0x02 chg, resp[6]=0..8
}

#[derive(Debug, Clone, Copy)]
pub struct SsHeadsetSpec {
    pub pid: u16,
    pub name: &'static str,
    pub family: SsHeadsetFamily,
    pub usage_page: Option<u16>,
    pub iface: Option<u8>,
}

pub const SS_HEADSETS: &[SsHeadsetSpec] = &[
    // Arctis 1 / 7P / 7X
    SsHeadsetSpec { pid: 0x12B3, name: "SteelSeries Arctis 1 Wireless", family: SsHeadsetFamily::Arctis1, usage_page: Some(0xFF43), iface: Some(3) },
    SsHeadsetSpec { pid: 0x12B6, name: "SteelSeries Arctis 1 Wireless Xbox", family: SsHeadsetFamily::Arctis1, usage_page: Some(0xFF43), iface: Some(3) },
    SsHeadsetSpec { pid: 0x12D5, name: "SteelSeries Arctis 7P", family: SsHeadsetFamily::Arctis1, usage_page: Some(0xFF43), iface: Some(3) },
    SsHeadsetSpec { pid: 0x12D7, name: "SteelSeries Arctis 7X", family: SsHeadsetFamily::Arctis1, usage_page: Some(0xFF43), iface: Some(3) },
    // Arctis 7 / Pro 2019
    SsHeadsetSpec { pid: 0x1260, name: "SteelSeries Arctis 7", family: SsHeadsetFamily::Arctis7, usage_page: Some(0xFF43), iface: Some(5) },
    SsHeadsetSpec { pid: 0x12AD, name: "SteelSeries Arctis 7 (2019)", family: SsHeadsetFamily::Arctis7, usage_page: Some(0xFF43), iface: Some(5) },
    SsHeadsetSpec { pid: 0x1252, name: "SteelSeries Arctis Pro (2019)", family: SsHeadsetFamily::Arctis7, usage_page: Some(0xFF43), iface: Some(5) },
    // Arctis 7+
    SsHeadsetSpec { pid: 0x220E, name: "SteelSeries Arctis 7+", family: SsHeadsetFamily::Arctis7Plus, usage_page: Some(0xFFC0), iface: Some(3) },
    SsHeadsetSpec { pid: 0x2212, name: "SteelSeries Arctis 7+ PS5", family: SsHeadsetFamily::Arctis7Plus, usage_page: Some(0xFFC0), iface: Some(3) },
    SsHeadsetSpec { pid: 0x2216, name: "SteelSeries Arctis 7+ Xbox", family: SsHeadsetFamily::Arctis7Plus, usage_page: Some(0xFFC0), iface: Some(3) },
    SsHeadsetSpec { pid: 0x2236, name: "SteelSeries Arctis 7+ Destiny", family: SsHeadsetFamily::Arctis7Plus, usage_page: Some(0xFFC0), iface: Some(3) },
    // Arctis 9
    SsHeadsetSpec { pid: 0x12C2, name: "SteelSeries Arctis 9", family: SsHeadsetFamily::Arctis9, usage_page: None, iface: Some(0) },
    SsHeadsetSpec { pid: 0x12C4, name: "SteelSeries Arctis 9", family: SsHeadsetFamily::Arctis9, usage_page: None, iface: Some(0) },
    // Arctis Pro Wireless
    SsHeadsetSpec { pid: 0x1290, name: "SteelSeries Arctis Pro Wireless", family: SsHeadsetFamily::ArctisProW, usage_page: None, iface: Some(0) },
    // Arctis GameBuds
    SsHeadsetSpec { pid: 0x230A, name: "SteelSeries Arctis GameBuds", family: SsHeadsetFamily::GameBuds, usage_page: Some(0xFFC0), iface: Some(3) },
    // Nova 3P / 3X & Nova 5 / 5X
    SsHeadsetSpec { pid: 0x2269, name: "SteelSeries Arctis Nova 3P Wireless", family: SsHeadsetFamily::Nova3pOr5, usage_page: Some(0xFFC0), iface: Some(3) },
    SsHeadsetSpec { pid: 0x226D, name: "SteelSeries Arctis Nova 3X Wireless", family: SsHeadsetFamily::Nova3pOr5, usage_page: Some(0xFFC0), iface: Some(3) },
    SsHeadsetSpec { pid: 0x2232, name: "SteelSeries Arctis Nova 5", family: SsHeadsetFamily::Nova3pOr5, usage_page: Some(0xFFC0), iface: Some(3) },
    SsHeadsetSpec { pid: 0x2253, name: "SteelSeries Arctis Nova 5X", family: SsHeadsetFamily::Nova3pOr5, usage_page: Some(0xFFC0), iface: Some(3) },
    // Nova 7 / 7P / 7X (original discrete 0..4)
    SsHeadsetSpec { pid: 0x2202, name: "SteelSeries Arctis Nova 7", family: SsHeadsetFamily::Nova7Discrete, usage_page: Some(0xFFC0), iface: Some(3) },
    SsHeadsetSpec { pid: 0x2206, name: "SteelSeries Arctis Nova 7X", family: SsHeadsetFamily::Nova7Discrete, usage_page: Some(0xFFC0), iface: Some(3) },
    SsHeadsetSpec { pid: 0x220A, name: "SteelSeries Arctis Nova 7P", family: SsHeadsetFamily::Nova7Discrete, usage_page: Some(0xFFC0), iface: Some(3) },
    SsHeadsetSpec { pid: 0x223A, name: "SteelSeries Arctis Nova 7 Diablo IV", family: SsHeadsetFamily::Nova7Discrete, usage_page: Some(0xFFC0), iface: Some(3) },
    SsHeadsetSpec { pid: 0x227A, name: "SteelSeries Arctis Nova 7 WoW", family: SsHeadsetFamily::Nova7Discrete, usage_page: Some(0xFFC0), iface: Some(3) },
    SsHeadsetSpec { pid: 0x22A4, name: "SteelSeries Arctis Nova 7X", family: SsHeadsetFamily::Nova7Discrete, usage_page: Some(0xFFC0), iface: Some(3) },
    // Nova 7 / 7P / 7X (Gen 2 / 2026 percentage 0..100)
    SsHeadsetSpec { pid: 0x22A1, name: "SteelSeries Arctis Nova 7", family: SsHeadsetFamily::Nova7Percent, usage_page: Some(0xFFC0), iface: Some(3) },
    SsHeadsetSpec { pid: 0x227E, name: "SteelSeries Arctis Nova 7 Gen 2", family: SsHeadsetFamily::Nova7Percent, usage_page: Some(0xFFC0), iface: Some(3) },
    SsHeadsetSpec { pid: 0x2258, name: "SteelSeries Arctis Nova 7X v2", family: SsHeadsetFamily::Nova7Percent, usage_page: Some(0xFFC0), iface: Some(3) },
    SsHeadsetSpec { pid: 0x229E, name: "SteelSeries Arctis Nova 7X v2", family: SsHeadsetFamily::Nova7Percent, usage_page: Some(0xFFC0), iface: Some(3) },
    SsHeadsetSpec { pid: 0x22AD, name: "SteelSeries Arctis Nova 7X v2", family: SsHeadsetFamily::Nova7Percent, usage_page: Some(0xFFC0), iface: Some(3) },
    SsHeadsetSpec { pid: 0x22A9, name: "SteelSeries Arctis Nova 7 Diablo IV", family: SsHeadsetFamily::Nova7Percent, usage_page: Some(0xFFC0), iface: Some(3) },
    SsHeadsetSpec { pid: 0x22A5, name: "SteelSeries Arctis Nova 7X", family: SsHeadsetFamily::Nova7Percent, usage_page: Some(0xFFC0), iface: Some(3) },
    SsHeadsetSpec { pid: 0x22A7, name: "SteelSeries Arctis Nova 7P v2", family: SsHeadsetFamily::Nova7Percent, usage_page: Some(0xFFC0), iface: Some(3) },
    SsHeadsetSpec { pid: 0x2298, name: "SteelSeries Arctis Nova 7P v2", family: SsHeadsetFamily::Nova7Percent, usage_page: Some(0xFFC0), iface: Some(3) },
    // Nova Pro Wireless Base Station
    SsHeadsetSpec { pid: 0x12E0, name: "SteelSeries Arctis Nova Pro Wireless", family: SsHeadsetFamily::NovaProW, usage_page: None, iface: Some(4) },
    SsHeadsetSpec { pid: 0x12E5, name: "SteelSeries Arctis Nova Pro Wireless X", family: SsHeadsetFamily::NovaProW, usage_page: None, iface: Some(4) },
];

pub fn decode_ss_headset(family: SsHeadsetFamily, data: &[u8]) -> Option<Option<DecodedBattery>> {
    match family {
        SsHeadsetFamily::Arctis1 => {
            if data.len() < 4 { return None; }
            if data[2] == 0x01 { return Some(None); }
            let pct = data[3].min(100);
            Some(Some(DecodedBattery { percent: Some(pct), charging_status: "discharging", rechargeable: Some(true), voltage_mv: None, is_approximate: false, note: None }))
        }
        SsHeadsetFamily::Arctis7 => {
            if data.len() < 3 { return None; }
            if data[2] > 100 { return None; }
            Some(Some(DecodedBattery { percent: Some(data[2]), charging_status: "discharging", rechargeable: Some(true), voltage_mv: None, is_approximate: false, note: None }))
        }
        SsHeadsetFamily::Arctis7Plus => {
            if data.len() < 4 { return None; }
            if data[1] == 0x01 { return Some(None); }
            let pct = map_range_pct(data[2], 0, 4);
            let chg = data[3] == 0x01;
            Some(Some(DecodedBattery { percent: Some(pct), charging_status: if chg { "charging" } else { "discharging" }, rechargeable: Some(true), voltage_mv: None, is_approximate: true, note: Some("4 档电量".into()) }))
        }
        SsHeadsetFamily::Arctis9 => {
            if data.len() < 5 { return None; }
            if data[3] == 0 { return Some(None); }
            let pct = map_range_pct(data[3], 0x64, 0x9A);
            let chg = data[4] == 0x01;
            Some(Some(DecodedBattery { percent: Some(pct), charging_status: if chg { "charging" } else { "discharging" }, rechargeable: Some(true), voltage_mv: None, is_approximate: true, note: None }))
        }
        SsHeadsetFamily::GameBuds => {
            if data.len() < 7 { return None; }
            let l_on = data[3] == 0x03;
            let r_on = data[4] == 0x03;
            if !l_on && !r_on { return Some(None); }
            let (pct, note) = match (l_on, r_on) {
                (true, true) => {
                    let l = data[5].min(100);
                    let r = data[6].min(100);
                    (l.min(r), format!("左耳 {l}% · 右耳 {r}%"))
                }
                (true, false) => (data[5].min(100), "仅左耳在耳".into()),
                (false, true) => (data[6].min(100), "仅右耳在耳".into()),
                _ => unreachable!(),
            };
            Some(Some(DecodedBattery { percent: Some(pct), charging_status: "discharging", rechargeable: Some(true), voltage_mv: None, is_approximate: false, note: Some(note) }))
        }
        SsHeadsetFamily::Nova3pOr5 => {
            if data.len() < 5 { return None; }
            if data[1] == 0x02 { return Some(None); }
            let pct = data[3].min(100);
            let chg = data[4] == 0x01;
            Some(Some(DecodedBattery { percent: Some(pct), charging_status: if chg { "charging" } else { "discharging" }, rechargeable: Some(true), voltage_mv: None, is_approximate: false, note: None }))
        }
        SsHeadsetFamily::Nova7Discrete => {
            if data.len() < 4 { return None; }
            if data[3] == 0x00 { return Some(None); }
            let chg = data[3] == 0x01 || data[3] == 0x02;
            let pct = map_range_pct(data[2], 0, 4);
            Some(Some(DecodedBattery { percent: Some(pct), charging_status: if chg { "charging" } else { "discharging" }, rechargeable: Some(true), voltage_mv: None, is_approximate: true, note: Some("4 档电量".into()) }))
        }
        SsHeadsetFamily::Nova7Percent => {
            if data.len() < 4 { return None; }
            if data[3] == 0x00 { return Some(None); }
            let chg = data[3] == 0x01 || data[3] == 0x02;
            let pct = data[2].min(100);
            Some(Some(DecodedBattery { percent: Some(pct), charging_status: if chg { "charging" } else { "discharging" }, rechargeable: Some(true), voltage_mv: None, is_approximate: false, note: None }))
        }
        SsHeadsetFamily::NovaProW => {
            if data.len() < 16 { return None; }
            if data[15] == 0x01 { return Some(None); }
            let chg = data[15] == 0x02;
            let pct = map_range_pct(data[6], 0, 8);
            Some(Some(DecodedBattery { percent: Some(pct), charging_status: if chg { "charging" } else { "discharging" }, rechargeable: Some(true), voltage_mv: None, is_approximate: true, note: Some("8 档电池".into()) }))
        }
        SsHeadsetFamily::ArctisProW => {
            if data.is_empty() { return None; }
            let pct = map_range_pct(data[0], 0, 4);
            Some(Some(DecodedBattery { percent: Some(pct), charging_status: "discharging", rechargeable: Some(true), voltage_mv: None, is_approximate: true, note: Some("4 档电池".into()) }))
        }
    }
}

/// SteelSeries wireless mice (verified via `flozz/rivalcfg`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SsMouseProto {
    /// Aerox 3/5/9 & Prime: cmd `[0x92]` (wired) or `[0xD2]` (wireless), `data[1]` bit7=charging, `(val-1)*5`.
    AeroxOrPrime,
    /// Rival 3 Wireless & Rival 650: cmd `[0xAA, 0x01]`, `data[0]=pct`, `data[2]=charging`.
    RivalAa,
}

#[derive(Debug, Clone, Copy)]
pub struct SsMouseSpec {
    pub pid: u16,
    pub name: &'static str,
    pub iface: u8,
    pub wireless: bool,
    pub aa_battery: bool,
    pub proto: SsMouseProto,
}

pub const SS_MICE: &[SsMouseSpec] = &[
    // Aerox 3 Wireless
    SsMouseSpec { pid: 0x1838, name: "SteelSeries Aerox 3 Wireless", iface: 3, wireless: true, aa_battery: false, proto: SsMouseProto::AeroxOrPrime },
    SsMouseSpec { pid: 0x183A, name: "SteelSeries Aerox 3 Wireless", iface: 3, wireless: false, aa_battery: false, proto: SsMouseProto::AeroxOrPrime },
    SsMouseSpec { pid: 0x1878, name: "SteelSeries Aerox 3 Wireless CS2", iface: 3, wireless: true, aa_battery: false, proto: SsMouseProto::AeroxOrPrime },
    SsMouseSpec { pid: 0x187A, name: "SteelSeries Aerox 3 Wireless CS2", iface: 3, wireless: false, aa_battery: false, proto: SsMouseProto::AeroxOrPrime },
    // Aerox 5 Wireless
    SsMouseSpec { pid: 0x1852, name: "SteelSeries Aerox 5 Wireless", iface: 3, wireless: true, aa_battery: false, proto: SsMouseProto::AeroxOrPrime },
    SsMouseSpec { pid: 0x1854, name: "SteelSeries Aerox 5 Wireless", iface: 3, wireless: false, aa_battery: false, proto: SsMouseProto::AeroxOrPrime },
    SsMouseSpec { pid: 0x185C, name: "SteelSeries Aerox 5 Wireless Destiny 2", iface: 3, wireless: true, aa_battery: false, proto: SsMouseProto::AeroxOrPrime },
    SsMouseSpec { pid: 0x185E, name: "SteelSeries Aerox 5 Wireless Destiny 2", iface: 3, wireless: false, aa_battery: false, proto: SsMouseProto::AeroxOrPrime },
    SsMouseSpec { pid: 0x1860, name: "SteelSeries Aerox 5 Wireless Diablo IV", iface: 3, wireless: true, aa_battery: false, proto: SsMouseProto::AeroxOrPrime },
    SsMouseSpec { pid: 0x1862, name: "SteelSeries Aerox 5 Wireless Diablo IV", iface: 3, wireless: false, aa_battery: false, proto: SsMouseProto::AeroxOrPrime },
    // Aerox 9 Wireless
    SsMouseSpec { pid: 0x1858, name: "SteelSeries Aerox 9 Wireless", iface: 3, wireless: true, aa_battery: false, proto: SsMouseProto::AeroxOrPrime },
    SsMouseSpec { pid: 0x185A, name: "SteelSeries Aerox 9 Wireless", iface: 3, wireless: false, aa_battery: false, proto: SsMouseProto::AeroxOrPrime },
    SsMouseSpec { pid: 0x1874, name: "SteelSeries Aerox 9 Wireless WoW", iface: 3, wireless: true, aa_battery: false, proto: SsMouseProto::AeroxOrPrime },
    SsMouseSpec { pid: 0x1876, name: "SteelSeries Aerox 9 Wireless WoW", iface: 3, wireless: false, aa_battery: false, proto: SsMouseProto::AeroxOrPrime },
    // Prime / Prime Mini Wireless
    SsMouseSpec { pid: 0x1840, name: "SteelSeries Prime Wireless", iface: 3, wireless: true, aa_battery: false, proto: SsMouseProto::AeroxOrPrime },
    SsMouseSpec { pid: 0x1842, name: "SteelSeries Prime Wireless", iface: 3, wireless: false, aa_battery: false, proto: SsMouseProto::AeroxOrPrime },
    SsMouseSpec { pid: 0x1848, name: "SteelSeries Prime Mini Wireless", iface: 3, wireless: true, aa_battery: false, proto: SsMouseProto::AeroxOrPrime },
    SsMouseSpec { pid: 0x184A, name: "SteelSeries Prime Mini Wireless", iface: 3, wireless: false, aa_battery: false, proto: SsMouseProto::AeroxOrPrime },
    // Rival 3 Wireless & Rival 650
    SsMouseSpec { pid: 0x1830, name: "SteelSeries Rival 3 Wireless", iface: 3, wireless: true, aa_battery: true, proto: SsMouseProto::RivalAa },
    SsMouseSpec { pid: 0x1872, name: "SteelSeries Rival 3 Wireless Gen 2", iface: 3, wireless: true, aa_battery: true, proto: SsMouseProto::RivalAa },
    SsMouseSpec { pid: 0x1726, name: "SteelSeries Rival 650 Wireless", iface: 0, wireless: true, aa_battery: false, proto: SsMouseProto::RivalAa },
    SsMouseSpec { pid: 0x172B, name: "SteelSeries Rival 650 Wireless", iface: 0, wireless: false, aa_battery: false, proto: SsMouseProto::RivalAa },
];

pub fn decode_ss_mouse(spec: SsMouseSpec, data: &[u8]) -> Option<Option<DecodedBattery>> {
    match spec.proto {
        SsMouseProto::AeroxOrPrime => {
            if data.len() < 2 { return None; }
            let b = data[1];
            let charging = (b & 0x80) != 0;
            let raw = b & 0x7F;
            if raw == 0 && !charging && spec.wireless {
                return Some(None); // asleep/offline
            }
            if raw > 21 {
                return None;
            }
            let pct = raw.saturating_sub(1).saturating_mul(5).min(100);
            Some(Some(DecodedBattery {
                percent: Some(pct),
                charging_status: if charging && pct >= 100 { "full" } else if charging { "charging" } else { "discharging" },
                rechargeable: Some(true),
                voltage_mv: None,
                is_approximate: true,
                note: Some("按 5% 步进上报".into()),
            }))
        }
        SsMouseProto::RivalAa => {
            if data.len() < 3 { return None; }
            let pct = data[0];
            let charging = !spec.aa_battery && data[2] != 0;
            if pct == 0 && !charging && spec.wireless {
                return Some(None);
            }
            if pct > 100 {
                return None;
            }
            Some(Some(DecodedBattery {
                percent: Some(pct),
                charging_status: if charging && pct >= 100 { "full" } else if charging { "charging" } else { "discharging" },
                rechargeable: Some(!spec.aa_battery),
                voltage_mv: None,
                is_approximate: false,
                note: spec.aa_battery.then(|| "可换干电池".into()),
            }))
        }
    }
}

// ==================== Corsair Wireless Headsets (VID 0x1B1C) ====================

pub const CORSAIR_VID: u16 = 0x1B1C;
pub const CORSAIR_VOID_PIDS: &[u16] = &[
    0x1B1C, 0x1B27, 0x0A14, 0x0A16, 0x0A17, 0x0A1D, 0x0A1A, 0x1B2A, 0x1B23, 0x1B29, 0x0A55, 0x0A51,
    0x0A52, 0x0A38, 0x0A4F, 0x0A2B, 0x0A75, 0x0A56,
];

/// Decodes Corsair Void / HS70 5-byte battery response (`[100, 0, bat|mic_flag, 177, status]`).
pub fn decode_corsair_void(resp: &[u8]) -> Option<Option<DecodedBattery>> {
    if resp.len() < 5 || resp[0] != 100 {
        return None;
    }
    let status = resp[4];
    if status == 0 {
        return Some(None); // headset offline
    }
    let charging = status == 4 || status == 5;
    if !charging && status != 1 && status != 2 {
        return None;
    }
    let mic_up = (resp[2] & 0x80) != 0;
    let pct = (resp[2] & 0x7F).min(100);
    Some(Some(DecodedBattery {
        percent: Some(pct),
        charging_status: if charging && pct >= 100 { "full" } else if charging { "charging" } else { "discharging" },
        rechargeable: Some(true),
        voltage_mv: None,
        is_approximate: false,
        note: mic_up.then(|| "麦克风已收起静音".into()),
    }))
}

// ==================== HyperX Wireless Headsets (VID 0x03F0 / 0x0951) ====================

pub const HYPERX_HP_VID: u16 = 0x03F0;
pub const HYPERX_KINGSTON_VID: u16 = 0x0951;

pub fn decode_hyperx_flight(resp: &[u8]) -> Option<Option<DecodedBattery>> {
    if resp.len() < 5 {
        return None;
    }
    let mv = u16::from_be_bytes([resp[3], resp[4]]);
    if mv == 0 || mv < 2800 {
        return Some(None);
    }
    if mv > 0x100B {
        return Some(Some(DecodedBattery {
            percent: None,
            charging_status: "charging",
            rechargeable: Some(true),
            voltage_mv: Some(mv as u32),
            is_approximate: true,
            note: Some("充电中（由电压检测）".into()),
        }));
    }
    let pct = logi_voltage_to_percent(mv)?;
    Some(Some(DecodedBattery {
        percent: Some(pct),
        charging_status: "discharging",
        rechargeable: Some(true),
        voltage_mv: Some(mv as u32),
        is_approximate: true,
        note: Some("由锂电电压曲线估算".into()),
    }))
}

// ==================== CompX / ATK / VXE / VGN / Pulsar / Lamzu / Ajazz / Attack Shark ====================

pub const COMPX_V1_VIDS: &[u16] = &[0x3554, 0x373B, 0x25A7];
pub const COMPX_BEKEN_VID: u16 = 0x1D57;
pub const COMPX_BEKEN_PIDS: &[u16] = &[0xFA60, 0xFA55, 0xFA65, 0xFA73];

/// Decodes CompX 17-byte reply (`0x08 0x04 ... bat@6 chg@7`).
pub fn decode_compx_17(resp: &[u8], is_wired_guess: bool) -> Option<Option<DecodedBattery>> {
    if resp.len() < 8 || resp[0] != 0x08 || resp[1] != 0x04 {
        return None;
    }
    let pct = resp[6];
    let wired_flag = resp[7] != 0;
    if pct == 0 && !wired_flag && !is_wired_guess {
        return Some(None); // sleeping behind dongle
    }
    if pct > 100 {
        return None;
    }
    let charging = wired_flag && pct < 100;
    let full = wired_flag && pct >= 100;
    Some(Some(DecodedBattery {
        percent: Some(pct),
        charging_status: if full { "full" } else if charging { "charging" } else { "discharging" },
        rechargeable: Some(true),
        voltage_mv: None,
        is_approximate: false,
        note: None,
    }))
}

/// Decodes ATK Nordic 54L15 64-byte wireless reply (`[0x08, 0x72, ..., 0x07@5, ..., bat@7]`).
pub fn decode_atk_proto2(resp: &[u8]) -> Option<Option<DecodedBattery>> {
    if resp.len() < 8 || resp[1] != 0x72 || resp[5] != 0x07 {
        return None;
    }
    let pct = resp[7];
    if pct == 0 {
        return Some(None);
    }
    if pct > 100 {
        return None;
    }
    Some(Some(DecodedBattery {
        percent: Some(pct),
        charging_status: "discharging",
        rechargeable: Some(true),
        voltage_mv: None,
        is_approximate: false,
        note: None,
    }))
}

/// Decodes passive CompX/Beken report (`[0x03, 0x30, 0x40, state, battery]`).
pub fn decode_compx_beken_passive(resp: &[u8]) -> Option<DecodedBattery> {
    if resp.len() < 5 || resp[0] != 0x03 || resp[1] != 0x30 || resp[2] != 0x40 || resp[4] > 100 {
        return None;
    }
    let (charging_status, pct) = match resp[3] {
        0x01 => ("discharging", resp[4]),
        0x02 => ("full", 100),
        0x03 => ("charging", resp[4]),
        _ => ("unknown", resp[4]),
    };
    Some(DecodedBattery {
        percent: Some(pct),
        charging_status,
        rechargeable: Some(true),
        voltage_mv: None,
        is_approximate: false,
        note: None,
    })
}

// ==================== MCHOSE (X9, V9 Pro, G98 V2) & Moondrop GM01 Pro ====================

pub fn decode_mchose_headset(resp: &[u8]) -> Option<DecodedBattery> {
    if resp.len() < 4 || resp[0] != 0x55 || resp[1] != 0x65 || resp[3] != 0x02 || resp[2] > 100 {
        return None;
    }
    Some(DecodedBattery {
        percent: Some(resp[2]),
        charging_status: "discharging",
        rechargeable: Some(true),
        voltage_mv: None,
        is_approximate: false,
        note: None,
    })
}

pub fn decode_mchose_g98v2(resp: &[u8]) -> Option<DecodedBattery> {
    if resp.len() < 8 || resp[0] != 0x13 {
        return None;
    }
    if resp[1] == 0x0A && resp[5] == 0x05 && resp[6] <= 100 {
        let chg = matches!(resp[7] & 0x0F, 1 | 2);
        return Some(DecodedBattery {
            percent: Some(resp[6]),
            charging_status: if chg && resp[6] >= 100 { "full" } else if chg { "charging" } else { "discharging" },
            rechargeable: Some(true),
            voltage_mv: None,
            is_approximate: false,
            note: None,
        });
    }
    if resp[1] == 0x4A && resp[5] <= 100 {
        let raw = resp[5];
        let state = resp[4];
        let chg = matches!(state, 1 | 3);
        return Some(DecodedBattery {
            percent: Some(raw),
            charging_status: if chg && raw >= 100 { "full" } else if chg { "charging" } else { "discharging" },
            rechargeable: Some(true),
            voltage_mv: None,
            is_approximate: false,
            note: None,
        });
    }
    None
}

// ==================== Sony Pulse 3D (passive) & Nintendo Switch Pro / Joy-Con (passive) ====================

pub fn decode_sony_pulse3d(resp: &[u8]) -> Option<Option<DecodedBattery>> {
    if resp.len() < 8 || resp[0] != 0xB0 {
        return None;
    }
    if (resp[4] & 0x08) == 0 {
        return Some(None);
    }
    if resp[3] == 0x80 {
        return Some(Some(DecodedBattery {
            percent: None,
            charging_status: "charging",
            rechargeable: Some(true),
            voltage_mv: None,
            is_approximate: true,
            note: Some("充电中（固件未上报百分比）".into()),
        }));
    }
    if resp[3] > 100 {
        return None;
    }
    Some(Some(DecodedBattery {
        percent: Some(resp[3]),
        charging_status: "discharging",
        rechargeable: Some(true),
        voltage_mv: None,
        is_approximate: true,
        note: Some("按 10% 步进上报".into()),
    }))
}

/// Decodes Nintendo Switch Pro Controller (`0x2009`) / Joy-Con (`0x2006`/`0x2007`) report `0x30`.
pub fn decode_nintendo_report(resp: &[u8]) -> Option<DecodedBattery> {
    if resp.len() < 3 || resp[0] != 0x30 {
        return None;
    }
    let bat_con = resp[2];
    let charging = (bat_con & 0x10) != 0;
    let level = bat_con >> 5;
    let pct = match level {
        0 => 5,
        1 => 25,
        2 => 50,
        3 => 75,
        4 => 100,
        _ => return None,
    };
    Some(DecodedBattery {
        percent: Some(pct),
        charging_status: if charging && pct == 100 { "full" } else if charging { "charging" } else { "discharging" },
        rechargeable: Some(true),
        voltage_mv: None,
        is_approximate: true,
        note: Some("Switch 5 档粗略电量".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hid_path_helpers_parse_interface_and_collection() {
        let p = r"\\?\hid#vid_0b05&pid_1ace&mi_02&col03#8&2a1b3c&0&0002#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert_eq!(parse_hid_interface_num(p), Some(2));
        assert_eq!(parse_hid_collection(p), Some("col03"));

        let single = r"\\?\hid#vid_1038&pid_1290#7&1234#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert_eq!(parse_hid_interface_num(single), Some(0));
        assert_eq!(parse_hid_collection(single), None);

        assert_eq!(normalize_unnumbered_read(&[0x00, 0xAA, 0xBB]), &[0xAA, 0xBB]);
        assert_eq!(normalize_unnumbered_read(&[0x06, 0xAA, 0xBB]), &[0x06, 0xAA, 0xBB]);
    }

    #[test]
    fn rog_omni_and_battery_decoders() {
        let mut omni = [0u8; 64];
        omni[5..9].copy_from_slice(&[0x85, 0x1A, 0x00, 0x00]); // ROG Azoth 0x1A85
        omni[9..13].copy_from_slice(&[0x94, 0x1A, 0x00, 0x00]); // ROG Harpe Ace 0x1A94
        assert_eq!(parse_rog_omni_paired_pids(&omni), vec![0x1A85, 0x1A94]);

        let mut kbd = [0u8; 64];
        kbd[0] = 0x02;
        kbd[6] = 82;
        kbd[9] = 1;
        let kb = decode_rog_reply(&kbd, ROG_KBD).unwrap().unwrap();
        assert_eq!(kb.percent, Some(82));
        assert_eq!(kb.charging_status, "charging");

        let mut asleep = [0u8; 64];
        asleep[1] = 0xFF;
        asleep[2] = 0xAA;
        assert_eq!(decode_rog_reply(&asleep, ROG_MOUSE), Some(None));

        let mut gauge = [0u8; 64];
        gauge[5] = 3; // 3 * 25 = 75%
        let gm = decode_rog_reply(&gauge, ROG_MOUSE_GAUGE).unwrap().unwrap();
        assert_eq!(gm.percent, Some(75));
        assert!(gm.is_approximate);
    }

    #[test]
    fn steelseries_headsets_and_mice_decoders() {
        let n7_gen2 = decode_ss_headset(SsHeadsetFamily::Nova7Percent, &[0xB0, 0, 77, 0x03]).unwrap().unwrap();
        assert_eq!(n7_gen2.percent, Some(77));
        assert_eq!(n7_gen2.charging_status, "discharging");
        assert_eq!(decode_ss_headset(SsHeadsetFamily::Nova7Discrete, &[0xB0, 0, 0, 0x00]), Some(None));

        let buds = decode_ss_headset(SsHeadsetFamily::GameBuds, &[0xB0, 0, 0, 0x03, 0x03, 85, 70]).unwrap().unwrap();
        assert_eq!(buds.percent, Some(70));
        assert!(buds.note.unwrap().contains("85%"));

        let aerox = SS_MICE[0];
        let m = decode_ss_mouse(aerox, &[0xD2, 0x80 | 15]).unwrap().unwrap(); // charging, (15-1)*5 = 70%
        assert_eq!(m.percent, Some(70));
        assert_eq!(m.charging_status, "charging");
    }

    #[test]
    fn corsair_compx_mchose_nintendo_decoders() {
        let cv = decode_corsair_void(&[100, 0, 0x80 | 64, 177, 1]).unwrap().unwrap();
        assert_eq!(cv.percent, Some(64));
        assert!(cv.note.unwrap().contains("麦克风"));
        assert_eq!(decode_corsair_void(&[100, 0, 0, 177, 0]), Some(None));

        let mut c17 = [0u8; 17];
        c17[0] = 0x08;
        c17[1] = 0x04;
        c17[6] = 88;
        c17[7] = 0;
        assert_eq!(decode_compx_17(&c17, false).unwrap().unwrap().percent, Some(88));
        c17[6] = 0;
        assert_eq!(decode_compx_17(&c17, false), Some(None));

        let bek = decode_compx_beken_passive(&[0x03, 0x30, 0x40, 0x03, 45]).unwrap();
        assert_eq!(bek.percent, Some(45));
        assert_eq!(bek.charging_status, "charging");

        let mc = decode_mchose_headset(&[0x55, 0x65, 92, 0x02]).unwrap();
        assert_eq!(mc.percent, Some(92));

        let g98 = decode_mchose_g98v2(&[0x13, 0x4A, 0x01, 0x00, 0x02, 55, 0, 0]).unwrap();
        assert_eq!(g98.percent, Some(55));
        assert_eq!(g98.charging_status, "discharging");

        let sw = decode_nintendo_report(&[0x30, 0x00, (3 << 5) | 0x10]).unwrap();
        assert_eq!(sw.percent, Some(75));
        assert_eq!(sw.charging_status, "charging");

        let p3d = decode_sony_pulse3d(&[0xB0, 0, 0, 60, 0x08, 0, 0, 0]).unwrap().unwrap();
        assert_eq!(p3d.percent, Some(60));
    }
}
