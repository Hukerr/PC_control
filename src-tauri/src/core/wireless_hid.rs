//! Pure-Rust 2.4G / USB wireless peripheral battery reader.
//!
//! Supported read-only protocols (zero kernel drivers, zero extra crates, zero external processes):
//! - Logitech HID++ 2.0 (`0x1004` Unified Battery, `0x1000` Battery Status, `0x1001` Voltage + Linux LUT)
//!   & HID++ 1.0 (`0x0D` Mileage, `0x07` Status) across Lightspeed / Unifying / Logi Bolt / Nano & USB.
//! - Razer HyperSpeed 2.4G / USB wireless mice & keyboards (verified OpenRazer PID table, 90-byte report).
//! - Xbox / XInput 2.4G wireless controllers (`xinput1_4.dll` / `xinput1_3.dll` `XInputGetBatteryInformation`).
//! - Sony DualSense / DualShock 4 passive input report reader (USB / BT / DS4 2.4G dongle).
//! - Standard USB HID Battery Strength (`UsagePage 0x06 / 0x20`) & Battery System (`UsagePage 0x85`).
//! - Honest discovery of other physical USB/2.4G peripherals without battery telemetry (`VID:PID` copyable).
//!
//! All `hid.dll`, `setupapi.dll`, and `xinput1_4.dll` entry points are dynamically resolved via
//! `LoadLibraryW` + `GetProcAddress` (cached in `OnceLock`) to avoid static `.lib` linkage issues.

use std::collections::HashSet;

use crate::core::types::BluetoothDeviceInfo;

/// Linux kernel `hid-logitech-hidpp.c` 100-point Li-Po discharge curve (100% down to 1%, in mV).
const LOGI_LIPO_VOLTAGES_MV: [u16; 100] = [
    4186, 4156, 4143, 4133, 4122, 4113, 4103, 4094, 4086, 4075, 4067, 4059, 4051, 4043, 4035, 4027,
    4019, 4011, 4003, 3997, 3989, 3983, 3976, 3969, 3961, 3955, 3949, 3942, 3935, 3929, 3922, 3916,
    3909, 3902, 3896, 3890, 3883, 3877, 3870, 3865, 3859, 3853, 3848, 3842, 3837, 3833, 3828, 3824,
    3819, 3815, 3811, 3808, 3804, 3800, 3797, 3793, 3790, 3787, 3784, 3781, 3778, 3775, 3772, 3770,
    3767, 3764, 3762, 3759, 3757, 3754, 3751, 3748, 3744, 3741, 3737, 3734, 3730, 3726, 3724, 3720,
    3717, 3714, 3710, 3706, 3702, 3697, 3693, 3688, 3683, 3677, 3671, 3666, 3662, 3658, 3654, 3646,
    3633, 3612, 3579, 3537,
];

/// Verified Logitech Battery Voltage (`0x1001`) reading decoded from mV + flags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedBattery {
    pub percent: Option<u8>,
    pub charging_status: &'static str,
    pub rechargeable: Option<bool>,
    pub voltage_mv: Option<u32>,
    pub is_approximate: bool,
    pub note: Option<String>,
}

/// Maps a single-cell Li-Po voltage (mV) to `0..=100%` using Linux's `hid-logitech-hidpp` curve.
pub fn logi_voltage_to_percent(voltage_mv: u16) -> Option<u8> {
    if !(2900..5000).contains(&voltage_mv) {
        return None;
    }
    if voltage_mv < 3500 {
        return Some(0);
    }
    for (idx, &threshold) in LOGI_LIPO_VOLTAGES_MV.iter().enumerate() {
        if voltage_mv >= threshold {
            return Some((100 - idx) as u8);
        }
    }
    Some(0)
}

/// Decodes Logitech HID++ 2.0 feature `0x1004` (`UnifiedBattery`).
/// `caps`: response params from func 0 (`[supported_levels, flags, ...]`).
/// `status`: response params from func 1 (`[soc, level, charging_status, external_power, ...]`).
pub fn decode_logi_1004(caps: Option<&[u8]>, status: &[u8]) -> Option<DecodedBattery> {
    if status.len() < 3 {
        return None;
    }
    let has_soc = caps.map_or(status[0] > 0 && status[0] <= 100, |c| {
        c.len() >= 2 && (c[1] & 0x02) != 0
    });
    let rechargeable = caps.and_then(|c| (c.len() >= 2).then_some((c[1] & 0x01) != 0));
    let charging_status = match status[2] {
        0 => "discharging",
        1 | 2 => "charging",
        3 => "full",
        4 => "error",
        _ => "unknown",
    };

    let (percent, is_approximate, extra) = if charging_status == "full" {
        (Some(100), false, None)
    } else if has_soc && status[0] <= 100 && (status[0] > 0 || status[1] == 0) {
        (Some(status[0]), false, None)
    } else {
        let mask = caps
            .and_then(|c| c.first().copied())
            .filter(|&m| m != 0)
            .unwrap_or(0x0F);
        let lvl = status[1] & mask;
        if (lvl & 0x08) != 0 {
            (Some(100), true, Some("固件按档位上报：满电"))
        } else if (lvl & 0x04) != 0 {
            (Some(60), true, Some("固件按档位上报：良好"))
        } else if (lvl & 0x02) != 0 {
            (Some(20), true, Some("固件按档位上报：偏低"))
        } else if (lvl & 0x01) != 0 {
            (Some(10), true, Some("固件按档位上报：极低"))
        } else if status[0] > 0 && status[0] <= 100 {
            (Some(status[0]), false, None)
        } else {
            (None, false, None)
        }
    };

    let note = match (rechargeable, extra) {
        (Some(false), Some(e)) => Some(format!("可换干电池 · {e}")),
        (Some(false), None) => Some("可换干电池".into()),
        (_, Some(e)) => Some(e.into()),
        _ => None,
    };

    Some(DecodedBattery {
        percent,
        charging_status,
        rechargeable,
        voltage_mv: None,
        is_approximate,
        note,
    })
}

/// Decodes Logitech HID++ 2.0 feature `0x1000` (`BatteryLevelStatus`).
/// `status`: func 0 params (`[discharge_pct, next_pct, state, ...]`).
/// `caps`: optional func 1 params (`[num_levels, flags, ...]`, `flags & 0x04` = rechargeable).
pub fn decode_logi_1000(status: &[u8], caps: Option<&[u8]>) -> Option<DecodedBattery> {
    if status.len() < 3 {
        return None;
    }
    let raw_pct = status[0];
    let next_pct = status[1];
    let state = status[2];
    let num_levels = caps.and_then(|c| c.first().copied()).filter(|&n| n > 0);
    let rechargeable = caps.and_then(|c| (c.len() >= 2).then_some((c[1] & 0x04) != 0));

    let (charging_status, percent) = match state {
        0 => ("discharging", (raw_pct <= 100).then_some(raw_pct)),
        1 | 2 | 4 => (
            "charging",
            (raw_pct > 0 && raw_pct <= 100).then_some(raw_pct),
        ),
        3 => ("full", Some(100)),
        5..=7 => ("error", (raw_pct > 0 && raw_pct <= 100).then_some(raw_pct)),
        _ => ("unknown", (raw_pct > 0 && raw_pct <= 100).then_some(raw_pct)),
    };

    let mut parts = Vec::new();
    if let Some(lv) = num_levels {
        if lv <= 10 {
            if state == 0 && next_pct > 0 && next_pct < raw_pct {
                parts.push(format!("{lv} 档电量 · 下一档 {next_pct}%"));
            } else {
                parts.push(format!("{lv} 档电量"));
            }
        }
    } else if rechargeable == Some(false) {
        parts.push("可换干电池".to_string());
    }
    let note = if parts.is_empty() {
        None
    } else {
        Some(parts.join(" · "))
    };

    Some(DecodedBattery {
        percent,
        charging_status,
        rechargeable,
        voltage_mv: None,
        is_approximate: num_levels.is_some_and(|lv| lv <= 6),
        note,
    })
}

/// Decodes Logitech HID++ 2.0 feature `0x1001` (`BatteryVoltage`).
/// `status`: func 0 params (`[mv_hi, mv_lo, flags, ...]`).
pub fn decode_logi_1001(status: &[u8]) -> Option<DecodedBattery> {
    if status.len() < 3 {
        return None;
    }
    let mv = u16::from_be_bytes([status[0], status[1]]);
    let flags = status[2];
    let charging_status = if (flags & 0x80) != 0 {
        match flags & 0x07 {
            0 => "charging",
            1 => "full",
            2 => "discharging",
            _ => "unknown",
        }
    } else {
        "discharging"
    };
    let percent = if charging_status == "full" {
        Some(100)
    } else if (flags & 0x20) != 0 {
        logi_voltage_to_percent(mv).map(|p| p.min(10)).or(Some(5))
    } else {
        logi_voltage_to_percent(mv)
    };
    let charge_detail = if charging_status == "charging" && (flags & 0x08) != 0 {
        "快充 · 锂电电压曲线估算"
    } else if charging_status == "charging" && (flags & 0x10) != 0 {
        "涓流充 · 锂电电压曲线估算"
    } else if mv > 0 {
        "由锂电电压曲线估算"
    } else {
        ""
    };

    Some(DecodedBattery {
        percent,
        charging_status,
        rechargeable: Some(true),
        voltage_mv: (mv > 0).then_some(mv as u32),
        is_approximate: charging_status != "full",
        note: (!charge_detail.is_empty()).then(|| charge_detail.to_string()),
    })
}

/// Decodes Logitech HID++ 1.0 register `0x0D` (`BATTERY_MILEAGE`).
pub fn decode_logi10_mileage(params: &[u8]) -> Option<DecodedBattery> {
    if params.len() < 3 {
        return None;
    }
    let raw_pct = params[0];
    let state = params[2] >> 6;
    let charging_status = match state {
        0 => "discharging",
        1 => "charging",
        2 => "full",
        _ => "error",
    };
    let percent = if charging_status == "full" {
        Some(100)
    } else if raw_pct <= 100 && (raw_pct > 0 || state == 0) {
        Some(raw_pct)
    } else {
        None
    };
    percent.map(|p| DecodedBattery {
        percent: Some(p),
        charging_status,
        rechargeable: None,
        voltage_mv: None,
        is_approximate: false,
        note: None,
    })
}

/// Decodes Logitech HID++ 1.0 register `0x07` (`BATTERY_STATUS`).
pub fn decode_logi10_status(params: &[u8]) -> Option<DecodedBattery> {
    if params.len() < 2 {
        return None;
    }
    let pct = match params[0] {
        1 => 5,
        2 => 10,
        3 => 20,
        4 => 35,
        5 => 55,
        6 => 75,
        7 => 95,
        _ => return None,
    };
    let charging_status = match params[1] {
        0x00 => "discharging",
        0x21 | 0x24 => "charging",
        0x22 | 0x25 => "full",
        _ => "unknown",
    };
    Some(DecodedBattery {
        percent: Some(if charging_status == "full" { 100 } else { pct }),
        charging_status,
        rechargeable: None,
        voltage_mv: None,
        is_approximate: true,
        note: Some("HID++ 1.0 粗略档位估算".into()),
    })
}

/// Maps Logitech HID++ `0x0005` `GetDeviceType` enum to WinDeck peripheral kind.
pub fn map_logi_device_type(dtype: u8) -> &'static str {
    match dtype {
        0 | 2 => "keyboard",
        3 | 4 | 5 => "mouse",
        8 => "audio",
        _ => "other",
    }
}

/// Verified Razer wireless mouse/keyboard metadata from upstream OpenRazer drivers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RazerPidSpec {
    pub pid: u16,
    pub tx_id: u8,
    pub kind: &'static str,
    pub is_wireless_dongle: bool,
    pub is_aa_battery: bool,
}

const RAZER_WIRELESS_PIDS: &[RazerPidSpec] = &[
    // Legacy tx_id = 0xFF
    RazerPidSpec { pid: 0x0045, tx_id: 0xFF, kind: "mouse", is_wireless_dongle: true, is_aa_battery: false }, // Mamba Wireless
    RazerPidSpec { pid: 0x007A, tx_id: 0xFF, kind: "mouse", is_wireless_dongle: false, is_aa_battery: false }, // Viper Ultimate Wired
    RazerPidSpec { pid: 0x007B, tx_id: 0xFF, kind: "mouse", is_wireless_dongle: true, is_aa_battery: false }, // Viper Ultimate Wireless
    RazerPidSpec { pid: 0x0083, tx_id: 0xFF, kind: "mouse", is_wireless_dongle: true, is_aa_battery: true }, // Basilisk X HyperSpeed
    // tx_id = 0x3F
    RazerPidSpec { pid: 0x0072, tx_id: 0x3F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: false }, // Mamba Wireless Receiver
    RazerPidSpec { pid: 0x0073, tx_id: 0x3F, kind: "mouse", is_wireless_dongle: false, is_aa_battery: false }, // Mamba Wireless Wired
    RazerPidSpec { pid: 0x007C, tx_id: 0x3F, kind: "mouse", is_wireless_dongle: false, is_aa_battery: false }, // DeathAdder V2 Pro Wired
    RazerPidSpec { pid: 0x007D, tx_id: 0x3F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: false }, // DeathAdder V2 Pro Wireless
    // Modern mice tx_id = 0x1F
    RazerPidSpec { pid: 0x0062, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: true }, // Atheris
    RazerPidSpec { pid: 0x0077, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: false }, // Pro Click Wireless
    RazerPidSpec { pid: 0x0080, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: false, is_aa_battery: false }, // Pro Click Wired
    RazerPidSpec { pid: 0x0086, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: false, is_aa_battery: false }, // Basilisk Ultimate Wired
    RazerPidSpec { pid: 0x0088, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: false }, // Basilisk Ultimate Wireless
    RazerPidSpec { pid: 0x008F, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: false, is_aa_battery: false }, // Naga Pro Wired
    RazerPidSpec { pid: 0x0090, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: false }, // Naga Pro Wireless
    RazerPidSpec { pid: 0x0094, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: true }, // Orochi V2 2.4G
    RazerPidSpec { pid: 0x009A, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: true }, // Pro Click Mini
    RazerPidSpec { pid: 0x009C, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: true }, // DeathAdder V2 X HyperSpeed
    RazerPidSpec { pid: 0x009E, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: false, is_aa_battery: false }, // Viper Mini SE Wired
    RazerPidSpec { pid: 0x009F, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: false }, // Viper Mini SE Wireless
    RazerPidSpec { pid: 0x00A5, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: false, is_aa_battery: false }, // Viper V2 Pro Wired
    RazerPidSpec { pid: 0x00A6, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: false }, // Viper V2 Pro Wireless
    RazerPidSpec { pid: 0x00A7, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: false, is_aa_battery: false }, // Naga V2 Pro Wired
    RazerPidSpec { pid: 0x00A8, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: false }, // Naga V2 Pro Wireless
    RazerPidSpec { pid: 0x00AA, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: false, is_aa_battery: false }, // Basilisk V3 Pro Wired
    RazerPidSpec { pid: 0x00AB, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: false }, // Basilisk V3 Pro Wireless
    RazerPidSpec { pid: 0x00AF, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: false, is_aa_battery: false }, // Cobra Pro Wired
    RazerPidSpec { pid: 0x00B0, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: false }, // Cobra Pro Wireless
    RazerPidSpec { pid: 0x00B3, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: false }, // HyperPolling Wireless Dongle
    RazerPidSpec { pid: 0x00B4, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: true }, // Naga V2 HyperSpeed
    RazerPidSpec { pid: 0x00B6, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: false, is_aa_battery: false }, // DeathAdder V3 Pro Wired
    RazerPidSpec { pid: 0x00B7, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: false }, // DeathAdder V3 Pro Wireless
    RazerPidSpec { pid: 0x00B8, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: true }, // Viper V3 HyperSpeed
    RazerPidSpec { pid: 0x00B9, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: true }, // Basilisk V3 X HyperSpeed
    RazerPidSpec { pid: 0x00BE, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: false, is_aa_battery: false }, // DeathAdder V4 Pro Wired
    RazerPidSpec { pid: 0x00BF, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: false }, // DeathAdder V4 Pro Wireless
    RazerPidSpec { pid: 0x00C0, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: false, is_aa_battery: false }, // Viper V3 Pro Wired
    RazerPidSpec { pid: 0x00C1, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: false }, // Viper V3 Pro Wireless
    RazerPidSpec { pid: 0x00C2, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: false, is_aa_battery: false }, // DeathAdder V3 Pro Wired Alt
    RazerPidSpec { pid: 0x00C3, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: false }, // DeathAdder V3 Pro Wireless Alt
    RazerPidSpec { pid: 0x00C4, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: false, is_aa_battery: false }, // DeathAdder V3 HyperSpeed Wired
    RazerPidSpec { pid: 0x00C5, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: false }, // DeathAdder V3 HyperSpeed Wireless
    RazerPidSpec { pid: 0x00C7, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: false, is_aa_battery: false }, // Pro Click V2 Vertical Wired
    RazerPidSpec { pid: 0x00C8, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: false }, // Pro Click V2 Vertical Wireless
    RazerPidSpec { pid: 0x00CC, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: false, is_aa_battery: false }, // Basilisk V3 Pro 35K Wired
    RazerPidSpec { pid: 0x00CD, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: false }, // Basilisk V3 Pro 35K Wireless
    RazerPidSpec { pid: 0x00D0, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: false, is_aa_battery: false }, // Pro Click V2 Wired
    RazerPidSpec { pid: 0x00D1, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: false }, // Pro Click V2 Wireless
    RazerPidSpec { pid: 0x00D3, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: false, is_aa_battery: true }, // Basilisk Mobile Wired
    RazerPidSpec { pid: 0x00D4, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: true }, // Basilisk Mobile Wireless
    RazerPidSpec { pid: 0x00D6, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: false, is_aa_battery: false }, // Basilisk V3 Pro 35K Green Wired
    RazerPidSpec { pid: 0x00D7, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: false }, // Basilisk V3 Pro 35K Green Wireless
    RazerPidSpec { pid: 0x00DA, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: false, is_aa_battery: false }, // Cobra HyperSpeed Wired
    RazerPidSpec { pid: 0x00DB, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: false }, // Cobra HyperSpeed Wireless
    RazerPidSpec { pid: 0x00DE, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: false, is_aa_battery: false }, // Viper V3 Pro SE Wired
    RazerPidSpec { pid: 0x00DF, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: false }, // Viper V3 Pro SE Wireless
    RazerPidSpec { pid: 0x00E0, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: true }, // Orochi V2 2026 Receiver
    RazerPidSpec { pid: 0x00E5, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: false, is_aa_battery: false }, // Viper V4 Pro Wired
    RazerPidSpec { pid: 0x00E6, tx_id: 0x1F, kind: "mouse", is_wireless_dongle: true, is_aa_battery: false }, // Viper V4 Pro Wireless
    // Wireless Keyboards
    RazerPidSpec { pid: 0x0258, tx_id: 0x1F, kind: "keyboard", is_wireless_dongle: false, is_aa_battery: false }, // BlackWidow V3 Mini Wired
    RazerPidSpec { pid: 0x025A, tx_id: 0x1F, kind: "keyboard", is_wireless_dongle: false, is_aa_battery: false }, // BlackWidow V3 Pro Wired
    RazerPidSpec { pid: 0x025C, tx_id: 0x9F, kind: "keyboard", is_wireless_dongle: true, is_aa_battery: false }, // BlackWidow V3 Pro Wireless
    RazerPidSpec { pid: 0x0271, tx_id: 0x9F, kind: "keyboard", is_wireless_dongle: true, is_aa_battery: false }, // BlackWidow V3 Mini Wireless
    RazerPidSpec { pid: 0x0290, tx_id: 0x9F, kind: "keyboard", is_wireless_dongle: true, is_aa_battery: false }, // DeathStalker V2 Pro Wireless
    RazerPidSpec { pid: 0x0292, tx_id: 0x1F, kind: "keyboard", is_wireless_dongle: false, is_aa_battery: false }, // DeathStalker V2 Pro Wired
    RazerPidSpec { pid: 0x0296, tx_id: 0x9F, kind: "keyboard", is_wireless_dongle: true, is_aa_battery: false }, // DeathStalker V2 Pro TKL Wireless
    RazerPidSpec { pid: 0x0298, tx_id: 0x1F, kind: "keyboard", is_wireless_dongle: false, is_aa_battery: false }, // DeathStalker V2 Pro TKL Wired
    RazerPidSpec { pid: 0x02B9, tx_id: 0x1F, kind: "keyboard", is_wireless_dongle: false, is_aa_battery: false }, // BlackWidow V4 Mini Wired
    RazerPidSpec { pid: 0x02BA, tx_id: 0x9F, kind: "keyboard", is_wireless_dongle: true, is_aa_battery: false }, // BlackWidow V4 Mini Wireless
    RazerPidSpec { pid: 0x02D2, tx_id: 0x9F, kind: "keyboard", is_wireless_dongle: true, is_aa_battery: false }, // BlackWidow V4 LP TKL Wireless
    RazerPidSpec { pid: 0x02D4, tx_id: 0x1F, kind: "keyboard", is_wireless_dongle: false, is_aa_battery: false }, // BlackWidow V4 LP TKL Wired
    RazerPidSpec { pid: 0x02D5, tx_id: 0x9F, kind: "keyboard", is_wireless_dongle: true, is_aa_battery: false }, // BlackWidow V4 TKL Wireless
    RazerPidSpec { pid: 0x02D7, tx_id: 0x1F, kind: "keyboard", is_wireless_dongle: false, is_aa_battery: false }, // BlackWidow V4 TKL Wired
];

pub fn lookup_razer_pid(pid: u16) -> Option<RazerPidSpec> {
    RAZER_WIRELESS_PIDS.iter().copied().find(|s| s.pid == pid)
}

/// Builds a 91-byte Windows HID Feature Report (`[0x00, 90-byte razer_report]`).
pub fn build_razer_feature_report(tx_id: u8, command_class: u8, command_id: u8, data_size: u8) -> [u8; 91] {
    let mut buf = [0u8; 91];
    // buf[0] is Windows HID Report ID = 0x00; report starts at buf[1..91].
    let r = &mut buf[1..91];
    r[0] = 0x00; // status: new command
    r[1] = tx_id;
    r[2] = 0x00; // remaining packets (BE hi)
    r[3] = 0x00; // remaining packets (BE lo)
    r[4] = 0x00; // protocol_type
    r[5] = data_size;
    r[6] = command_class;
    r[7] = command_id;
    let mut crc = 0u8;
    for &b in &r[2..88] {
        crc ^= b;
    }
    r[88] = crc;
    r[89] = 0x00;
    buf
}

/// Scales Razer raw battery level (`0..=255`) to `0..=100%`.
pub fn scale_razer_battery(raw: u8) -> u8 {
    (((raw as u32) * 100 + 127) / 255).min(100) as u8
}

/// Decodes a Sony DualSense (`0x0CE6` / `0x0DF2`) input report per Linux `hid-playstation.c`.
pub fn decode_dualsense_report(buf: &[u8]) -> Option<DecodedBattery> {
    let status0 = if buf.len() >= 64 && buf[0] == 0x01 {
        buf[53]
    } else if buf.len() >= 78 && buf[0] == 0x31 {
        buf[54]
    } else {
        return None;
    };
    let cap = status0 & 0x0F;
    let chg = (status0 >> 4) & 0x0F;
    match chg {
        0x0 => Some(DecodedBattery {
            percent: Some(cap.saturating_mul(10).saturating_add(5).min(100)),
            charging_status: "discharging",
            rechargeable: Some(true),
            voltage_mv: None,
            is_approximate: true,
            note: Some("按 10% 步进上报".into()),
        }),
        0x1 => Some(DecodedBattery {
            percent: Some(cap.saturating_mul(10).saturating_add(5).min(100)),
            charging_status: "charging",
            rechargeable: Some(true),
            voltage_mv: None,
            is_approximate: true,
            note: Some("按 10% 步进上报".into()),
        }),
        0x2 => Some(DecodedBattery {
            percent: Some(100),
            charging_status: "full",
            rechargeable: Some(true),
            voltage_mv: None,
            is_approximate: false,
            note: None,
        }),
        0xA | 0xB | 0xF => Some(DecodedBattery {
            percent: None,
            charging_status: "error",
            rechargeable: Some(true),
            voltage_mv: None,
            is_approximate: false,
            note: Some("手柄报告充电/温度异常".into()),
        }),
        _ => None,
    }
}

/// Decodes a Sony DualShock 4 (`0x05C4` / `0x09CC` / dongle `0x0BA0`) input report.
pub fn decode_dualshock4_report(buf: &[u8]) -> Option<DecodedBattery> {
    let status0 = if buf.len() >= 64 && buf[0] == 0x01 {
        buf[30]
    } else if buf.len() >= 78 && buf[0] == 0x11 {
        buf[32]
    } else {
        return None;
    };
    let cap = status0 & 0x0F;
    let cable = (status0 & 0x10) != 0;
    if cable {
        if cap < 10 {
            Some(DecodedBattery {
                percent: Some(cap * 10 + 5),
                charging_status: "charging",
                rechargeable: Some(true),
                voltage_mv: None,
                is_approximate: true,
                note: Some("按 10% 步进上报".into()),
            })
        } else if cap == 10 {
            Some(DecodedBattery {
                percent: Some(100),
                charging_status: "charging",
                rechargeable: Some(true),
                voltage_mv: None,
                is_approximate: true,
                note: None,
            })
        } else if cap == 11 {
            Some(DecodedBattery {
                percent: Some(100),
                charging_status: "full",
                rechargeable: Some(true),
                voltage_mv: None,
                is_approximate: false,
                note: None,
            })
        } else {
            None
        }
    } else if cap <= 10 {
        let pct = if cap < 10 { cap * 10 + 5 } else { 100 };
        Some(DecodedBattery {
            percent: Some(pct),
            charging_status: "discharging",
            rechargeable: Some(true),
            voltage_mv: None,
            is_approximate: cap < 10,
            note: (cap < 10).then(|| "按 10% 步进上报".into()),
        })
    } else {
        None
    }
}

/// Maps `XInputGetBatteryInformation` type & level into a `DecodedBattery`.
pub fn decode_xinput_battery(bat_type: u8, bat_level: u8) -> Option<(DecodedBattery, &'static str)> {
    // 0=DISCONNECTED, 1=WIRED, 2=ALKALINE, 3=NIMH, 0xFF=UNKNOWN
    let (transport, rechargeable, label) = match bat_type {
        1 => ("usb", None, "有线直连"),
        2 => ("xinput", Some(false), "碱性干电池 · 4 档粗略电量"),
        3 => ("xinput", Some(true), "可充电电池 · 4 档粗略电量"),
        _ => return None,
    };
    if bat_type == 1 {
        return Some((
            DecodedBattery {
                percent: Some(100),
                charging_status: "full",
                rechargeable: None,
                voltage_mv: None,
                is_approximate: false,
                note: Some(label.into()),
            },
            transport,
        ));
    }
    let pct = match bat_level {
        0 => 10,  // BATTERY_LEVEL_EMPTY
        1 => 25,  // BATTERY_LEVEL_LOW
        2 => 65,  // BATTERY_LEVEL_MEDIUM
        3 => 100, // BATTERY_LEVEL_FULL
        _ => return None,
    };
    Some((
        DecodedBattery {
            percent: Some(pct),
            charging_status: "discharging",
            rechargeable,
            voltage_mv: None,
            is_approximate: true,
            note: Some(label.into()),
        },
        transport,
    ))
}

/// Scales a standard HID usage value inside `[logical_min, logical_max]` to `0..=100%`.
pub fn scale_hid_battery_value(value: u32, logical_min: i32, logical_max: i32) -> Option<u8> {
    if logical_max <= logical_min || logical_min < 0 {
        return None;
    }
    let lo = logical_min as u64;
    let hi = logical_max as u64;
    let v = (value as u64).clamp(lo, hi);
    let span = hi - lo;
    let pct = ((v - lo) * 100 + span / 2) / span;
    Some(pct.min(100) as u8)
}

/// Heuristic to detect whether a USB peripheral description represents a 2.4G wireless receiver.
pub fn looks_like_24g_wireless(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l.contains("receiver")
        || l.contains("dongle")
        || l.contains("wireless")
        || l.contains("2.4g")
        || l.contains("2.4 ghz")
        || l.contains("lightspeed")
        || l.contains("hyperspeed")
        || l.contains("slipstream")
        || l.contains("unifying")
        || l.contains("logi bolt")
        || l.contains("接收器")
        || l.contains("无线")
}

/// Scans all supported 2.4G / USB wireless peripherals (and discovers unsupported physical ones).
/// `bt_container_ids` holds lowercase container GUIDs already collected by the Bluetooth scanner
/// so BLE/BT HID devices are not double-counted.
pub fn scan_wireless_peripherals(
    bt_container_ids: &HashSet<String>,
    low_threshold_pct: u8,
    ignored_ids: &HashSet<&str>,
) -> Vec<BluetoothDeviceInfo> {
    win_hid::scan_all(bt_container_ids, low_threshold_pct, ignored_ids)
}

#[cfg(windows)]
mod win_hid {
    use super::*;
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::mem::{size_of, transmute_copy};
    use std::sync::OnceLock;
    use std::time::{Duration, Instant};

    use uuid::Uuid;
    use windows::core::{GUID, PCSTR, PCWSTR};
    use windows::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_IO_PENDING, HANDLE, HMODULE, INVALID_HANDLE_VALUE,
        WAIT_OBJECT_0,
    };
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, ReadFile, WriteFile, FILE_FLAGS_AND_ATTRIBUTES, FILE_FLAG_OVERLAPPED,
        FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows::Win32::System::Threading::{
        CreateEventW, ResetEvent, WaitForMultipleObjects, WaitForSingleObject,
    };
    use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

    use crate::core::bluetooth::infer_bt_kind;
    use crate::core::wireless_vendors::{
        decode_atk_proto2, decode_compx_17, decode_compx_beken_passive, decode_corsair_void,
        decode_hyperx_flight, decode_mchose_g98v2, decode_mchose_headset, decode_nintendo_report,
        decode_rog_reply, decode_sony_pulse3d, decode_ss_headset, decode_ss_mouse,
        normalize_unnumbered_read, parse_hid_collection, parse_hid_interface_num,
        parse_rog_omni_paired_pids, RogConn, RogIface, RogModel, RogProto, SsHeadsetFamily,
        SsMouseProto, ASUS_OMNI_PID, ASUS_VID, COMPX_BEKEN_PIDS, COMPX_BEKEN_VID, COMPX_V1_VIDS,
        CORSAIR_VID, CORSAIR_VOID_PIDS, HYPERX_HP_VID, HYPERX_KINGSTON_VID, ROG_MODELS,
        SS_HEADSETS, SS_MICE, STEELSERIES_VID,
    };

    const GENERIC_READ_FLAG: u32 = 0x8000_0000;
    const GENERIC_WRITE_FLAG: u32 = 0x4000_0000;
    const DIGCF_PRESENT: u32 = 0x02;
    const DIGCF_DEVICEINTERFACE: u32 = 0x10;
    const HIDP_STATUS_SUCCESS: i32 = 0x0011_0000;
    const HIDP_FEATURE: u32 = 2;
    const HIDPP_SW_ID: u8 = 0x0A;
    const CR_SUCCESS: u32 = 0;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct SpDeviceInterfaceData {
        cb_size: u32,
        interface_class_guid: GUID,
        flags: u32,
        reserved: usize,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct HiddAttributes {
        size: u32,
        vendor_id: u16,
        product_id: u16,
        version_number: u16,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct HidpCaps {
        usage: u16,
        usage_page: u16,
        input_report_byte_length: u16,
        output_report_byte_length: u16,
        feature_report_byte_length: u16,
        reserved: [u16; 17],
        number_link_collection_nodes: u16,
        number_input_button_caps: u16,
        number_input_value_caps: u16,
        number_input_data_indices: u16,
        number_output_button_caps: u16,
        number_output_value_caps: u16,
        number_output_data_indices: u16,
        number_feature_button_caps: u16,
        number_feature_value_caps: u16,
        number_feature_data_indices: u16,
    }

    const _: () = assert!(size_of::<HidpCaps>() == 64);

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct HidpValueCaps {
        usage_page: u16,
        report_id: u8,
        is_alias: u8,
        bit_field: u16,
        link_collection: u16,
        link_usage: u16,
        link_usage_page: u16,
        is_range: u8,
        is_string_range: u8,
        is_designator_range: u8,
        is_absolute: u8,
        has_null: u8,
        reserved: u8,
        bit_size: u16,
        report_count: u16,
        reserved2: [u16; 5],
        units_exp: u32,
        units: u32,
        logical_min: i32,
        logical_max: i32,
        physical_min: i32,
        physical_max: i32,
        usage_min: u16,
        usage_max: u16,
        string_min: u16,
        string_max: u16,
        designator_min: u16,
        designator_max: u16,
        data_index_min: u16,
        data_index_max: u16,
    }

    const _: () = assert!(size_of::<HidpValueCaps>() == 72);

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct XInputBatteryInfo {
        battery_type: u8,
        battery_level: u8,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct DevPropKey {
        fmtid: GUID,
        pid: u32,
    }

    const DEVPKEY_DEVICE_CONTAINER_ID: DevPropKey = DevPropKey {
        fmtid: GUID::from_u128(0x8C7ED206_3F8A_4827_B3AB_AE9E1FAEFC6C),
        pid: 2,
    };

    #[link(name = "cfgmgr32")]
    extern "system" {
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

    struct HidApi {
        setup_get_class_devs: unsafe extern "system" fn(*const GUID, *const u16, *mut c_void, u32) -> *mut c_void,
        setup_enum_ifaces: unsafe extern "system" fn(*mut c_void, *mut c_void, *const GUID, u32, *mut SpDeviceInterfaceData) -> i32,
        setup_get_iface_detail: unsafe extern "system" fn(*mut c_void, *mut SpDeviceInterfaceData, *mut c_void, u32, *mut u32, *mut c_void) -> i32,
        setup_destroy_list: unsafe extern "system" fn(*mut c_void) -> i32,
        hid_get_guid: unsafe extern "system" fn(*mut GUID),
        hid_get_attrs: unsafe extern "system" fn(HANDLE, *mut HiddAttributes) -> u8,
        hid_get_product: unsafe extern "system" fn(HANDLE, *mut c_void, u32) -> u8,
        hid_get_mfr: unsafe extern "system" fn(HANDLE, *mut c_void, u32) -> u8,
        hid_get_preparsed: unsafe extern "system" fn(HANDLE, *mut *mut c_void) -> u8,
        hid_free_preparsed: unsafe extern "system" fn(*mut c_void) -> u8,
        hidp_get_caps: unsafe extern "system" fn(*mut c_void, *mut HidpCaps) -> i32,
        hidp_get_value_caps: unsafe extern "system" fn(u32, *mut HidpValueCaps, *mut u16, *mut c_void) -> i32,
        hidp_get_usage_value: unsafe extern "system" fn(u32, u16, u16, u16, *mut u32, *mut c_void, *const u8, u32) -> i32,
        hid_get_feature: unsafe extern "system" fn(HANDLE, *mut c_void, u32) -> u8,
        hid_set_feature: unsafe extern "system" fn(HANDLE, *const c_void, u32) -> u8,
        hid_flush_queue: unsafe extern "system" fn(HANDLE) -> u8,
    }

    unsafe impl Send for HidApi {}
    unsafe impl Sync for HidApi {}

    type XInputGetBatFn = unsafe extern "system" fn(u32, u8, *mut XInputBatteryInfo) -> u32;

    static HID_API: OnceLock<Option<HidApi>> = OnceLock::new();
    static XINPUT_API: OnceLock<Option<XInputGetBatFn>> = OnceLock::new();

    unsafe fn load_sym<T: Copy>(h: HMODULE, name: &[u8]) -> Option<T> {
        debug_assert_eq!(size_of::<T>(), size_of::<*const ()>());
        let p = GetProcAddress(h, PCSTR(name.as_ptr()))? as *const ();
        Some(transmute_copy::<*const (), T>(&p))
    }

    fn load_dll(name: &str) -> Option<HMODULE> {
        let w: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe { LoadLibraryW(PCWSTR(w.as_ptr())).ok() }
    }

    fn hid_api() -> Option<&'static HidApi> {
        HID_API
            .get_or_init(|| unsafe {
                let setup = load_dll("setupapi.dll")?;
                let hid = load_dll("hid.dll")?;
                Some(HidApi {
                    setup_get_class_devs: load_sym(setup, b"SetupDiGetClassDevsW\0")?,
                    setup_enum_ifaces: load_sym(setup, b"SetupDiEnumDeviceInterfaces\0")?,
                    setup_get_iface_detail: load_sym(setup, b"SetupDiGetDeviceInterfaceDetailW\0")?,
                    setup_destroy_list: load_sym(setup, b"SetupDiDestroyDeviceInfoList\0")?,
                    hid_get_guid: load_sym(hid, b"HidD_GetHidGuid\0")?,
                    hid_get_attrs: load_sym(hid, b"HidD_GetAttributes\0")?,
                    hid_get_product: load_sym(hid, b"HidD_GetProductString\0")?,
                    hid_get_mfr: load_sym(hid, b"HidD_GetManufacturerString\0")?,
                    hid_get_preparsed: load_sym(hid, b"HidD_GetPreparsedData\0")?,
                    hid_free_preparsed: load_sym(hid, b"HidD_FreePreparsedData\0")?,
                    hidp_get_caps: load_sym(hid, b"HidP_GetCaps\0")?,
                    hidp_get_value_caps: load_sym(hid, b"HidP_GetValueCaps\0")?,
                    hidp_get_usage_value: load_sym(hid, b"HidP_GetUsageValue\0")?,
                    hid_get_feature: load_sym(hid, b"HidD_GetFeature\0")?,
                    hid_set_feature: load_sym(hid, b"HidD_SetFeature\0")?,
                    hid_flush_queue: load_sym(hid, b"HidD_FlushQueue\0")?,
                })
            })
            .as_ref()
    }

    fn xinput_fn() -> Option<XInputGetBatFn> {
        *XINPUT_API.get_or_init(|| unsafe {
            for dll in ["xinput1_4.dll", "xinput1_3.dll"] {
                if let Some(h) = load_dll(dll) {
                    if let Some(f) = load_sym::<XInputGetBatFn>(h, b"XInputGetBatteryInformation\0") {
                        return Some(f);
                    }
                }
            }
            None
        })
    }

    struct OwnedHandle(HANDLE);
    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_invalid() && !self.0 .0.is_null() {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    fn open_hid(path: &str, access: u32, overlapped: bool) -> Option<OwnedHandle> {
        let w: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        let flags = if overlapped {
            FILE_FLAG_OVERLAPPED
        } else {
            FILE_FLAGS_AND_ATTRIBUTES(0)
        };
        let h = unsafe {
            CreateFileW(
                PCWSTR(w.as_ptr()),
                access,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                flags,
                None,
            )
            .ok()?
        };
        if h == INVALID_HANDLE_VALUE || h.0.is_null() {
            return None;
        }
        Some(OwnedHandle(h))
    }

    fn container_id_from_hid_path(path: &str) -> Option<String> {
        let stripped = path
            .strip_prefix(r"\\?\")
            .or_else(|| path.strip_prefix(r"\\.\"))
            .unwrap_or(path);
        let before_guid = stripped.rsplit_once("#{")?.0;
        let inst_id = before_guid.replace('#', "\\");
        let w: Vec<u16> = inst_id.encode_utf16().chain(std::iter::once(0)).collect();
        let mut dn = 0u32;
        if unsafe { CM_Locate_DevNodeW(&mut dn, w.as_ptr(), 0) } != CR_SUCCESS {
            return None;
        }
        let mut ptype = 0u32;
        let mut raw = [0u8; 16];
        let mut sz = 16u32;
        let cr = unsafe {
            CM_Get_DevNode_PropertyW(
                dn,
                &DEVPKEY_DEVICE_CONTAINER_ID,
                &mut ptype,
                raw.as_mut_ptr().cast::<c_void>(),
                &mut sz,
                0,
            )
        };
        if cr != CR_SUCCESS || sz != 16 {
            return None;
        }
        let guid = Uuid::from_bytes_le(raw).to_string().to_ascii_lowercase();
        if guid == "00000000-0000-0000-0000-000000000000" {
            None
        } else {
            Some(guid)
        }
    }

    fn is_bt_hid_path(path: &str) -> bool {
        let l = path.to_ascii_lowercase();
        l.contains("{00001812-")
            || l.contains("{00001124-")
            || l.contains("bthle")
            || l.contains("bthenum")
    }

    fn hid_string(
        f: unsafe extern "system" fn(HANDLE, *mut c_void, u32) -> u8,
        h: HANDLE,
    ) -> String {
        let mut buf = [0u16; 128];
        if unsafe { f(h, buf.as_mut_ptr().cast::<c_void>(), (buf.len() * 2) as u32) } == 0 {
            return String::new();
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..end]).trim().to_string()
    }

    #[derive(Debug, Clone)]
    struct HidEntry {
        path: String,
        group_key: String,
        container_id: Option<String>,
        is_bt_bus: bool,
        vid: u16,
        pid: u16,
        manufacturer: String,
        product: String,
        usage_page: u16,
        usage: u16,
        in_len: u16,
        out_len: u16,
        feat_len: u16,
    }

    fn enumerate_hid_entries(api: &HidApi) -> Vec<HidEntry> {
        let mut guid = GUID::default();
        unsafe { (api.hid_get_guid)(&mut guid) };
        let hdev = unsafe {
            (api.setup_get_class_devs)(
                &guid,
                std::ptr::null(),
                std::ptr::null_mut(),
                DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
            )
        };
        if hdev.is_null() || hdev as isize == -1 {
            return Vec::new();
        }

        let mut out = Vec::new();
        let detail_cb = if size_of::<usize>() == 8 { 8u32 } else { 6u32 };
        let mut idx = 0u32;
        loop {
            let mut idata = SpDeviceInterfaceData {
                cb_size: size_of::<SpDeviceInterfaceData>() as u32,
                interface_class_guid: GUID::default(),
                flags: 0,
                reserved: 0,
            };
            if unsafe { (api.setup_enum_ifaces)(hdev, std::ptr::null_mut(), &guid, idx, &mut idata) }
                == 0
            {
                break;
            }
            idx += 1;

            let mut req = 0u32;
            unsafe {
                (api.setup_get_iface_detail)(
                    hdev,
                    &mut idata,
                    std::ptr::null_mut(),
                    0,
                    &mut req,
                    std::ptr::null_mut(),
                );
            }
            if req < 8 || req > 4096 {
                continue;
            }
            let mut raw = vec![0u8; req as usize];
            raw[..4].copy_from_slice(&detail_cb.to_le_bytes());
            if unsafe {
                (api.setup_get_iface_detail)(
                    hdev,
                    &mut idata,
                    raw.as_mut_ptr().cast::<c_void>(),
                    req,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            } == 0
            {
                continue;
            }
            let u16_bytes = &raw[4..];
            let mut wide = Vec::with_capacity(u16_bytes.len() / 2);
            for chunk in u16_bytes.chunks_exact(2) {
                let u = u16::from_le_bytes([chunk[0], chunk[1]]);
                if u == 0 {
                    break;
                }
                wide.push(u);
            }
            let path = String::from_utf16_lossy(&wide);
            if path.is_empty() {
                continue;
            }

            // Metadata query only (desired_access = 0 succeeds even for OS-exclusive mice/keyboards).
            let Some(h) = open_hid(&path, 0, false) else {
                continue;
            };
            let mut attrs = HiddAttributes {
                size: size_of::<HiddAttributes>() as u32,
                ..Default::default()
            };
            if unsafe { (api.hid_get_attrs)(h.0, &mut attrs) } == 0 || attrs.vendor_id == 0 {
                continue;
            }
            let product = hid_string(api.hid_get_product, h.0);
            let manufacturer = hid_string(api.hid_get_mfr, h.0);

            let mut pp: *mut c_void = std::ptr::null_mut();
            let (mut up, mut u, mut ir, mut or_, mut fr) = (0, 0, 0, 0, 0);
            if unsafe { (api.hid_get_preparsed)(h.0, &mut pp) } != 0 && !pp.is_null() {
                let mut caps: HidpCaps = unsafe { std::mem::zeroed() };
                if unsafe { (api.hidp_get_caps)(pp, &mut caps) } == HIDP_STATUS_SUCCESS {
                    up = caps.usage_page;
                    u = caps.usage;
                    ir = caps.input_report_byte_length;
                    or_ = caps.output_report_byte_length;
                    fr = caps.feature_report_byte_length;
                }
                unsafe {
                    (api.hid_free_preparsed)(pp);
                }
            }

            let container_id = container_id_from_hid_path(&path);
            let group_key = container_id
                .clone()
                .unwrap_or_else(|| format!("vp:{:04x}:{:04x}", attrs.vendor_id, attrs.product_id));
            let is_bt_bus = is_bt_hid_path(&path);

            out.push(HidEntry {
                path,
                group_key,
                container_id,
                is_bt_bus,
                vid: attrs.vendor_id,
                pid: attrs.product_id,
                manufacturer,
                product,
                usage_page: up,
                usage: u,
                in_len: ir,
                out_len: or_,
                feat_len: fr,
            });
        }

        unsafe {
            (api.setup_destroy_list)(hdev);
        }
        out
    }

    fn write_overlapped(h: HANDLE, data: &[u8], timeout_ms: u32) -> bool {
        let Ok(ev) = (unsafe { CreateEventW(None, true, false, None) }) else {
            return false;
        };
        let _ev_guard = OwnedHandle(ev);
        let mut ov = OVERLAPPED {
            hEvent: ev,
            ..Default::default()
        };
        let mut written = 0u32;
        let res = unsafe { WriteFile(h, Some(data), Some(&mut written), Some(&mut ov)) };
        if res.is_ok() {
            return written as usize == data.len();
        }
        if unsafe { GetLastError() } != ERROR_IO_PENDING {
            return false;
        }
        let wait = unsafe { WaitForSingleObject(ev, timeout_ms) };
        if wait == WAIT_OBJECT_0 {
            let ok = unsafe { GetOverlappedResult(h, &ov, &mut written, false) }.is_ok();
            return ok && written as usize == data.len();
        }
        unsafe {
            let _ = CancelIoEx(h, Some(&ov));
            let _ = GetOverlappedResult(h, &ov, &mut written, true);
        }
        false
    }

    fn read_overlapped_once(h: HANDLE, len: usize, timeout_ms: u32) -> Option<Vec<u8>> {
        let ev = unsafe { CreateEventW(None, true, false, None) }.ok()?;
        let _ev_guard = OwnedHandle(ev);
        let mut ov = OVERLAPPED {
            hEvent: ev,
            ..Default::default()
        };
        let mut buf = vec![0u8; len];
        let mut got = 0u32;
        let res = unsafe { ReadFile(h, Some(&mut buf), Some(&mut got), Some(&mut ov)) };
        if res.is_ok() {
            buf.truncate(got as usize);
            return Some(buf);
        }
        if unsafe { GetLastError() } != ERROR_IO_PENDING {
            return None;
        }
        let wait = unsafe { WaitForSingleObject(ev, timeout_ms) };
        if wait == WAIT_OBJECT_0
            && unsafe { GetOverlappedResult(h, &ov, &mut got, false) }.is_ok()
        {
            buf.truncate(got as usize);
            return Some(buf);
        }
        unsafe {
            let _ = CancelIoEx(h, Some(&ov));
            let _ = GetOverlappedResult(h, &ov, &mut got, true);
        }
        None
    }

    struct PendingRead {
        handle: HANDLE,
        ev: OwnedHandle,
        ov: Box<OVERLAPPED>,
        buf: Box<[u8]>,
        active: bool,
    }

    impl PendingRead {
        fn new(handle: HANDLE, len: usize) -> Option<Self> {
            let ev = OwnedHandle(unsafe { CreateEventW(None, true, false, None) }.ok()?);
            let ov = Box::new(OVERLAPPED {
                hEvent: ev.0,
                ..Default::default()
            });
            Some(Self {
                handle,
                ev,
                ov,
                buf: vec![0u8; len].into_boxed_slice(),
                active: false,
            })
        }

        fn arm(&mut self) -> Option<Vec<u8>> {
            if self.active {
                return None;
            }
            unsafe {
                let _ = ResetEvent(self.ev.0);
            }
            self.ov.Internal = 0;
            self.ov.InternalHigh = 0;
            let mut got = 0u32;
            let res = unsafe {
                ReadFile(
                    self.handle,
                    Some(&mut self.buf),
                    Some(&mut got),
                    Some(&mut *self.ov),
                )
            };
            if res.is_ok() {
                return Some(self.buf[..got as usize].to_vec());
            }
            if unsafe { GetLastError() } == ERROR_IO_PENDING {
                self.active = true;
            }
            None
        }

        fn finish(&mut self) -> Option<Vec<u8>> {
            if !self.active {
                return None;
            }
            self.active = false;
            let mut got = 0u32;
            if unsafe { GetOverlappedResult(self.handle, &*self.ov, &mut got, false) }.is_ok() {
                Some(self.buf[..got as usize].to_vec())
            } else {
                None
            }
        }
    }

    impl Drop for PendingRead {
        fn drop(&mut self) {
            if self.active {
                let mut got = 0u32;
                unsafe {
                    let _ = CancelIoEx(self.handle, Some(&*self.ov));
                    let _ = GetOverlappedResult(self.handle, &*self.ov, &mut got, true);
                }
                self.active = false;
            }
        }
    }

    // ==================== 1. Logitech HID++ 1.0 / 2.0 ====================

    struct LogiChannel {
        short: Option<OwnedHandle>,
        long: Option<OwnedHandle>,
    }

    impl LogiChannel {
        fn xfer<F>(&self, api: &HidApi, pkt: &[u8], timeout_ms: u32, match_fn: F) -> Option<Vec<u8>>
        where
            F: Fn(&[u8]) -> bool,
        {
            let write_h = if pkt.len() == 7 {
                self.short.as_ref()?.0
            } else if pkt.len() == 20 {
                self.long.as_ref()?.0
            } else {
                return None;
            };

            unsafe {
                if let Some(ref s) = self.short {
                    let _ = (api.hid_flush_queue)(s.0);
                }
                if let Some(ref l) = self.long {
                    let _ = (api.hid_flush_queue)(l.0);
                }
            }

            // Arm overlapped reads BEFORE writing so ultra-fast HID++ replies are never missed.
            let mut readers = Vec::with_capacity(2);
            if let Some(ref s) = self.short {
                if let Some(r) = PendingRead::new(s.0, 7) {
                    readers.push(r);
                }
            }
            if let Some(ref l) = self.long {
                if let Some(r) = PendingRead::new(l.0, 20) {
                    readers.push(r);
                }
            }
            if readers.is_empty() {
                return None;
            }
            for r in &mut readers {
                for _ in 0..4 {
                    if r.arm().is_none() {
                        break;
                    }
                }
            }

            if !write_overlapped(write_h, pkt, 180) {
                return None;
            }

            let deadline = Instant::now() + Duration::from_millis(timeout_ms as u64);
            while Instant::now() < deadline {
                let active_idx: Vec<usize> = readers
                    .iter()
                    .enumerate()
                    .filter_map(|(i, r)| r.active.then_some(i))
                    .collect();
                if active_idx.is_empty() {
                    break;
                }
                let events: Vec<HANDLE> = active_idx.iter().map(|&i| readers[i].ev.0).collect();
                let rem = deadline
                    .saturating_duration_since(Instant::now())
                    .as_millis()
                    .max(1) as u32;
                let w = unsafe { WaitForMultipleObjects(&events, false, rem) };
                let base = WAIT_OBJECT_0.0;
                if w.0 < base || (w.0 - base) as usize >= active_idx.len() {
                    break;
                }
                let ridx = active_idx[(w.0 - base) as usize];
                if let Some(data) = readers[ridx].finish() {
                    if match_fn(&data) {
                        return Some(data);
                    }
                }
                // Re-arm immediately to drain unrelated notifications.
                if let Some(imm) = readers[ridx].arm() {
                    if match_fn(&imm) {
                        return Some(imm);
                    }
                }
            }
            None
        }

        fn reg_read(&self, api: &HidApi, dev_idx: u8, sub_id: u8, reg: u8, p0: u8, p1: u8) -> Option<Vec<u8>> {
            let pkt = [0x10, dev_idx, sub_id, reg, p0, p1, 0x00];
            let resp = self.xfer(api, &pkt, 240, |d| {
                if d.len() < 5 || d[1] != dev_idx {
                    return false;
                }
                (d[2] == sub_id && d[3] == reg) || (d[2] == 0x8F && d[3] == sub_id && d[4] == reg)
            })?;
            if resp[2] == 0x8F {
                None
            } else {
                Some(resp)
            }
        }

        fn hidpp2(&self, api: &HidApi, dev_idx: u8, feat_idx: u8, func_id: u8, params: &[u8], timeout_ms: u32) -> Option<Vec<u8>> {
            let func_sw = ((func_id & 0x0F) << 4) | HIDPP_SW_ID;
            let use_long = self.long.is_some();
            if use_long {
                let mut pkt = [0u8; 20];
                pkt[0] = 0x11;
                pkt[1] = dev_idx;
                pkt[2] = feat_idx;
                pkt[3] = func_sw;
                let n = params.len().min(16);
                pkt[4..4 + n].copy_from_slice(&params[..n]);
                self.xfer(api, &pkt, timeout_ms, |d| {
                    if d.len() < 4 || d[1] != dev_idx {
                        return false;
                    }
                    (d[2] == feat_idx && d[3] == func_sw)
                        || (d[2] == 0xFF && d[3] == feat_idx)
                        || (d[2] == 0x8F && d[3] == feat_idx)
                })
            } else {
                let mut pkt = [0u8; 7];
                pkt[0] = 0x10;
                pkt[1] = dev_idx;
                pkt[2] = feat_idx;
                pkt[3] = func_sw;
                let n = params.len().min(3);
                pkt[4..4 + n].copy_from_slice(&params[..n]);
                self.xfer(api, &pkt, timeout_ms, |d| {
                    if d.len() < 4 || d[1] != dev_idx {
                        return false;
                    }
                    (d[2] == feat_idx && d[3] == func_sw)
                        || (d[2] == 0xFF && d[3] == feat_idx)
                        || (d[2] == 0x8F && d[3] == feat_idx)
                })
            }
        }

        fn get_feature_idx(&self, api: &HidApi, dev_idx: u8, feature_id: u16) -> Option<u8> {
            let r = self.hidpp2(api, dev_idx, 0x00, 0x00, &feature_id.to_be_bytes(), 260)?;
            if r.len() >= 5 && r[2] == 0x00 && r[4] != 0 {
                Some(r[4])
            } else {
                None
            }
        }

        fn query_device_name_20(&self, api: &HidApi, dev_idx: u8) -> (Option<String>, Option<&'static str>) {
            let Some(fi) = self.get_feature_idx(api, dev_idx, 0x0005) else {
                return (None, None);
            };
            let name = self.hidpp2(api, dev_idx, fi, 0x00, &[], 240).and_then(|rl| {
                if rl.len() < 5 || rl[2] != fi {
                    return None;
                }
                let nlen = (rl[4] as usize).min(64);
                if nlen == 0 {
                    return None;
                }
                let mut raw = Vec::with_capacity(nlen);
                while raw.len() < nlen {
                    let rc = self.hidpp2(api, dev_idx, fi, 0x01, &[raw.len() as u8], 240)?;
                    if rc.len() <= 4 || rc[2] != fi {
                        break;
                    }
                    raw.extend_from_slice(&rc[4..]);
                }
                raw.truncate(nlen);
                let s = String::from_utf8_lossy(&raw).trim_matches('\0').trim().to_string();
                (!s.is_empty()).then_some(s)
            });
            let kind = self.hidpp2(api, dev_idx, fi, 0x02, &[], 220).and_then(|rt| {
                if rt.len() >= 5 && rt[2] == fi {
                    Some(map_logi_device_type(rt[4]))
                } else {
                    None
                }
            });
            (name, kind)
        }

        fn receiver_paired_name(&self, api: &HidApi, pid: u16, slot: u8) -> Option<String> {
            if self.short.is_none() || slot == 0 || slot > 6 {
                return None;
            }
            if pid == 0xC548 {
                // Logi Bolt pairing name (0xB5 sub 0x60 + slot, part 0x01)
                let r = self.reg_read(api, 0xFF, 0x83, 0xB5, 0x60 + slot, 0x01)?;
                if r.len() < 8 {
                    return None;
                }
                let nlen = (r[6] as usize).min(r.len().saturating_sub(7));
                let s = String::from_utf8_lossy(&r[7..7 + nlen]).trim_matches('\0').trim().to_string();
                return (!s.is_empty()).then_some(s);
            }
            // Unifying / Lightspeed / Nano pairing name (0xB5 sub 0x40 + (slot - 1))
            let r = self.reg_read(api, 0xFF, 0x83, 0xB5, 0x40 + (slot - 1), 0x00)?;
            if r.len() < 7 {
                return None;
            }
            let nlen = (r[5] as usize).min(r.len().saturating_sub(6));
            let s = String::from_utf8_lossy(&r[6..6 + nlen]).trim_matches('\0').trim().to_string();
            (!s.is_empty()).then_some(s)
        }
    }

    fn make_device_info(
        id: String,
        name: String,
        kind: String,
        connected: bool,
        bat: Option<DecodedBattery>,
        transport: &str,
        protocol: &str,
        vid_pid: Option<String>,
        fallback_note: Option<String>,
        low_threshold_pct: u8,
        ignored_ids: &HashSet<&str>,
    ) -> BluetoothDeviceInfo {
        let id_low = id.to_ascii_lowercase();
        let battery_percent = bat.as_ref().and_then(|b| b.percent);
        let charging_status = bat
            .as_ref()
            .map_or("unknown", |b| b.charging_status)
            .to_string();
        let is_charging = charging_status == "charging" || charging_status == "full";
        let is_low = !is_charging && battery_percent.is_some_and(|p| p <= low_threshold_pct);
        BluetoothDeviceInfo {
            ignored: ignored_ids.contains(id_low.as_str()),
            id: id_low,
            name,
            kind,
            connected,
            battery_percent,
            is_ble: false,
            last_connected: None,
            is_low,
            transport: transport.to_string(),
            protocol: protocol.to_string(),
            charging_status,
            rechargeable: bat.as_ref().and_then(|b| b.rechargeable),
            voltage_mv: bat.as_ref().and_then(|b| b.voltage_mv),
            is_approximate: bat.as_ref().is_some_and(|b| b.is_approximate),
            vid_pid,
            battery_note: bat.and_then(|b| b.note).or(fallback_note),
        }
    }

    fn probe_logitech_group(
        api: &HidApi,
        group_key: &str,
        entries: &[&HidEntry],
        low_threshold_pct: u8,
        ignored_ids: &HashSet<&str>,
    ) -> Vec<BluetoothDeviceInfo> {
        let mut short_path: Option<&str> = None;
        let mut long_path: Option<&str> = None;
        for e in entries {
            if e.usage_page == 0xFF00 || e.usage_page == 0xFF43 {
                if e.in_len == 7 && e.out_len == 7 && short_path.is_none() {
                    short_path = Some(&e.path);
                } else if e.in_len == 20 && e.out_len == 20 && long_path.is_none() {
                    long_path = Some(&e.path);
                }
            }
        }
        if short_path.is_none() && long_path.is_none() {
            return Vec::new();
        }
        let rw = GENERIC_READ_FLAG | GENERIC_WRITE_FLAG;
        let ch = LogiChannel {
            short: short_path.and_then(|p| open_hid(p, rw, true)),
            long: long_path.and_then(|p| open_hid(p, rw, true)),
        };
        if ch.short.is_none() && ch.long.is_none() {
            return Vec::new();
        }

        let first = entries[0];
        let pid = first.pid;
        let vid_pid = Some(format!("{:04X}:{:04X}", first.vid, pid));
        let fallback_prod = entries
            .iter()
            .find(|e| !e.product.is_empty())
            .map(|e| e.product.clone())
            .unwrap_or_else(|| format!("Logitech {:04X}", pid));

        let is_receiver = ch.reg_read(api, 0xFF, 0x81, 0x02, 0x00, 0x00).is_some()
            || matches!(
                pid,
                0xC52B | 0xC52F | 0xC531 | 0xC532 | 0xC534 | 0xC537 | 0xC539 | 0xC53A | 0xC53D
                    | 0xC53F | 0xC541 | 0xC545 | 0xC547 | 0xC548 | 0xC54D
            );

        let mut results = Vec::new();
        let slots: Vec<(u8, &str)> = if is_receiver {
            (1..=6).map(|s| (s, "2.4g")).collect()
        } else {
            let t = if looks_like_24g_wireless(&fallback_prod) {
                "2.4g"
            } else {
                "usb"
            };
            vec![(0xFF, t), (0x01, t)]
        };

        for (dev_idx, transport) in slots {
            let paired_name = if is_receiver {
                ch.receiver_paired_name(api, pid, dev_idx)
            } else {
                None
            };

            let ping = ch.hidpp2(api, dev_idx, 0x00, 0x01, &[0x00, 0x00, 0x5A], 220);
            match ping {
                Some(ref r) if r.len() >= 7 && r[2] == 0x00 => {
                    // Online HID++ 2.0+ device!
                    let (name20, kind20) = ch.query_device_name_20(api, dev_idx);
                    let name = name20
                        .or(paired_name)
                        .unwrap_or_else(|| fallback_prod.clone());
                    let kind = kind20
                        .filter(|&k| k != "other")
                        .unwrap_or_else(|| infer_bt_kind(&name, ""))
                        .to_string();

                    let bat = if let Some(fi) = ch.get_feature_idx(api, dev_idx, 0x1004) {
                        let caps = ch.hidpp2(api, dev_idx, fi, 0x00, &[], 220);
                        let st = ch.hidpp2(api, dev_idx, fi, 0x01, &[], 240);
                        st.and_then(|s| {
                            if s.len() >= 7 && s[2] == fi {
                                let c_slice = caps
                                    .as_ref()
                                    .filter(|c| c.len() >= 6 && c[2] == fi)
                                    .map(|c| &c[4..]);
                                decode_logi_1004(c_slice, &s[4..])
                            } else {
                                None
                            }
                        })
                    } else if let Some(fi) = ch.get_feature_idx(api, dev_idx, 0x1000) {
                        let st = ch.hidpp2(api, dev_idx, fi, 0x00, &[], 240);
                        let caps = ch.hidpp2(api, dev_idx, fi, 0x01, &[], 220);
                        st.and_then(|s| {
                            if s.len() >= 7 && s[2] == fi {
                                let c_slice = caps
                                    .as_ref()
                                    .filter(|c| c.len() >= 6 && c[2] == fi)
                                    .map(|c| &c[4..]);
                                decode_logi_1000(&s[4..], c_slice)
                            } else {
                                None
                            }
                        })
                    } else if let Some(fi) = ch.get_feature_idx(api, dev_idx, 0x1001) {
                        let st = ch.hidpp2(api, dev_idx, fi, 0x00, &[], 240);
                        st.and_then(|s| {
                            if s.len() >= 7 && s[2] == fi {
                                decode_logi_1001(&s[4..])
                            } else {
                                None
                            }
                        })
                    } else {
                        None
                    };

                    let proto = format!("Logitech HID++ {}.{}", r[4], r[5]);
                    let id = format!("hidpp:{group_key}:s{dev_idx:02x}");
                    let fb = if bat.is_none() {
                        Some("设备未暴露 HID++ 电池特性".into())
                    } else {
                        None
                    };
                    results.push(make_device_info(
                        id,
                        name,
                        kind,
                        true,
                        bat,
                        transport,
                        &proto,
                        vid_pid.clone(),
                        fb,
                        low_threshold_pct,
                        ignored_ids,
                    ));
                    if !is_receiver {
                        break;
                    }
                }
                Some(ref r) if r.len() >= 6 && r[2] == 0x8F && r[5] == 0x01 => {
                    // ERR_INVALID_SUBID (0x01) indicates a legacy HID++ 1.0 device is online!
                    let bat = ch
                        .reg_read(api, dev_idx, 0x81, 0x0D, 0, 0)
                        .and_then(|m| (m.len() >= 7).then(|| decode_logi10_mileage(&m[4..])).flatten())
                        .or_else(|| {
                            ch.reg_read(api, dev_idx, 0x81, 0x07, 0, 0)
                                .and_then(|s| (s.len() >= 6).then(|| decode_logi10_status(&s[4..])).flatten())
                        });
                    if bat.is_some() || paired_name.is_some() {
                        let name = paired_name.unwrap_or_else(|| fallback_prod.clone());
                        let kind = infer_bt_kind(&name, "").to_string();
                        let id = format!("hidpp:{group_key}:s{dev_idx:02x}");
                        results.push(make_device_info(
                            id,
                            name,
                            kind,
                            true,
                            bat,
                            transport,
                            "Logitech HID++ 1.0",
                            vid_pid.clone(),
                            None,
                            low_threshold_pct,
                            ignored_ids,
                        ));
                        if !is_receiver {
                            break;
                        }
                    }
                }
                _ => {
                    // Paired on receiver, currently asleep or powered off.
                    if let Some(name) = paired_name {
                        let kind = infer_bt_kind(&name, "").to_string();
                        let id = format!("hidpp:{group_key}:s{dev_idx:02x}");
                        results.push(make_device_info(
                            id,
                            name,
                            kind,
                            false,
                            None,
                            "2.4g",
                            "Logitech HID++",
                            vid_pid.clone(),
                            Some("接收器已配对，设备当前休眠或已关机".into()),
                            low_threshold_pct,
                            ignored_ids,
                        ));
                    }
                }
            }
        }
        results
    }

    // ==================== 2. Razer HyperSpeed 2.4G / USB ====================

    fn razer_xfer(api: &HidApi, h: HANDLE, tx_id: u8, cmd_id: u8) -> Option<[u8; 91]> {
        let req = build_razer_feature_report(tx_id, 0x07, cmd_id, 0x02);
        if unsafe { (api.hid_set_feature)(h, req.as_ptr().cast::<c_void>(), req.len() as u32) } == 0
        {
            return None;
        }
        std::thread::sleep(Duration::from_millis(32));
        let mut resp = [0u8; 91];
        resp[0] = 0x00;
        if unsafe { (api.hid_get_feature)(h, resp.as_mut_ptr().cast::<c_void>(), resp.len() as u32) }
            == 0
        {
            return None;
        }
        // resp[1] = status (0x02 = successful), resp[7] = command_class, resp[8] = command_id
        if resp[1] == 0x02 && resp[7] == 0x07 && resp[8] == cmd_id {
            Some(resp)
        } else {
            None
        }
    }

    fn probe_razer_group(
        api: &HidApi,
        group_key: &str,
        entries: &[&HidEntry],
        low_threshold_pct: u8,
        ignored_ids: &HashSet<&str>,
    ) -> Option<BluetoothDeviceInfo> {
        let first = entries[0];
        let spec = lookup_razer_pid(first.pid)?;
        let candidates: Vec<&&HidEntry> = entries
            .iter()
            .filter(|e| e.feat_len == 91)
            .collect();
        if candidates.is_empty() {
            return None;
        }
        let name = entries
            .iter()
            .find(|e| !e.product.is_empty())
            .map(|e| e.product.clone())
            .unwrap_or_else(|| format!("Razer {:04X}", first.pid));
        let vid_pid = Some(format!("1532:{:04X}", first.pid));
        let transport = if spec.is_wireless_dongle { "2.4g" } else { "usb" };

        for e in candidates {
            let Some(h) = open_hid(&e.path, GENERIC_READ_FLAG | GENERIC_WRITE_FLAG, false)
                .or_else(|| open_hid(&e.path, 0, false))
            else {
                continue;
            };
            let Some(bat_resp) = razer_xfer(api, h.0, spec.tx_id, 0x80) else {
                continue;
            };
            let raw_bat = bat_resp[10]; // report.arguments[1]
            let is_charging = if spec.is_aa_battery {
                false
            } else {
                razer_xfer(api, h.0, spec.tx_id, 0x84).is_some_and(|r| r[10] != 0)
            };

            if spec.is_wireless_dongle && raw_bat == 0 && !is_charging {
                return Some(make_device_info(
                    format!("razer:{group_key}"),
                    name,
                    spec.kind.to_string(),
                    false,
                    None,
                    transport,
                    "Razer HyperSpeed HID",
                    vid_pid,
                    Some("接收器在线，设备当前休眠或已关机".into()),
                    low_threshold_pct,
                    ignored_ids,
                ));
            }
            let pct = scale_razer_battery(raw_bat);
            let charging_status = if is_charging && pct >= 100 {
                "full"
            } else if is_charging {
                "charging"
            } else {
                "discharging"
            };
            let bat = DecodedBattery {
                percent: Some(pct),
                charging_status,
                rechargeable: Some(!spec.is_aa_battery),
                voltage_mv: None,
                is_approximate: false,
                note: spec.is_aa_battery.then(|| "可换干电池".into()),
            };
            return Some(make_device_info(
                format!("razer:{group_key}"),
                name,
                spec.kind.to_string(),
                true,
                Some(bat),
                transport,
                "Razer HyperSpeed HID",
                vid_pid,
                None,
                low_threshold_pct,
                ignored_ids,
            ));
        }
        None
    }

    // ==================== 3. Sony DualSense / DualShock 4 (passive read) ====================

    fn probe_sony_group(
        group_key: &str,
        entries: &[&HidEntry],
        low_threshold_pct: u8,
        ignored_ids: &HashSet<&str>,
    ) -> Option<BluetoothDeviceInfo> {
        let first = entries[0];
        let (is_ds5, default_name, is_dongle) = match first.pid {
            0x0CE6 => (true, "DualSense Wireless Controller", false),
            0x0DF2 => (true, "DualSense Edge Wireless Controller", false),
            0x05C4 => (false, "DualShock 4 Controller", false),
            0x09CC => (false, "DualShock 4 v2 Controller", false),
            0x0BA0 => (false, "DualShock 4 Wireless Adapter", true),
            _ => return None,
        };
        let target = entries
            .iter()
            .find(|e| e.usage_page == 0x0001 && (e.in_len == 64 || e.in_len == 78))?;
        let h = open_hid(&target.path, GENERIC_READ_FLAG, true)?;
        let report = read_overlapped_once(h.0, target.in_len as usize, 160)?;
        let bat = if is_ds5 {
            decode_dualsense_report(&report)?
        } else {
            decode_dualshock4_report(&report)?
        };
        let name = if target.product.is_empty() {
            default_name.to_string()
        } else {
            target.product.clone()
        };
        let transport = if target.is_bt_bus {
            "bluetooth"
        } else if is_dongle {
            "2.4g"
        } else {
            "usb"
        };
        Some(make_device_info(
            format!("sony:{group_key}"),
            name,
            "gamepad".into(),
            true,
            Some(bat),
            transport,
            if is_ds5 { "Sony DualSense HID" } else { "Sony DualShock 4 HID" },
            Some(format!("054C:{:04X}", first.pid)),
            None,
            low_threshold_pct,
            ignored_ids,
        ))
    }

    // ==================== 4. Standard USB HID Battery Usage ====================

    fn probe_standard_hid_battery(
        api: &HidApi,
        group_key: &str,
        entries: &[&HidEntry],
        low_threshold_pct: u8,
        ignored_ids: &HashSet<&str>,
    ) -> Option<BluetoothDeviceInfo> {
        for e in entries {
            if e.feat_len < 2 || e.feat_len > 256 {
                continue;
            }
            let Some(h) = open_hid(&e.path, 0, false) else {
                continue;
            };
            let mut pp: *mut c_void = std::ptr::null_mut();
            if unsafe { (api.hid_get_preparsed)(h.0, &mut pp) } == 0 || pp.is_null() {
                continue;
            }
            let mut caps: HidpCaps = unsafe { std::mem::zeroed() };
            let found = if unsafe { (api.hidp_get_caps)(pp, &mut caps) } == HIDP_STATUS_SUCCESS
                && caps.number_feature_value_caps > 0
                && caps.number_feature_value_caps <= 256
            {
                let mut count = caps.number_feature_value_caps;
                let mut vcaps = vec![unsafe { std::mem::zeroed::<HidpValueCaps>() }; count as usize];
                if unsafe {
                    (api.hidp_get_value_caps)(HIDP_FEATURE, vcaps.as_mut_ptr(), &mut count, pp)
                } == HIDP_STATUS_SUCCESS
                {
                    vcaps[..count as usize].iter().find_map(|vc| {
                        let u_match = if vc.usage_page == 0x0006 {
                            let target = 0x0020u16; // Generic Device Controls: Battery Strength
                            if vc.is_range != 0 {
                                (vc.usage_min..=vc.usage_max).contains(&target).then_some(target)
                            } else {
                                (vc.usage_min == target).then_some(target)
                            }
                        } else if vc.usage_page == 0x0085 {
                            // Battery System: Relative / Absolute SoC / Remaining Capacity
                            [0x0064u16, 0x0065, 0x0066].into_iter().find(|&target| {
                                if vc.is_range != 0 {
                                    (vc.usage_min..=vc.usage_max).contains(&target)
                                } else {
                                    vc.usage_min == target
                                }
                            })
                        } else {
                            None
                        }?;
                        Some((vc.report_id, vc.usage_page, u_match, vc.link_collection, vc.logical_min, vc.logical_max))
                    })
                } else {
                    None
                }
            } else {
                None
            };

            let pct = found.and_then(|(rep_id, up, usage, link, lmin, lmax)| {
                let mut buf = vec![0u8; e.feat_len as usize];
                buf[0] = rep_id;
                let ok = unsafe {
                    (api.hid_get_feature)(h.0, buf.as_mut_ptr().cast::<c_void>(), buf.len() as u32)
                } != 0;
                if !ok {
                    return None;
                }
                let mut raw_val = 0u32;
                let st = unsafe {
                    (api.hidp_get_usage_value)(
                        HIDP_FEATURE,
                        up,
                        link,
                        usage,
                        &mut raw_val,
                        pp,
                        buf.as_ptr(),
                        buf.len() as u32,
                    )
                };
                if st != HIDP_STATUS_SUCCESS {
                    return None;
                }
                scale_hid_battery_value(raw_val, lmin, lmax)
            });

            unsafe {
                (api.hid_free_preparsed)(pp);
            }

            if let Some(p) = pct {
                let name = entries
                    .iter()
                    .find(|x| !x.product.is_empty())
                    .map(|x| x.product.clone())
                    .unwrap_or_else(|| format!("HID {:04X}:{:04X}", e.vid, e.pid));
                let kind = infer_group_kind(&name, entries);
                let transport = if looks_like_24g_wireless(&name) {
                    "2.4g"
                } else {
                    "usb"
                };
                let bat = DecodedBattery {
                    percent: Some(p),
                    charging_status: "unknown",
                    rechargeable: None,
                    voltage_mv: None,
                    is_approximate: false,
                    note: None,
                };
                return Some(make_device_info(
                    format!("hidstd:{group_key}"),
                    name,
                    kind.into(),
                    true,
                    Some(bat),
                    transport,
                    "Standard HID Battery",
                    Some(format!("{:04X}:{:04X}", e.vid, e.pid)),
                    None,
                    low_threshold_pct,
                    ignored_ids,
                ));
            }
        }
        None
    }

    // ==================== 5. XInput 2.4G / Wireless Gamepads ====================

    fn scan_xinput(low_threshold_pct: u8, ignored_ids: &HashSet<&str>) -> Vec<BluetoothDeviceInfo> {
        let Some(get_bat) = xinput_fn() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for slot in 0u32..4 {
            let mut info = XInputBatteryInfo::default();
            if unsafe { get_bat(slot, 0, &mut info) } == 0 {
                if let Some((bat, transport)) = decode_xinput_battery(info.battery_type, info.battery_level) {
                    out.push(make_device_info(
                        format!("xinput:pad{slot}"),
                        format!("Xbox / XInput 手柄 #{}", slot + 1),
                        "gamepad".into(),
                        true,
                        Some(bat),
                        transport,
                        "XInput",
                        None,
                        None,
                        low_threshold_pct,
                        ignored_ids,
                    ));
                }
            }
            let mut hs = XInputBatteryInfo::default();
            if unsafe { get_bat(slot, 1, &mut hs) } == 0 {
                if let Some((bat, transport)) = decode_xinput_battery(hs.battery_type, hs.battery_level) {
                    out.push(make_device_info(
                        format!("xinput:headset{slot}"),
                        format!("Xbox 手柄耳机 #{}", slot + 1),
                        "audio".into(),
                        true,
                        Some(bat),
                        transport,
                        "XInput",
                        None,
                        None,
                        low_threshold_pct,
                        ignored_ids,
                    ));
                }
            }
        }
        out
    }

    // ==================== Shared race-free HID query helper ====================

    /// Arms an overlapped `ReadFile` BEFORE `WriteFile`, pads outgoing packets to `entry.out_len`,
    /// and loops until `match_fn` accepts a reply or `timeout_ms` elapses.
    /// When `unnumbered` is true, prepends `0x00` report ID on write and strips `0x00` on read
    /// to match `hidapi`'s Windows convention.
    fn hid_query_on<F>(
        api: &HidApi,
        h: HANDLE,
        in_len: u16,
        out_len: u16,
        req: &[u8],
        unnumbered: bool,
        timeout_ms: u32,
        match_fn: F,
    ) -> Option<Vec<u8>>
    where
        F: Fn(&[u8]) -> bool,
    {
        let rlen = (in_len as usize).max(8).min(512);
        let min_w = if unnumbered { req.len() + 1 } else { req.len() };
        let wlen = (out_len as usize).max(min_w);
        if wlen == 0 || wlen > 512 {
            return None;
        }
        let mut pkt = vec![0u8; wlen];
        if unnumbered {
            pkt[0] = 0x00;
            pkt[1..1 + req.len()].copy_from_slice(req);
        } else {
            pkt[..req.len()].copy_from_slice(req);
        }

        unsafe {
            let _ = (api.hid_flush_queue)(h);
        }
        let mut reader = PendingRead::new(h, rlen)?;
        for _ in 0..4 {
            if reader.arm().is_none() {
                break;
            }
        }
        if !write_overlapped(h, &pkt, 180) {
            return None;
        }

        let deadline = Instant::now() + Duration::from_millis(timeout_ms as u64);
        while Instant::now() < deadline {
            if !reader.active {
                break;
            }
            let rem = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .max(1) as u32;
            if unsafe { WaitForSingleObject(reader.ev.0, rem) } != WAIT_OBJECT_0 {
                break;
            }
            if let Some(raw) = reader.finish() {
                let norm = if unnumbered {
                    normalize_unnumbered_read(&raw)
                } else {
                    raw.as_slice()
                };
                if match_fn(norm) {
                    return Some(norm.to_vec());
                }
            }
            if let Some(imm) = reader.arm() {
                let norm = if unnumbered {
                    normalize_unnumbered_read(&imm)
                } else {
                    imm.as_slice()
                };
                if match_fn(norm) {
                    return Some(norm.to_vec());
                }
            }
        }
        None
    }

    fn first_product_name(entries: &[&HidEntry], fallback: &str) -> String {
        entries
            .iter()
            .find(|e| !e.product.is_empty())
            .map(|e| e.product.clone())
            .unwrap_or_else(|| fallback.to_string())
    }

    // ==================== 5b. ASUS ROG (2.4G / Wired / OMNI Receiver) ====================

    fn rog_matches_iface(iface: RogIface, e: &HidEntry) -> bool {
        match iface {
            RogIface::Mi(n) => parse_hid_interface_num(&e.path) == Some(n),
            RogIface::Col(n, col) => {
                parse_hid_interface_num(&e.path) == Some(n)
                    && parse_hid_collection(&e.path) == Some(col)
            }
            RogIface::VendorFf00 => e.usage_page == 0xFF00,
        }
    }

    fn query_rog_model(
        api: &HidApi,
        entry: &HidEntry,
        model: &RogModel,
        group_key: &str,
        id_suffix: &str,
        low_threshold_pct: u8,
        ignored_ids: &HashSet<&str>,
    ) -> Option<BluetoothDeviceInfo> {
        let h = open_hid(&entry.path, GENERIC_READ_FLAG | GENERIC_WRITE_FLAG, true)?;
        let sub = match model.proto {
            RogProto::Keyboard { .. } => 0x01u8,
            RogProto::Mouse { .. } => 0x07u8,
        };
        let req = [model.report_id, 0x12, sub];
        let reply = hid_query_on(
            api,
            h.0,
            entry.in_len.max(model.report_len as u16),
            entry.out_len.max(model.report_len as u16),
            &req,
            false,
            260,
            |r| {
                r.len() >= 12
                    && r[0] == model.report_id
                    && ((r[1] == 0x12 && r[2] == sub) || (r[1] == 0xFF && r[2] == 0xAA))
            },
        );
        let kind = match model.proto {
            RogProto::Keyboard { .. } => "keyboard",
            RogProto::Mouse { .. } => "mouse",
        };
        let transport = match model.conn {
            RogConn::Omni | RogConn::Receiver => "2.4g",
            RogConn::Wired => "usb",
        };
        let proto_label = match model.conn {
            RogConn::Omni => "ASUS ROG OMNI HID",
            _ => "ASUS ROG HID",
        };
        let vid_pid = Some(format!("{:04X}:{:04X}", ASUS_VID, model.pid));
        match reply.and_then(|r| decode_rog_reply(&r, model.proto)) {
            Some(Some(bat)) => Some(make_device_info(
                format!("rog:{group_key}:{id_suffix}"),
                model.name.to_string(),
                kind.into(),
                true,
                Some(bat),
                transport,
                proto_label,
                vid_pid,
                None,
                low_threshold_pct,
                ignored_ids,
            )),
            Some(None) if model.conn != RogConn::Wired => Some(make_device_info(
                format!("rog:{group_key}:{id_suffix}"),
                model.name.to_string(),
                kind.into(),
                false,
                None,
                transport,
                proto_label,
                vid_pid,
                Some("接收器已配对，设备当前休眠或已关机".into()),
                low_threshold_pct,
                ignored_ids,
            )),
            _ => None,
        }
    }

    fn probe_asus_rog_group(
        api: &HidApi,
        group_key: &str,
        entries: &[&HidEntry],
        low_threshold_pct: u8,
        ignored_ids: &HashSet<&str>,
    ) -> Vec<BluetoothDeviceInfo> {
        let pid = entries[0].pid;
        let mut out = Vec::new();
        if pid == ASUS_OMNI_PID {
            let Some(col1) = entries
                .iter()
                .find(|e| rog_matches_iface(RogIface::Col(2, "col01"), e))
            else {
                return out;
            };
            let Some(h) = open_hid(&col1.path, GENERIC_READ_FLAG | GENERIC_WRITE_FLAG, true) else {
                return out;
            };
            let Some(reply) = hid_query_on(
                api,
                h.0,
                col1.in_len.max(64),
                col1.out_len.max(64),
                &[0x01, 0xA0, 0x00],
                false,
                280,
                |r| r.len() >= 9 && r[0] == 0x01 && r[1] == 0xA0,
            ) else {
                return out;
            };
            for child_pid in parse_rog_omni_paired_pids(&reply) {
                let Some(model) = ROG_MODELS
                    .iter()
                    .find(|m| m.conn == RogConn::Omni && m.pid == child_pid)
                else {
                    continue;
                };
                let Some(ch_entry) = entries.iter().find(|e| rog_matches_iface(model.iface, e))
                else {
                    continue;
                };
                if let Some(dev) = query_rog_model(
                    api,
                    ch_entry,
                    model,
                    group_key,
                    &format!("omni_{child_pid:04x}"),
                    low_threshold_pct,
                    ignored_ids,
                ) {
                    out.push(dev);
                } else {
                    let kind = match model.proto {
                        RogProto::Keyboard { .. } => "keyboard",
                        RogProto::Mouse { .. } => "mouse",
                    };
                    out.push(make_device_info(
                        format!("rog:{group_key}:omni_{child_pid:04x}"),
                        model.name.to_string(),
                        kind.into(),
                        false,
                        None,
                        "2.4g",
                        "ASUS ROG OMNI HID",
                        Some(format!("{:04X}:{:04X}", ASUS_VID, child_pid)),
                        Some("OMNI 接收器已配对，设备当前休眠或已关机".into()),
                        low_threshold_pct,
                        ignored_ids,
                    ));
                }
            }
            return out;
        }

        // Strict PID whitelist: never touches motherboard AURA LED Controller (0x19AF).
        let Some(model) = ROG_MODELS
            .iter()
            .find(|m| m.conn != RogConn::Omni && m.pid == pid)
        else {
            return out;
        };
        for e in entries.iter().filter(|e| rog_matches_iface(model.iface, e)) {
            if e.out_len < 64 && e.out_len != 0 {
                continue;
            }
            if let Some(dev) = query_rog_model(
                api,
                e,
                model,
                group_key,
                &format!("{pid:04x}"),
                low_threshold_pct,
                ignored_ids,
            ) {
                out.push(dev);
                break;
            }
        }
        out
    }

    // ==================== 5c. SteelSeries Headsets & Wireless Mice ====================

    fn probe_steelseries_group(
        api: &HidApi,
        group_key: &str,
        entries: &[&HidEntry],
        low_threshold_pct: u8,
        ignored_ids: &HashSet<&str>,
    ) -> Option<BluetoothDeviceInfo> {
        let pid = entries[0].pid;
        let vid_pid = Some(format!("{:04X}:{:04X}", STEELSERIES_VID, pid));

        if let Some(spec) = SS_HEADSETS.iter().find(|s| s.pid == pid) {
            let candidates: Vec<&&HidEntry> = entries
                .iter()
                .filter(|e| {
                    spec.usage_page.map_or(true, |up| e.usage_page == up)
                        && spec
                            .iface
                            .map_or(true, |mi| parse_hid_interface_num(&e.path) == Some(mi))
                        && e.out_len > 0
                })
                .collect();
            let list = if candidates.is_empty() {
                entries
                    .iter()
                    .filter(|e| e.usage_page >= 0xFF00 && e.out_len > 0)
                    .collect()
            } else {
                candidates
            };
            let name = first_product_name(entries, spec.name);
            for e in list {
                let Some(h) = open_hid(&e.path, GENERIC_READ_FLAG | GENERIC_WRITE_FLAG, true)
                else {
                    continue;
                };
                let parsed = match spec.family {
                    SsHeadsetFamily::Arctis1 => {
                        hid_query_on(api, h.0, e.in_len, e.out_len, &[0x06, 0x12], false, 260, |r| {
                            r.len() >= 4
                        })
                        .and_then(|r| decode_ss_headset(spec.family, &r))
                    }
                    SsHeadsetFamily::Arctis7 => {
                        hid_query_on(api, h.0, e.in_len, e.out_len, &[0x06, 0x18], false, 260, |r| {
                            r.len() >= 3
                        })
                        .and_then(|r| decode_ss_headset(spec.family, &r))
                    }
                    SsHeadsetFamily::Arctis9 => {
                        hid_query_on(api, h.0, e.in_len, e.out_len, &[0x20], true, 260, |r| {
                            r.len() >= 5
                        })
                        .and_then(|r| decode_ss_headset(spec.family, &r))
                    }
                    SsHeadsetFamily::NovaProW => {
                        hid_query_on(api, h.0, e.in_len, e.out_len, &[0x06, 0xB0], false, 280, |r| {
                            r.len() >= 16
                        })
                        .and_then(|r| decode_ss_headset(spec.family, &r))
                    }
                    SsHeadsetFamily::ArctisProW => {
                        let st = hid_query_on(
                            api,
                            h.0,
                            e.in_len,
                            e.out_len,
                            &[0x41, 0xAA],
                            true,
                            240,
                            |r| !r.is_empty(),
                        )?;
                        if st[0] == 0x02 {
                            Some(None)
                        } else {
                            hid_query_on(
                                api,
                                h.0,
                                e.in_len,
                                e.out_len,
                                &[0x40, 0xAA],
                                true,
                                240,
                                |r| !r.is_empty(),
                            )
                            .and_then(|r| decode_ss_headset(spec.family, &r))
                        }
                    }
                    _ => {
                        // Arctis 7+, GameBuds, Nova 3P/5, Nova 7 (discrete & percent): [0x00, 0xB0]
                        hid_query_on(api, h.0, e.in_len, e.out_len, &[0xB0], true, 280, |r| {
                            r.len() >= 4 && r[0] == 0xB0
                        })
                        .and_then(|r| decode_ss_headset(spec.family, &r))
                    }
                };
                if let Some(opt_bat) = parsed {
                    let connected = opt_bat.is_some();
                    return Some(make_device_info(
                        format!("ss:{group_key}"),
                        name,
                        "audio".into(),
                        connected,
                        opt_bat,
                        "2.4g",
                        "SteelSeries HID",
                        vid_pid,
                        (!connected).then(|| "接收器在线，耳机当前未连接或已关机".into()),
                        low_threshold_pct,
                        ignored_ids,
                    ));
                }
            }
            return None;
        }

        if let Some(&spec) = SS_MICE.iter().find(|s| s.pid == pid) {
            let name = first_product_name(entries, spec.name);
            let transport = if spec.wireless { "2.4g" } else { "usb" };
            let cmd: &[u8] = match spec.proto {
                SsMouseProto::AeroxOrPrime if spec.wireless => &[0xD2],
                SsMouseProto::AeroxOrPrime => &[0x92],
                SsMouseProto::RivalAa => &[0xAA, 0x01],
            };
            for e in entries.iter().filter(|e| {
                parse_hid_interface_num(&e.path) == Some(spec.iface) && e.out_len > 0
            }) {
                let Some(h) = open_hid(&e.path, GENERIC_READ_FLAG | GENERIC_WRITE_FLAG, true)
                else {
                    continue;
                };
                let resp = hid_query_on(api, h.0, e.in_len, e.out_len, cmd, true, 250, |r| {
                    match spec.proto {
                        SsMouseProto::AeroxOrPrime => r.len() >= 2 && r[0] == cmd[0],
                        SsMouseProto::RivalAa => r.len() >= 3,
                    }
                });
                if let Some(opt_bat) = resp.and_then(|r| decode_ss_mouse(spec, &r)) {
                    let connected = opt_bat.is_some();
                    return Some(make_device_info(
                        format!("ss:{group_key}"),
                        name,
                        "mouse".into(),
                        connected,
                        opt_bat,
                        transport,
                        "SteelSeries HID",
                        vid_pid,
                        (!connected).then(|| "接收器在线，鼠标当前休眠或已关机".into()),
                        low_threshold_pct,
                        ignored_ids,
                    ));
                }
            }
        }
        None
    }

    // ==================== 5d. Corsair Void / HS70 Wireless Headsets ====================

    fn probe_corsair_group(
        api: &HidApi,
        group_key: &str,
        entries: &[&HidEntry],
        low_threshold_pct: u8,
        ignored_ids: &HashSet<&str>,
    ) -> Option<BluetoothDeviceInfo> {
        let pid = entries[0].pid;
        if !CORSAIR_VOID_PIDS.contains(&pid) {
            return None;
        }
        let target = entries
            .iter()
            .find(|e| e.usage_page == 0xFFC5 && e.out_len > 0)
            .or_else(|| {
                entries
                    .iter()
                    .find(|e| parse_hid_interface_num(&e.path) == Some(3) && e.out_len > 0)
            })?;
        let h = open_hid(&target.path, GENERIC_READ_FLAG | GENERIC_WRITE_FLAG, true)?;
        let resp = hid_query_on(
            api,
            h.0,
            target.in_len,
            target.out_len,
            &[0xC9, 0x64],
            false,
            260,
            |r| r.len() >= 5 && r[0] == 100,
        )?;
        let opt_bat = decode_corsair_void(&resp)?;
        let connected = opt_bat.is_some();
        Some(make_device_info(
            format!("corsair:{group_key}"),
            first_product_name(entries, "Corsair Wireless Headset"),
            "audio".into(),
            connected,
            opt_bat,
            "2.4g",
            "Corsair HID",
            Some(format!("{:04X}:{:04X}", CORSAIR_VID, pid)),
            (!connected).then(|| "接收器在线，耳机当前未连接或已关机".into()),
            low_threshold_pct,
            ignored_ids,
        ))
    }

    // ==================== 5e. HyperX Wireless Headsets (HP 0x03F0 / Kingston 0x0951) ====================

    fn probe_hyperx_group(
        api: &HidApi,
        group_key: &str,
        entries: &[&HidEntry],
        low_threshold_pct: u8,
        ignored_ids: &HashSet<&str>,
    ) -> Option<BluetoothDeviceInfo> {
        let vid = entries[0].vid;
        let pid = entries[0].pid;
        let vid_pid = Some(format!("{:04X}:{:04X}", vid, pid));

        if vid == HYPERX_HP_VID && matches!(pid, 0x0696 | 0x018B) {
            // Cloud II Wireless (HP)
            let target = entries
                .iter()
                .find(|e| e.usage_page == 0xFF90 && e.out_len > 0)
                .or_else(|| entries.iter().find(|e| e.usage_page >= 0xFF00 && e.out_len > 0))?;
            let h = open_hid(&target.path, GENERIC_READ_FLAG | GENERIC_WRITE_FLAG, true)?;
            let lvl = hid_query_on(
                api,
                h.0,
                target.in_len.max(20),
                target.out_len.max(52),
                &[0x06, 0xFF, 0xBB, 0x02, 0x00],
                false,
                280,
                |r| r.len() >= 8 && r[0] == 0x06 && r[1] == 0xFF && r[2] == 0xBB && r[3] == 0x02,
            )?;
            let pct = lvl[7];
            if pct > 100 {
                return None;
            }
            let mv = u16::from_be_bytes([lvl[5], lvl[6]]);
            let chg = hid_query_on(
                api,
                h.0,
                target.in_len.max(20),
                target.out_len.max(52),
                &[0x06, 0xFF, 0xBB, 0x03, 0x00],
                false,
                240,
                |r| r.len() >= 5 && r[0] == 0x06 && r[1] == 0xFF && r[2] == 0xBB && r[3] == 0x03,
            )
            .is_some_and(|r| r[4] == 1);
            let bat = DecodedBattery {
                percent: Some(pct),
                charging_status: if chg && pct >= 100 { "full" } else if chg { "charging" } else { "discharging" },
                rechargeable: Some(true),
                voltage_mv: (mv >= 2800 && mv <= 4600).then_some(mv as u32),
                is_approximate: false,
                note: None,
            };
            return Some(make_device_info(
                format!("hyperx:{group_key}"),
                first_product_name(entries, "HyperX Cloud II Wireless"),
                "audio".into(),
                true,
                Some(bat),
                "2.4g",
                "HyperX HID",
                vid_pid,
                None,
                low_threshold_pct,
                ignored_ids,
            ));
        }

        if vid == HYPERX_HP_VID && pid == 0x098D {
            // Cloud Alpha Wireless
            let target = entries
                .iter()
                .find(|e| e.usage_page >= 0xFF00 && e.out_len > 0)?;
            let h = open_hid(&target.path, GENERIC_READ_FLAG | GENERIC_WRITE_FLAG, true)?;
            let conn = hid_query_on(
                api,
                h.0,
                target.in_len,
                target.out_len,
                &[0x21, 0xBB, 0x03],
                false,
                260,
                |r| r.len() >= 4 && r[0] == 0x21 && r[1] == 0xBB && r[2] == 0x03,
            )?;
            if conn[3] == 0x01 {
                return Some(make_device_info(
                    format!("hyperx:{group_key}"),
                    first_product_name(entries, "HyperX Cloud Alpha Wireless"),
                    "audio".into(),
                    false,
                    None,
                    "2.4g",
                    "HyperX HID",
                    vid_pid,
                    Some("接收器在线，耳机当前未连接或已关机".into()),
                    low_threshold_pct,
                    ignored_ids,
                ));
            }
            let chg = hid_query_on(
                api,
                h.0,
                target.in_len,
                target.out_len,
                &[0x21, 0xBB, 0x0C],
                false,
                240,
                |r| r.len() >= 4 && r[0] == 0x21 && r[1] == 0xBB && r[2] == 0x0C,
            )
            .is_some_and(|r| r[3] == 0x01);
            let bat_pct = if chg {
                None
            } else {
                hid_query_on(
                    api,
                    h.0,
                    target.in_len,
                    target.out_len,
                    &[0x21, 0xBB, 0x0B],
                    false,
                    260,
                    |r| r.len() >= 4 && r[0] == 0x21 && r[1] == 0xBB && r[2] == 0x0B,
                )
                .and_then(|r| (r[3] <= 100).then_some(r[3]))
            };
            let bat = DecodedBattery {
                percent: bat_pct,
                charging_status: if chg { "charging" } else { "discharging" },
                rechargeable: Some(true),
                voltage_mv: None,
                is_approximate: false,
                note: chg.then(|| "充电中（固件未上报百分比）".into()),
            };
            return Some(make_device_info(
                format!("hyperx:{group_key}"),
                first_product_name(entries, "HyperX Cloud Alpha Wireless"),
                "audio".into(),
                true,
                Some(bat),
                "2.4g",
                "HyperX HID",
                vid_pid,
                None,
                low_threshold_pct,
                ignored_ids,
            ));
        }

        if vid == HYPERX_KINGSTON_VID && pid == 0x1718 {
            // Cloud II Wireless (Kingston)
            let target = entries
                .iter()
                .find(|e| e.usage_page >= 0xFF00 && e.out_len >= 62)?;
            let h = open_hid(&target.path, GENERIC_READ_FLAG | GENERIC_WRITE_FLAG, true)?;
            let make_req = |cmd: u8| -> [u8; 17] {
                [
                    0x06, 0x00, 0x02, 0x00, 0x9A, 0x00, 0x00, 0x68, 0x4A, 0x8E, 0x0A, 0x00, 0x00,
                    0x00, 0xBB, cmd, 0x00,
                ]
            };
            let lvl = hid_query_on(
                api,
                h.0,
                target.in_len.max(64),
                target.out_len.max(62),
                &make_req(0x02),
                false,
                300,
                |r| r.len() >= 8 && r[0] == 0x0B && r[2] == 0xBB && r[3] == 0x02,
            )?;
            if lvl[7] > 100 {
                return None;
            }
            let chg = hid_query_on(
                api,
                h.0,
                target.in_len.max(64),
                target.out_len.max(62),
                &make_req(0x03),
                false,
                260,
                |r| r.len() >= 5 && r[0] == 0x0B && r[2] == 0xBB && r[3] == 0x03,
            )
            .is_some_and(|r| r[4] == 1);
            let bat = DecodedBattery {
                percent: Some(lvl[7]),
                charging_status: if chg && lvl[7] >= 100 { "full" } else if chg { "charging" } else { "discharging" },
                rechargeable: Some(true),
                voltage_mv: None,
                is_approximate: false,
                note: None,
            };
            return Some(make_device_info(
                format!("hyperx:{group_key}"),
                first_product_name(entries, "HyperX Cloud II Wireless"),
                "audio".into(),
                true,
                Some(bat),
                "2.4g",
                "HyperX HID",
                vid_pid,
                None,
                low_threshold_pct,
                ignored_ids,
            ));
        }

        if vid == HYPERX_KINGSTON_VID && matches!(pid, 0x16C4 | 0x1723) {
            // Cloud Flight
            let target = entries
                .iter()
                .find(|e| e.usage_page >= 0xFF00 && e.out_len >= 20)?;
            let h = open_hid(&target.path, GENERIC_READ_FLAG | GENERIC_WRITE_FLAG, true)?;
            let resp = hid_query_on(
                api,
                h.0,
                target.in_len.max(20),
                target.out_len.max(20),
                &[0x21, 0xFF, 0x05],
                false,
                280,
                |r| r.len() >= 15 && r[0] == 0x21,
            )?;
            let opt_bat = decode_hyperx_flight(&resp)?;
            let connected = opt_bat.is_some();
            return Some(make_device_info(
                format!("hyperx:{group_key}"),
                first_product_name(entries, "HyperX Cloud Flight"),
                "audio".into(),
                connected,
                opt_bat,
                "2.4g",
                "HyperX HID",
                vid_pid,
                (!connected).then(|| "接收器在线，耳机当前未连接或已关机".into()),
                low_threshold_pct,
                ignored_ids,
            ));
        }
        None
    }

    // ==================== 5f. CompX / ATK / VXE / VGN / Pulsar / Lamzu / Ajazz / Delux ====================

    fn probe_compx_group(
        api: &HidApi,
        group_key: &str,
        entries: &[&HidEntry],
        low_threshold_pct: u8,
        ignored_ids: &HashSet<&str>,
    ) -> Option<BluetoothDeviceInfo> {
        let vid = entries[0].vid;
        let pid = entries[0].pid;
        let vid_pid = Some(format!("{:04X}:{:04X}", vid, pid));
        let name = first_product_name(entries, &format!("2.4G Mouse {:04X}:{:04X}", vid, pid));

        // ATK Zero (Nordic 54L15 64-byte protocol 2, wireless PID 0x1155)
        if vid == 0x373B && pid == 0x1155 {
            let target = entries
                .iter()
                .find(|e| e.usage_page == 0xFF05 && e.in_len == 64 && e.out_len == 64)?;
            let h = open_hid(&target.path, GENERIC_READ_FLAG | GENERIC_WRITE_FLAG, true)?;
            let req = [0x08, 0x7D, 0x72, 0x02, 0x00, 0x01, 0x07, 0x01];
            let resp = hid_query_on(api, h.0, 64, 64, &req, false, 280, |r| {
                r.len() >= 8 && r[1] == 0x72 && r[5] == 0x07
            })?;
            let opt_bat = decode_atk_proto2(&resp)?;
            let connected = opt_bat.is_some();
            return Some(make_device_info(
                format!("compx:{group_key}"),
                name,
                "mouse".into(),
                connected,
                opt_bat,
                "2.4g",
                "ATK Nordic HID",
                vid_pid,
                (!connected).then(|| "接收器在线，鼠标当前休眠或已关机".into()),
                low_threshold_pct,
                ignored_ids,
            ));
        }

        // CompX CX52850 / Nordic 52840 17-byte protocol (0xFF02 / 0x0002):
        // Covers VXE R1/MAD R, ATK F1/X1/A9, VGN F1, Pulsar, Lamzu, Scyrox, Zaopin, Ninjutso, Darmoshark, Ajazz, Thunderobot
        if COMPX_V1_VIDS.contains(&vid) {
            // For 0x25A7 restrict strictly to verified gaming mouse PIDs (0xFA7B/0xFA7C).
            if vid == 0x25A7 && !matches!(pid, 0xFA7B | 0xFA7C) {
                return None;
            }
            let target = entries.iter().find(|e| {
                e.usage_page == 0xFF02 && e.usage == 0x0002 && e.in_len == 17 && e.out_len == 17
            })?;
            let h = open_hid(&target.path, GENERIC_READ_FLAG | GENERIC_WRITE_FLAG, true)?;
            let mut req = [0u8; 17];
            req[0] = 0x08;
            req[1] = 0x04;
            req[16] = 0x49; // checksum: 0x55 - 0x08 - 0x04 = 0x49
            let resp = hid_query_on(api, h.0, 17, 17, &req, false, 280, |r| {
                r.len() >= 8 && r[0] == 0x08 && r[1] == 0x04
            })?;
            let is_wired = matches!(
                (vid, pid),
                (0x373B, 0x102E | 0x103F | 0x104C | 0x11B6 | 0x120A)
                    | (0x3554, 0xF58C | 0xF58F | 0xF502)
                    | (0x25A7, 0xFA7B)
            );
            let opt_bat = decode_compx_17(&resp, is_wired)?;
            let connected = opt_bat.is_some();
            let transport = if is_wired || resp[7] != 0 { "usb" } else { "2.4g" };
            return Some(make_device_info(
                format!("compx:{group_key}"),
                name,
                "mouse".into(),
                connected,
                opt_bat,
                transport,
                "CompX Nordic HID",
                vid_pid,
                (!connected).then(|| "接收器在线，鼠标当前休眠或已关机".into()),
                low_threshold_pct,
                ignored_ids,
            ));
        }

        // CompX / Beken passive push mice (Attack Shark X11/R1, Delux M900 Pro)
        if vid == COMPX_BEKEN_VID && COMPX_BEKEN_PIDS.contains(&pid) {
            let target = entries
                .iter()
                .find(|e| parse_hid_interface_num(&e.path) == Some(2) && e.in_len >= 5)?;
            let h = open_hid(&target.path, GENERIC_READ_FLAG, true)?;
            let raw = read_overlapped_once(h.0, target.in_len as usize, 220)?;
            let bat = decode_compx_beken_passive(&raw)?;
            let transport = if matches!(pid, 0xFA55 | 0xFA73) { "usb" } else { "2.4g" };
            return Some(make_device_info(
                format!("compx:{group_key}"),
                name,
                "mouse".into(),
                true,
                Some(bat),
                transport,
                "CompX Beken HID",
                vid_pid,
                None,
                low_threshold_pct,
                ignored_ids,
            ));
        }
        None
    }

    // ==================== 5g. MCHOSE (X9, V9 Pro, G98 V2) ====================

    fn probe_mchose_group(
        api: &HidApi,
        group_key: &str,
        entries: &[&HidEntry],
        low_threshold_pct: u8,
        ignored_ids: &HashSet<&str>,
    ) -> Option<BluetoothDeviceInfo> {
        let vid = entries[0].vid;
        let pid = entries[0].pid;
        let vid_pid = Some(format!("{:04X}:{:04X}", vid, pid));

        if (vid == 0x3837 && pid == 0x6045) || (vid == 0x291D && pid == 0x385D) {
            // MCHOSE X9 / V9 Pro 2.4G headsets (usage_page 0xFF90, 64-byte report 0x55)
            let target = entries
                .iter()
                .find(|e| e.usage_page == 0xFF90 && e.in_len == 64 && e.out_len == 64)?;
            let h = open_hid(&target.path, GENERIC_READ_FLAG | GENERIC_WRITE_FLAG, true)?;
            let resp = hid_query_on(api, h.0, 64, 64, &[0x55, 0x65, 0x01], false, 280, |r| {
                r.len() >= 4 && r[0] == 0x55 && r[1] == 0x65 && r[3] == 0x02
            })?;
            let bat = decode_mchose_headset(&resp)?;
            let fb = if pid == 0x385D { "MCHOSE V9 Pro" } else { "MCHOSE X9" };
            return Some(make_device_info(
                format!("mchose:{group_key}"),
                first_product_name(entries, fb),
                "audio".into(),
                true,
                Some(bat),
                "2.4g",
                "MCHOSE HID",
                vid_pid,
                None,
                low_threshold_pct,
                ignored_ids,
            ));
        }

        if vid == 0x41E4 && pid == 0x2004 {
            // MCHOSE G98 V2 2.4G receiver (usage_page 0xFF02, 20-byte report 0x13)
            let target = entries
                .iter()
                .find(|e| e.usage_page == 0xFF02 && e.out_len == 20)?;
            let h = open_hid(&target.path, GENERIC_READ_FLAG | GENERIC_WRITE_FLAG, true)?;
            let resp = hid_query_on(
                api,
                h.0,
                target.in_len.max(20),
                20,
                &[0x13, 0x4A, 0x01, 0x00],
                false,
                320,
                |r| r.len() >= 8 && r[0] == 0x13 && (r[1] == 0x4A || (r[1] == 0x0A && r[5] == 0x05)),
            )?;
            let bat = decode_mchose_g98v2(&resp)?;
            return Some(make_device_info(
                format!("mchose:{group_key}"),
                first_product_name(entries, "MCHOSE G98 V2"),
                "keyboard".into(),
                true,
                Some(bat),
                "2.4g",
                "MCHOSE Sinowealth HID",
                vid_pid,
                None,
                low_threshold_pct,
                ignored_ids,
            ));
        }
        None
    }

    // ==================== 5h. Sony Pulse 3D & Nintendo Switch Pro / Joy-Con (passive) ====================

    fn probe_nintendo_group(
        group_key: &str,
        entries: &[&HidEntry],
        low_threshold_pct: u8,
        ignored_ids: &HashSet<&str>,
    ) -> Option<BluetoothDeviceInfo> {
        let pid = entries[0].pid;
        let default_name = match pid {
            0x2009 => "Nintendo Switch Pro Controller",
            0x2006 => "Nintendo Joy-Con (L)",
            0x2007 => "Nintendo Joy-Con (R)",
            _ => return None,
        };
        let target = entries
            .iter()
            .find(|e| e.usage_page == 0x0001 && e.in_len >= 49)?;
        let h = open_hid(&target.path, GENERIC_READ_FLAG, true)?;
        let raw = read_overlapped_once(h.0, target.in_len as usize, 150)?;
        let bat = decode_nintendo_report(&raw)?;
        let transport = if target.is_bt_bus { "bluetooth" } else { "usb" };
        Some(make_device_info(
            format!("nintendo:{group_key}"),
            first_product_name(entries, default_name),
            "gamepad".into(),
            true,
            Some(bat),
            transport,
            "Nintendo Switch HID",
            Some(format!("057E:{:04X}", pid)),
            None,
            low_threshold_pct,
            ignored_ids,
        ))
    }

    fn probe_sony_pulse3d(
        group_key: &str,
        entries: &[&HidEntry],
        low_threshold_pct: u8,
        ignored_ids: &HashSet<&str>,
    ) -> Option<BluetoothDeviceInfo> {
        if entries[0].pid != 0x0D5E {
            return None;
        }
        let target = entries
            .iter()
            .find(|e| e.usage_page == 0xFF01 && e.usage == 0x0020 && e.in_len >= 8)?;
        let h = open_hid(&target.path, GENERIC_READ_FLAG, true)?;
        let raw = read_overlapped_once(h.0, target.in_len as usize, 160)?;
        let opt_bat = decode_sony_pulse3d(&raw)?;
        let connected = opt_bat.is_some();
        Some(make_device_info(
            format!("sony:{group_key}"),
            first_product_name(entries, "Sony PULSE 3D Wireless Headset"),
            "audio".into(),
            connected,
            opt_bat,
            "2.4g",
            "Sony PULSE 3D HID",
            Some("054C:0D5E".into()),
            (!connected).then(|| "接收器在线，耳机当前未连接或已关机".into()),
            low_threshold_pct,
            ignored_ids,
        ))
    }

    // ==================== 6. Honest discovery of unsupported physical peripherals ====================

    fn infer_group_kind(name: &str, entries: &[&HidEntry]) -> &'static str {
        let by_name = infer_bt_kind(name, "");
        if by_name != "other" {
            return by_name;
        }
        let has_gamepad = entries
            .iter()
            .any(|e| e.usage_page == 0x0001 && matches!(e.usage, 0x0004 | 0x0005));
        let has_mouse = entries
            .iter()
            .any(|e| e.usage_page == 0x0001 && e.usage == 0x0002);
        let has_kbd = entries
            .iter()
            .any(|e| e.usage_page == 0x0001 && e.usage == 0x0006);
        let has_audio = entries
            .iter()
            .any(|e| e.usage_page == 0x000B);
        if has_gamepad {
            "gamepad"
        } else if has_audio {
            "audio"
        } else if has_kbd && !has_mouse {
            "keyboard"
        } else if has_mouse {
            "mouse"
        } else {
            "other"
        }
    }

    fn is_virtual_or_internal(vid: u16, pid: u16, name: &str, mfr: &str) -> bool {
        if vid == 0x8087 || (vid == 0x045E && pid == 0x0000) {
            return true;
        }
        let n = name.to_ascii_lowercase();
        let m = mfr.to_ascii_lowercase();
        n.contains("hid vhf driver")
            || n.contains("virtual hid")
            || n.contains("aura led")
            || n.contains("rgb controller")
            || n.contains("led controller")
            || n.contains("mystic light")
            || (n.is_empty() && m.is_empty())
    }

    pub fn scan_all(
        bt_container_ids: &HashSet<String>,
        low_threshold_pct: u8,
        ignored_ids: &HashSet<&str>,
    ) -> Vec<BluetoothDeviceInfo> {
        let mut out = Vec::new();
        out.extend(scan_xinput(low_threshold_pct, ignored_ids));

        let Some(api) = hid_api() else {
            return out;
        };
        let all = enumerate_hid_entries(api);
        if all.is_empty() {
            return out;
        }

        let mut groups: HashMap<String, Vec<&HidEntry>> = HashMap::new();
        for e in &all {
            groups.entry(e.group_key.clone()).or_default().push(e);
        }

        let mut keys: Vec<String> = groups.keys().cloned().collect();
        keys.sort();

        for key in keys {
            let entries = &groups[&key];
            let first = entries[0];
            let is_bt_dup = first
                .container_id
                .as_ref()
                .is_some_and(|cid| bt_container_ids.contains(cid));
            if first.is_bt_bus && is_bt_dup {
                // Already handled by native Bluetooth scanner (DEVPKEY_Bluetooth_Battery).
                continue;
            }

            if first.vid == 0x046D && !first.is_bt_bus {
                let found = probe_logitech_group(api, &key, entries, low_threshold_pct, ignored_ids);
                if !found.is_empty() {
                    out.extend(found);
                    continue;
                }
            }

            if first.vid == 0x1532 && !first.is_bt_bus {
                if let Some(dev) = probe_razer_group(api, &key, entries, low_threshold_pct, ignored_ids) {
                    out.push(dev);
                    continue;
                }
            }

            if first.vid == ASUS_VID && !first.is_bt_bus {
                let found = probe_asus_rog_group(api, &key, entries, low_threshold_pct, ignored_ids);
                if !found.is_empty() {
                    out.extend(found);
                    continue;
                }
            }

            if first.vid == STEELSERIES_VID && !first.is_bt_bus {
                if let Some(dev) =
                    probe_steelseries_group(api, &key, entries, low_threshold_pct, ignored_ids)
                {
                    out.push(dev);
                    continue;
                }
            }

            if first.vid == CORSAIR_VID && !first.is_bt_bus {
                if let Some(dev) =
                    probe_corsair_group(api, &key, entries, low_threshold_pct, ignored_ids)
                {
                    out.push(dev);
                    continue;
                }
            }

            if (first.vid == HYPERX_HP_VID || first.vid == HYPERX_KINGSTON_VID) && !first.is_bt_bus
            {
                if let Some(dev) =
                    probe_hyperx_group(api, &key, entries, low_threshold_pct, ignored_ids)
                {
                    out.push(dev);
                    continue;
                }
            }

            if (COMPX_V1_VIDS.contains(&first.vid) || first.vid == COMPX_BEKEN_VID)
                && !first.is_bt_bus
            {
                if let Some(dev) =
                    probe_compx_group(api, &key, entries, low_threshold_pct, ignored_ids)
                {
                    out.push(dev);
                    continue;
                }
            }

            if matches!(first.vid, 0x3837 | 0x291D | 0x41E4) && !first.is_bt_bus {
                if let Some(dev) =
                    probe_mchose_group(api, &key, entries, low_threshold_pct, ignored_ids)
                {
                    out.push(dev);
                    continue;
                }
            }

            if first.vid == 0x054C {
                if let Some(dev) = probe_sony_group(&key, entries, low_threshold_pct, ignored_ids)
                    .or_else(|| probe_sony_pulse3d(&key, entries, low_threshold_pct, ignored_ids))
                {
                    out.push(dev);
                    continue;
                }
            }

            if first.vid == 0x057E {
                if let Some(dev) =
                    probe_nintendo_group(&key, entries, low_threshold_pct, ignored_ids)
                {
                    out.push(dev);
                    continue;
                }
            }

            if !first.is_bt_bus {
                if let Some(dev) =
                    probe_standard_hid_battery(api, &key, entries, low_threshold_pct, ignored_ids)
                {
                    out.push(dev);
                    continue;
                }
            }

            // Record remaining physical USB / 2.4G peripherals in the collapsible no-battery drawer.
            if first.is_bt_bus {
                continue;
            }
            let product = entries
                .iter()
                .find(|e| !e.product.is_empty())
                .map(|e| e.product.clone())
                .unwrap_or_default();
            let mfr = entries
                .iter()
                .find(|e| !e.manufacturer.is_empty())
                .map(|e| e.manufacturer.clone())
                .unwrap_or_default();
            if is_virtual_or_internal(first.vid, first.pid, &product, &mfr) {
                continue;
            }
            let has_input_or_audio = entries.iter().any(|e| {
                (e.usage_page == 0x0001 && matches!(e.usage, 0x0002 | 0x0004 | 0x0005 | 0x0006))
                    || e.usage_page == 0x000B
            });
            let is_24g = looks_like_24g_wireless(&product);
            if !has_input_or_audio && !is_24g {
                continue;
            }
            let has_vendor_page = entries.iter().any(|e| e.usage_page >= 0xFF00);
            let display_name = if !product.is_empty() {
                product
            } else if !mfr.is_empty() {
                format!("{mfr} ({:04X}:{:04X})", first.vid, first.pid)
            } else {
                format!("USB 外设 {:04X}:{:04X}", first.vid, first.pid)
            };
            let kind = infer_group_kind(&display_name, entries).to_string();
            let note = if is_24g && has_vendor_page {
                "检测到私有 HID 通道，暂未收录该型号 2.4G 电量协议"
            } else if is_24g {
                "2.4G 接收器未暴露标准 HID 电量接口"
            } else if has_vendor_page {
                "有线或私有 2.4G 外设，未暴露标准 HID 电量接口"
            } else {
                "仅暴露标准键鼠 HID（无电量/厂商通道）"
            };
            out.push(make_device_info(
                format!("usbhid:{key}"),
                display_name,
                kind,
                true,
                None,
                if is_24g { "2.4g" } else { "usb" },
                "USB HID",
                Some(format!("{:04X}:{:04X}", first.vid, first.pid)),
                Some(note.into()),
                low_threshold_pct,
                ignored_ids,
            ));
        }

        out
    }
}

#[cfg(not(windows))]
mod win_hid {
    use super::*;
    pub fn scan_all(
        _bt_container_ids: &HashSet<String>,
        _low_threshold_pct: u8,
        _ignored_ids: &HashSet<&str>,
    ) -> Vec<BluetoothDeviceInfo> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logi_1000_decodes_real_g304_payload() {
        // Real host G304 Lightspeed payload: 90%, next 50%, discharging; 4 levels, AA battery.
        let dec = decode_logi_1000(&[0x5A, 0x32, 0x00], Some(&[0x04, 0x00])).unwrap();
        assert_eq!(dec.percent, Some(90));
        assert_eq!(dec.charging_status, "discharging");
        assert_eq!(dec.rechargeable, Some(false));
        assert!(dec.is_approximate);
        assert!(dec.note.as_deref().unwrap_or("").contains("50%"));

        // Charging with unknown raw pct (0) should NOT fabricate 0%
        let chg = decode_logi_1000(&[0x00, 0x00, 0x01], Some(&[0x04, 0x04])).unwrap();
        assert_eq!(chg.percent, None);
        assert_eq!(chg.charging_status, "charging");
        assert_eq!(chg.rechargeable, Some(true));

        // Charge complete forces 100%
        let full = decode_logi_1000(&[0x00, 0x00, 0x03], None).unwrap();
        assert_eq!(full.percent, Some(100));
        assert_eq!(full.charging_status, "full");
    }

    #[test]
    fn logi_1004_unified_soc_and_level_fallback() {
        let soc = decode_logi_1004(Some(&[0x0F, 0x03]), &[74, 0x04, 0x00, 0x00]).unwrap();
        assert_eq!(soc.percent, Some(74));
        assert_eq!(soc.rechargeable, Some(true));
        assert!(!soc.is_approximate);

        let coarse = decode_logi_1004(Some(&[0x0F, 0x00]), &[0, 0x02, 0x00, 0x00]).unwrap();
        assert_eq!(coarse.percent, Some(20));
        assert_eq!(coarse.rechargeable, Some(false));
        assert!(coarse.is_approximate);
    }

    #[test]
    fn logi_1001_voltage_curve_bounds() {
        assert_eq!(logi_voltage_to_percent(4200), Some(100));
        assert_eq!(logi_voltage_to_percent(4186), Some(100));
        assert_eq!(logi_voltage_to_percent(3815), Some(51));
        assert_eq!(logi_voltage_to_percent(3537), Some(1));
        assert_eq!(logi_voltage_to_percent(3400), Some(0));
        assert_eq!(logi_voltage_to_percent(1200), None);

        let dec = decode_logi_1001(&[0x0F, 0x48, 0x80]).unwrap(); // 3912 mV, charging
        assert_eq!(dec.voltage_mv, Some(3912));
        assert_eq!(dec.charging_status, "charging");
        assert!(dec.percent.unwrap() > 60 && dec.percent.unwrap() < 80);
    }

    #[test]
    fn razer_report_crc_and_battery_scale() {
        let rep = build_razer_feature_report(0x1F, 0x07, 0x80, 0x02);
        assert_eq!(rep[0], 0x00);
        assert_eq!(rep[2], 0x1F); // tx_id
        assert_eq!(rep[6], 0x02); // data_size
        assert_eq!(rep[7], 0x07); // command_class
        assert_eq!(rep[8], 0x80); // command_id
        assert_eq!(rep[89], 0x02 ^ 0x07 ^ 0x80); // XOR CRC of report[2..88]
        assert_eq!(scale_razer_battery(0), 0);
        assert_eq!(scale_razer_battery(128), 50);
        assert_eq!(scale_razer_battery(255), 100);
        assert_eq!(lookup_razer_pid(0x00C1).unwrap().tx_id, 0x1F); // Viper V3 Pro Wireless
        assert_eq!(lookup_razer_pid(0x025C).unwrap().tx_id, 0x9F); // BlackWidow V3 Pro Wireless
    }

    #[test]
    fn sony_dualsense_and_ds4_decoding() {
        let mut ds5 = [0u8; 64];
        ds5[0] = 0x01;
        ds5[53] = 0x14; // charging (1), cap 4 => 45%
        let d5 = decode_dualsense_report(&ds5).unwrap();
        assert_eq!(d5.percent, Some(45));
        assert_eq!(d5.charging_status, "charging");

        ds5[53] = 0x20; // full (2)
        assert_eq!(decode_dualsense_report(&ds5).unwrap().percent, Some(100));

        let mut ds4 = [0u8; 64];
        ds4[0] = 0x01;
        ds4[30] = 0x02; // discharging, cap 2 => 25%
        let d4 = decode_dualshock4_report(&ds4).unwrap();
        assert_eq!(d4.percent, Some(25));
        assert_eq!(d4.charging_status, "discharging");

        ds4[30] = 0x1B; // cable + cap 11 => full
        let d4f = decode_dualshock4_report(&ds4).unwrap();
        assert_eq!(d4f.percent, Some(100));
        assert_eq!(d4f.charging_status, "full");
    }

    #[test]
    fn xinput_and_standard_hid_scaling() {
        let (x, tr) = decode_xinput_battery(2, 1).unwrap();
        assert_eq!(tr, "xinput");
        assert_eq!(x.percent, Some(25));
        assert_eq!(x.rechargeable, Some(false));
        assert!(decode_xinput_battery(0, 3).is_none());

        assert_eq!(scale_hid_battery_value(128, 0, 255), Some(50));
        assert_eq!(scale_hid_battery_value(7, 0, 10), Some(70));
        assert_eq!(scale_hid_battery_value(120, 0, 100), Some(100));
        assert_eq!(scale_hid_battery_value(5, 10, 10), None);
    }

    #[test]
    fn host_smoke_scan_does_not_panic() {
        let empty_bt = HashSet::new();
        let empty_ign = HashSet::new();
        let found = scan_wireless_peripherals(&empty_bt, 20, &empty_ign);
        for d in &found {
            println!(
                "[{}] {} | kind={} | bat={:?}% | chg={} | vp={:?} | proto={} | note={:?}",
                d.transport,
                d.name,
                d.kind,
                d.battery_percent,
                d.charging_status,
                d.vid_pid,
                d.protocol,
                d.battery_note
            );
            assert!(!d.id.is_empty());
            assert!(!d.name.is_empty());
            if let Some(p) = d.battery_percent {
                assert!(p <= 100);
            }
        }
    }
}
